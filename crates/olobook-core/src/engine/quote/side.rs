//! One version's side of a market as a request takes it: what is on offer, best price first (TRANSACTIONS 3, "Own
//! orders", "Flips"; OLO_INDEXING 6), the take each way of picking makes of it, and that take as it is sent. The flips
//! among the orders picked are run on the view together, before the list is written, so that the positions, the fills
//! and the amounts are those of the book the take itself will find (`settle.rs`).

mod places;
mod settle;

use alloy_primitives::U256;
use num_bigint::BigUint;
use std::collections::BTreeSet;

use super::dust::Dust;
use super::executable::{Executable, MAX_LEFT, On};
use super::pick::{Limits, Need, Offer, Offers, Picker, Picks};
use super::{Crossing, Fill, MAX_FLIPS, TakeQuote, TakeRequest, best, list, spares};
use crate::engine::book::{BookOrder, SideFilter, side};
use crate::engine::error::EngineError;
use crate::engine::gas::{GasPrice, TAKE_GAS};
use crate::engine::jit::{self, Pair};
use crate::engine::num::{self, big};
use crate::engine::overlay::Overlay;
use crate::engine::walk::{Listed, TakeOutcome};
use crate::protocol::amount::widen;
use crate::protocol::ids::VersionNo;
use crate::protocol::intent::Fixed;
use crate::protocol::params::{Tag, TakeParams, mode};
use crate::state::OrderKey;
use places::Waiting;
use settle::Settled;

/// One version's side of a market, read for a request.
pub(super) struct VersionSide<'v, 'a, 'r> {
    view: &'v Overlay<'a>,
    req: &'r TakeRequest,
    k: U256,
    tag: Tag,
    spacing: u32,
    /// Within the limit, best price first, a leg's flip behind what already rests at its tick.
    offers: Offers,
    waiting: Waiting,
}

/// How a take was picked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum By {
    Price,
    Gas,
}

/// A take, or why there is none.
type Refusable = Result<TakeQuote, EngineError>;

/// The best price first for a buy, or a sale; those at one tick stay in order.
fn by_price(buy: bool, offers: &mut [Offer]) {
    offers.sort_by(|a, b| {
        let (a, b) = (a.order.order.tick, b.order.order.tick);
        if buy { a.cmp(&b) } else { b.cmp(&a) }
    });
}

impl<'v, 'a, 'r> VersionSide<'v, 'a, 'r> {
    pub(super) fn read(
        view: &'v Overlay<'a>,
        req: &'r TakeRequest,
        version: VersionNo,
    ) -> Result<Self, EngineError> {
        let book = view.state().book();
        let market = book
            .market(req.market)
            .ok_or(EngineError::UnknownMarket(req.market))?;
        let v = book
            .version((req.market, version))
            .ok_or(EngineError::UnknownVersion(req.market, version))?;
        if req.max_flips > MAX_FLIPS {
            return Err(EngineError::TooManyFlips(req.max_flips));
        }
        if req.auto && req.fixed.exact_out() {
            return Err(EngineError::AutoExactOut);
        }
        let buy = req.fixed.buy();
        let orders = |resting, crossing| {
            let filter = SideFilter {
                version: Some(version),
                resting,
                crossing,
            };
            side(view, req.market, !buy, filter)
                .into_iter()
                .filter(|order| !req.exclude.contains(&order.maker()))
                .map(|order| Offer { order, flip: None })
        };
        let mut offers = Vec::new();
        if req.crossing == Crossing::Bonus {
            offers.extend(orders(false, true));
        }
        offers.extend(orders(true, false));
        // The router flips in a hop of the market's current version alone.
        if req.max_flips > 0 && version == market.current_version {
            let pending = jit::pending(view, req.market, !buy, &req.exclude)?;
            offers.extend(pending.into_iter().map(|(flip, order)| Offer {
                order,
                flip: Some(flip),
            }));
        }
        // At one tick, the orders that rest in their queue's order, then the flips by strategy and pair.
        by_price(buy, &mut offers);
        if let Some(limit) = req.limit_tick {
            offers.retain(|offer| {
                let tick = offer.order.order.tick;
                if buy { tick <= limit } else { tick >= limit }
            });
        }
        Ok(Self {
            view,
            req,
            k: market.key,
            tag: Tag {
                maker_bps: v.maker_bps,
                fee_ppm: v.fee_ppm,
                version,
            },
            spacing: market.spacing,
            offers: Offers::new(offers, Need::of(req.fixed, v.fee_ppm)?)?,
            waiting: Waiting::default(),
        })
    }

    /// The take price alone picks, whatever gas costs.
    pub(super) fn by_price(&self, max_flips: u8) -> Result<TakeQuote, EngineError> {
        self.picked(
            (By::Price, None),
            max_flips,
            |picker| Ok(picker.by_price()?),
        )
    }

    /// The take of the best-priced orders one after the other that rest, as they fill it: no order is named past them.
    pub(super) fn in_turn(&self) -> Result<TakeQuote, EngineError> {
        let limits = Limits {
            orders: self.req.max_orders,
            flips: 0,
            idle: &BTreeSet::new(),
            rests: self.req.rests,
        };
        let picks = Picker::new(&self.offers, limits).by_price()?;
        let settled = Settled {
            fills: Self::fills(&self.offers, &picks.picks)?,
            flips: Vec::new(),
            rest: Vec::new(),
        };
        self.sent(settled, By::Gas)
    }

    /// The take picked with the gas each order adds counted, at `price` a unit.
    pub(super) fn with_gas(&self, price: GasPrice) -> Result<TakeQuote, EngineError> {
        let pick = |picker: &Picker<'_>| picker.with_gas(&TAKE_GAS, price);
        self.picked((By::Gas, Some(price)), self.req.max_flips, pick)
    }

    /// The take `pick` makes. When a flip of it does nothing in the replay, it is picked again among the flips that
    /// have a place, for each way that the places are given out in ([`Self::placeless`]), and the best of the takes
    /// stands, gas counted at `gas`.
    fn picked(
        &self,
        (by, gas): (By, Option<GasPrice>),
        max_flips: u8,
        pick: impl Fn(&Picker<'_>) -> Result<Picks, EngineError>,
    ) -> Result<TakeQuote, EngineError> {
        let pick_without = |idle: &BTreeSet<Pair>| {
            let limits = Limits {
                orders: self.req.max_orders,
                flips: usize::from(max_flips),
                idle,
                rests: self.req.rests,
            };
            let picks = pick(&Picker::new(&self.offers, limits))?;
            let (take, did_nothing) = self.take(&picks, by, &pick)?;
            Ok::<_, EngineError>((picks, take, did_nothing))
        };
        let (picks, first, did_nothing) = pick_without(&BTreeSet::new())?;
        if did_nothing.is_empty() {
            return first;
        }
        let mut made = vec![first];
        let mut tried: Vec<BTreeSet<Pair>> = Vec::new();
        for freed in self.ways()? {
            for placeless in self.placeless(&picks, *freed)? {
                // Two ways that leave out the same make the same take.
                if !tried.contains(&placeless) {
                    let (_, take, _) = pick_without(&placeless)?;
                    made.push(take);
                    tried.push(placeless);
                }
            }
        }
        let mut refusal = None;
        let mut takes = Vec::new();
        for take in made {
            match take {
                Ok(take) => takes.push(take),
                Err(e) => {
                    refusal.get_or_insert(e);
                }
            }
        }
        best(takes, |take| (take, self.req.market, gas))?
            .ok_or(refusal.unwrap_or(EngineError::NothingExecutable))
    }

    /// The take of `picks`, or its refusal, and the pairs whose flips did nothing.
    fn take(
        &self,
        picks: &Picks,
        by: By,
        pick: &impl Fn(&Picker<'_>) -> Result<Picks, EngineError>,
    ) -> Result<(Refusable, BTreeSet<Pair>), EngineError> {
        if picks.picks.is_empty() {
            let refusal = if self.offers.is_empty() {
                EngineError::NothingExecutable
            } else {
                EngineError::BelowUnit
            };
            return Ok((Err(refusal), BTreeSet::new()));
        }
        let (settled, did_nothing) = self.settle(picks, pick)?;
        Ok((self.sent(settled, by), did_nothing))
    }

    /// The take sent: its list, the amount and tolerance at it, what it does on the quoted book, and its refusals.
    fn sent(&self, settled: Settled, by: By) -> Result<TakeQuote, EngineError> {
        let Settled { fills, flips, rest } = settled;
        let (buy, fee_ppm) = (self.req.fixed.buy(), self.tag.fee_ppm);
        let listed = |orders: &[BookOrder]| Listed::new(orders.iter().copied(), buy, fee_ppm);
        let mut named: Vec<BookOrder> = fills.iter().map(|fill| fill.order).collect();
        let mut rest = rest;
        let need = self.offers.need();
        let mut dust = self.offers.dust();
        for fill in &fills {
            let unit = need.unit(&fill.order)?;
            dust.fill(unit.price, widen(fill.taken))?;
            if flips
                .iter()
                .any(|flip| OrderKey::Pool(flip.leg) == fill.order.key)
            {
                dust.carry(unit);
            }
        }
        if let (By::Price, Some(policy)) = (by, &self.req.absorbers) {
            let from = (fills.as_slice(), rest.as_slice());
            let (fixed, near) = (self.req.fixed, (need, &dust));
            let absorbers = spares::absorbers(policy, fixed, fee_ppm, from, near)?;
            rest.retain(|order| !absorbers.iter().any(|a| a.key == order.key));
            named.extend(absorbers);
        }
        let (to_fill, backups) = self.backups(by, &named, (&fills, &rest), &dust)?;
        named.extend(&backups);
        let all = listed(&named);
        let on = On {
            fills: &to_fill,
            all: &all,
            dust: &dust,
        };
        // Every order picked fills a unit, but for flips that did nothing with no other order behind them.
        let exe = on
            .executable(self.req.fixed, true)?
            .ok_or(EngineError::NothingExecutable)?;
        let (params, outcome) = self.executed(&exe, &all)?;
        Ok(TakeQuote {
            version: self.tag.version,
            k: self.k,
            params,
            list: list::build(&named).map_err(|_| EngineError::NothingExecutable)?,
            residual: if self.req.auto {
                self.left(&outcome)
            } else {
                exe.residual
            },
            complete: exe.complete,
            gas: TAKE_GAS.router_call(&outcome.fills, &flips),
            flips,
            outcome,
        })
    }

    /// The orders that a take of `named` may fill on the view, and its backups, best price first. By price alone the
    /// backups near the average, which `dust` tells, may fill too (OLO_INDEXING 6, the list's own walk). Dust goes to
    /// no order further away, and a pick that counts gas took up what is worth it. So any other that would take what a
    /// quote amount leaves is no backup; a base amount is worked out to leave nothing.
    fn backups(
        &self,
        by: By,
        named: &[BookOrder],
        (fills, rest): (&[Fill], &[BookOrder]),
        dust: &Dust<'_>,
    ) -> Result<(Listed, Vec<BookOrder>), EngineError> {
        let (fixed, policy) = (self.req.fixed, &self.req.backups);
        let shape = (fixed.buy(), self.spacing);
        let mut may_fill = named.to_vec();
        if by == By::Price {
            let near = dust.near()?;
            for order in spares::backups(policy, shape, fills, rest, |_| false)? {
                if near.holds(self.offers.need().unit(&order)?.price) {
                    may_fill.push(order);
                }
            }
        }
        let to_fill = Listed::new(may_fill.iter().copied(), fixed.buy(), self.tag.fee_ppm);
        let on = On {
            fills: &to_fill,
            all: &to_fill,
            dust,
        };
        let sent = match fixed {
            Fixed::QuoteIn(q) => (!self.req.auto).then_some(q),
            Fixed::QuoteOut(_) => on.executable(fixed, false)?.map(|exe| exe.amount),
            Fixed::BaseIn(_) | Fixed::BaseOut(_) => None,
        };
        let end = match sent {
            Some(amount) => Some(to_fill.from(amount, true)?.at(amount)?),
            None => None,
        };
        // Those near are the first by price, so that the others left out change none of them.
        let skip = |order: &BookOrder| {
            end.as_ref().is_some_and(|end| !end.stops_at(order))
                && !may_fill.iter().any(|other| other.key == order.key)
        };
        let backups = spares::backups(policy, shape, fills, rest, skip)?;
        Ok((to_fill, backups))
    }

    /// What an exact input sent whole leaves: the walk takes at most its amount.
    fn left(&self, outcome: &TakeOutcome) -> U256 {
        let spent = if self.req.fixed.quote_mode() {
            outcome.quote_amount
        } else {
            outcome.base
        };
        self.req.fixed.amount().saturating_sub(spent)
    }

    /// The params sent and the take they make of the whole list, refused as OLO_INDEXING 6 says.
    fn executed(
        &self,
        exe: &Executable,
        all: &Listed,
    ) -> Result<(TakeParams, TakeOutcome), EngineError> {
        let (fixed, fok) = (self.req.fixed, self.req.fok && !self.req.auto);
        let quote = if fixed.quote_mode() { mode::QUOTE } else { 0 };
        let (amount, outcome) = if self.req.auto {
            (U256::ZERO, all.take(fixed.amount(), quote, U256::ZERO)?)
        } else if fok {
            (exe.amount, exe.take.clone()?)
        } else {
            (exe.amount, all.take(exe.amount, quote, U256::ZERO)?)
        };
        if fixed.exact_out() && !exe.complete && !self.req.rests {
            return Err(EngineError::Incomplete);
        }
        if fok && exe.max_left > MAX_LEFT {
            return Err(EngineError::MaxLeftTooLarge);
        }
        // OLO_INDEXING 6: a buy whose exact quote Q has Q × 10^39 ≥ 2^235 can be reverted by a reprice to decade 4.
        if fixed.buy()
            && num::mul(&big(outcome.quote), &num::pow10(39))? >= BigUint::from(2u8).pow(235)
        {
            return Err(EngineError::AmountOverflowRisk);
        }
        let params = TakeParams {
            buy_base: fixed.buy(),
            amount,
            mode: quote | if fok { mode::FOK } else { 0 },
            max_left: if fok { exe.max_left } else { U256::ZERO },
            router: 0,
            tag: self.tag,
        };
        Ok((params, outcome))
    }
}
