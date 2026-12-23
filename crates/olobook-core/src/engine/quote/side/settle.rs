//! The orders a take picked, as the take will find them (TRANSACTIONS 3, "Flips"): the flips among them run on the view
//! together, each leg filled as its flip leaves it.

use alloy_primitives::U256;
use std::collections::BTreeSet;

use super::{By, VersionSide, by_price};
use crate::engine::book::BookOrder;
use crate::engine::error::EngineError;
use crate::engine::jit::{self, JitOrder, Pair};
use crate::engine::quote::pick::{Limits, Offer, Offers, Pick, Picker, Picks};
use crate::engine::quote::{Fill, TakeQuote};
use crate::protocol::amount::{mul, mul_wide, narrow, pow10, pow10_wide};
use crate::state::OrderKey;

/// A take's orders once its flips ran.
pub(super) struct Settled {
    /// The orders it is to fill, best price first.
    pub(super) fills: Vec<Fill>,
    pub(super) flips: Vec<JitOrder>,
    /// The other resting orders within the limit, by price: what absorbers and backups come from.
    pub(super) rest: Vec<BookOrder>,
}

impl VersionSide<'_, '_, '_> {
    /// The orders of `offers` behind a pick of them, by price: past the one a take by price alone stops at, or every
    /// one a pick with gas counted passed over. A pending flip is none: it would run whether or not the take reaches
    /// its leg.
    fn rest(offers: &Offers, picks: &Picks) -> Vec<BookOrder> {
        let behind = offers.all().iter().enumerate().skip(picks.rest);
        behind
            .filter(|(at, offer)| {
                offer.flip.is_none() && !picks.picks.iter().any(|pick| pick.at == *at)
            })
            .map(|(_, offer)| offer.order)
            .collect()
    }

    /// What the take fills of `offers`, none of them a flip.
    pub(super) fn fills(offers: &Offers, picks: &[Pick]) -> Result<Vec<Fill>, EngineError> {
        let mut fills = Vec::with_capacity(picks.len());
        for pick in picks {
            if let Some(offer) = offers.all().get(pick.at) {
                let unit = pow10_wide(u32::from(offer.order.order.q))?;
                fills.push(Fill {
                    order: offer.order,
                    taken: narrow(mul_wide(pick.units, unit)?, "a fill's base")?,
                    partial: pick.partial,
                });
            }
        }
        Ok(fills)
    }

    /// The orders picked as the take finds them, its flips run first, by strategy address, then pair id (TRANSACTIONS
    /// 3, "Flips"). A leg is filled as its flip leaves it, what already rested there included. A flip that does nothing
    /// on the view, or whose leg the take would not reach, is left out. The pairs of those that did nothing are named
    /// beside. A leg can hold a little more or less than was picked of it: when the take then runs short, it is picked
    /// again from the book as its flips leave it.
    pub(super) fn settle(
        &self,
        picks: &Picks,
        pick: &impl Fn(&Picker<'_>) -> Result<Picks, EngineError>,
    ) -> Result<(Settled, BTreeSet<Pair>), EngineError> {
        let picked: Vec<&Offer> = picks
            .picks
            .iter()
            .filter_map(|pick| self.offers.all().get(pick.at))
            .collect();
        let mut flips: Vec<JitOrder> = picked.iter().filter_map(|offer| offer.flip).collect();
        flips.sort_by_key(JitOrder::pair);
        let mut did_nothing: Option<BTreeSet<Pair>> = None;
        loop {
            let mut view = self.view.clone();
            let grown = jit::run(&mut view, self.req.market, &flips)?;
            let grew = |flip: &JitOrder| grown.iter().any(|g| g.pair() == flip.pair());
            let did_nothing = did_nothing.get_or_insert_with(|| {
                let idle = flips.iter().filter(|flip| !grew(flip));
                idle.map(JitOrder::pair).collect()
            });
            let is_leg = |key: OrderKey| grown.iter().any(|g| OrderKey::Pool(g.leg) == key);
            // A grown leg once, in its flip's place, whether or not what rested there was picked too.
            let named = picked.iter().filter_map(|offer| match offer.flip {
                None => (!is_leg(offer.order.key)).then_some(offer.order),
                Some(flip) => {
                    let leg = grown.iter().find(|g| g.pair() == flip.pair())?;
                    Some(BookOrder {
                        key: OrderKey::Pool(leg.leg),
                        order: view.pool(leg.leg)?,
                        ..offer.order
                    })
                }
            });
            let named: Vec<Offer> = named.map(|order| Offer { order, flip: None }).collect();
            let named = Offers::new(named, *self.offers.need())?;
            let mut dust = self.offers.dust();
            for leg in named.all().iter().filter(|o| is_leg(o.order.key)) {
                dust.carry(self.offers.need().unit(&leg.order)?);
            }
            let (in_turn, met) = named.each_in_turn(dust)?;
            let (fills, rest) = if met || grown.is_empty() || !did_nothing.is_empty() {
                let rest = Self::rest(&self.offers, picks).into_iter();
                let rest = rest.filter(|order| !is_leg(order.key)).collect();
                (Self::fills(&named, &in_turn)?, rest)
            } else {
                let legs = named.all().iter().filter(|offer| is_leg(offer.order.key));
                let others = self.offers.all().iter();
                let others = others.filter(|o| o.flip.is_none() && !is_leg(o.order.key));
                let mut left: Vec<Offer> = others.chain(legs).copied().collect();
                by_price(self.req.fixed.buy(), &mut left);
                let left = Offers::new(left, *self.offers.need())?;
                let limits = Limits {
                    orders: self.req.max_orders,
                    flips: 0,
                    idle: &BTreeSet::new(),
                    rests: self.req.rests,
                };
                let again = pick(&Picker::new(&left, limits))?;
                (Self::fills(&left, &again.picks)?, Self::rest(&left, &again))
            };
            let filled = |key: OrderKey| fills.iter().any(|fill| fill.order.key == key);
            let reached: Vec<JitOrder> = grown
                .iter()
                .filter(|g| filled(OrderKey::Pool(g.leg)))
                .copied()
                .collect();
            if reached.len() < flips.len() {
                // Fewer each time round, and none on a view whose flips do not stand in each other's way.
                flips = reached;
                continue;
            }
            let settled = Settled {
                rest,
                fills,
                flips: reached,
            };
            return Ok((settled, std::mem::take(did_nothing)));
        }
    }

    /// `take`, one of this version picked for the same amount, sent as this request says: its fills are the same, and
    /// the backups behind them this request's, within its limit.
    pub(in crate::engine::quote) fn resent(
        &self,
        take: &TakeQuote,
    ) -> Result<TakeQuote, EngineError> {
        let mut view = self.view.clone();
        jit::run(&mut view, self.req.market, &take.flips)?;
        let mut fills = Vec::new();
        for fill in &take.outcome.fills {
            let order = match fill.order {
                OrderKey::Pool(key) => view.pool(key),
                OrderKey::Batch(slot, index) => view.sub(slot, index),
            };
            let order = order.ok_or(EngineError::NothingExecutable)?;
            fills.push(Fill {
                order: BookOrder {
                    key: fill.order,
                    version: take.version,
                    order,
                    crossing: false,
                },
                taken: mul(U256::from(fill.units), pow10(u32::from(fill.q))?)?,
                partial: fill.units < order.open,
            });
        }
        let is_filled = |key: OrderKey| fills.iter().any(|fill| fill.order.key == key);
        let rest = self.offers.all().iter().map(|offer| offer.order);
        let settled = Settled {
            rest: rest.filter(|order| !is_filled(order.key)).collect(),
            fills,
            flips: take.flips.clone(),
        };
        self.sent(settled, By::Gas)
    }
}
