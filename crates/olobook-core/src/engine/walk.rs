//! A take's walk exactly as the book runs it (OLO_INDEXING 3: base mode, quote mode's budget Q* and its cap per
//! decade, the exact sum aligned to its lowest decade with one rounding, AmountOverflow at 2^235, SellBelowFee, FOK;
//! 3.1: pool entries and batch groups, an entry's tick the taker's bound; v1-core `OloBookTakes`, whose `_accrue`,
//! `_quoteBudget`, `_quoteCap`, `_affordable` and `_finishTake` this follows step for step), and a takeThenRest's
//! rest (OLO_INDEXING 3, "takeThenRest"). The fills are written to the overlay as the walk goes; a take's prices are
//! ALGORITHMS.md 2's, from its totals and its fills (BACKEND_API 3.4, 3.6).

use alloy_primitives::{Address, U256};

use crate::derived::error::DerivedError;
use crate::derived::prices::{self, TakePrices};
use crate::engine::error::TakeRefusal;
use crate::engine::overlay::{Overlay, SimOrder, position, slot_key};
use crate::protocol::error::ArithmeticError;
use crate::protocol::grid::{Stored, is_maker_tick, meets_min_quote, price, quote_up};
use crate::protocol::ids::{Pos, Tick};
use crate::protocol::params::{RestParams, Tag, TakeParams, mode};
use crate::protocol::take_list::{BatchGroup, PoolEntry, Segment, TakeList};
use crate::state::{OrderKey, VersionKey, attr};

/// The exact sum's limit (`SUM_LIMIT`).
const SUM_LIMIT: U256 = U256::from_limbs([0, 0, 0, 1 << 43]);
/// A quote budget's whole part past this reverts AmountOverflow (2^126).
const BUDGET_LIMIT: U256 = U256::from_limbs([0, 1 << 62, 0, 0]);
/// The decade at which a mantissa is quote wei (`EXP_OFFSET`).
const UNIT_DECADE: u32 = 43;
/// Parts per million.
const PPM: u64 = 1_000_000;
/// The mode bits a take reads: the settle bits, QUOTE and FOK.
const TAKE_BITS: u8 = mode::WALLET | mode::AUTO | mode::CALLBACK | mode::QUOTE | mode::FOK;
/// The mode bits a takeThenRest reads: the settle bits and the rest's probes.
const REST_BITS: u8 = mode::WALLET | mode::AUTO | mode::CALLBACK | 0x70;

/// One fill of a simulated take: the order, its tick and q, and the units taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SimFill {
    /// The order filled.
    pub order: OrderKey,
    /// Its owner.
    pub owner: Address,
    /// Its tick.
    pub tick: Tick,
    /// Its q.
    pub q: u8,
    /// The units taken.
    pub units: u32,
}

/// What a take filled and settles (OLO_INDEXING 3: the returned amounts and the Take event's values).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TakeOutcome {
    /// The base filled (`baseAmount`).
    pub base: U256,
    /// The exact quote rounded once, before the fee (the event's `quote`).
    pub quote: U256,
    /// The fee.
    pub fee: U256,
    /// What a buy pays (`quote + fee`) or a sell receives (`quote - fee`): `quoteAmount`.
    pub quote_amount: U256,
    /// The fills, in walk order; none when nothing filled (no Take event).
    pub fills: Vec<SimFill>,
}

/// A take's prices (ALGORITHMS.md 2: the first and last fills' `P(t)`, `quote / base` before the fee and with it;
/// BACKEND_API 3.4, a quote's `averagePrice`, and 3.6, `estimated.averagePrice`), from the take's own totals and its
/// fills in walk order; none when nothing filled (no Take event, BACKEND_API 3.6: "null when nothing fills").
pub fn take_prices(is_buy: bool, take: &TakeOutcome) -> Result<Option<TakePrices>, DerivedError> {
    let (Some(first), Some(last)) = (take.fills.first(), take.fills.last()) else {
        return Ok(None);
    };
    prices::take_prices(
        is_buy, take.base, take.quote, take.fee, first.tick, last.tick,
    )
    .map(Some)
}

/// A takeThenRest's rest (OLO_INDEXING 3): what is left after the fills, stored as `toUnits` of it, resting when worth
/// minQuote at the limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RestOutcome {
    /// The base not filled.
    pub left: U256,
    /// The amount stored, `units × 10^q` (0 when nothing rests).
    pub stored: U256,
    /// The rest's escrow: an ask's stored base, a bid's `quoteUp(stored, limit)` (0 when nothing rests).
    pub escrow: U256,
    /// Where it landed, when it rests.
    pub landed: Option<Pos>,
}

/// The walk's running state (`Walk`).
struct Walk {
    remaining: U256,
    sum: U256,
    low: u32,
    cap: U256,
    quote_mode: bool,
    buy: bool,
    amount: U256,
    max_left: U256,
    fee_ppm: u32,
    fok: bool,
    fills: Vec<SimFill>,
}

fn arith(op: &'static str) -> TakeRefusal {
    TakeRefusal::Arithmetic(ArithmeticError { op })
}

fn pow10(exp: u32) -> Result<U256, TakeRefusal> {
    Ok(crate::protocol::amount::pow10(exp)?)
}

fn mul(a: U256, b: U256) -> Result<U256, TakeRefusal> {
    a.checked_mul(b).ok_or(arith("walk mul"))
}

fn div(a: U256, b: U256) -> Result<U256, TakeRefusal> {
    a.checked_div(b).ok_or(arith("walk div"))
}

fn sub(a: U256, b: U256) -> Result<U256, TakeRefusal> {
    a.checked_sub(b).ok_or(arith("walk sub"))
}

fn add(a: U256, b: U256) -> Result<U256, TakeRefusal> {
    a.checked_add(b).ok_or(arith("walk add"))
}

fn div_up(a: U256, b: U256) -> Result<U256, TakeRefusal> {
    let q = div(a, b)?;
    if mul(q, b)? == a {
        Ok(q)
    } else {
        add(q, U256::from(1u8))
    }
}

impl Walk {
    /// `_accrue`: a fill of `amount` base wei at `tick` added to the sum when its decade is not the sum's.
    fn accrue(&mut self, amount: U256, tick: Tick) -> Result<(), TakeRefusal> {
        let p = price(tick);
        let v = mul(amount, U256::from(p.mantissa))?;
        if self.sum.is_zero() {
            self.sum = v;
            self.low = p.decade;
            return Ok(());
        }
        if p.decade > self.low {
            // decade > low on this branch.
            let f = pow10(p.decade.saturating_sub(self.low))?;
            if v > div(SUM_LIMIT, f)? {
                return Err(TakeRefusal::AmountOverflow);
            }
            self.sum = add(self.sum, mul(v, f)?)?;
        } else {
            // decade < low here: the caller adds a fill in the sum's decade itself.
            let f = pow10(self.low.saturating_sub(p.decade))?;
            if self.sum > div(SUM_LIMIT, f)? {
                return Err(TakeRefusal::AmountOverflow);
            }
            self.sum = add(mul(self.sum, f)?, v)?;
            self.low = p.decade;
        }
        if self.sum >= SUM_LIMIT {
            return Err(TakeRefusal::AmountOverflow);
        }
        Ok(())
    }

    /// `_quoteBudget`: Q* = n / y.
    fn budget(&self) -> Result<(U256, U256), TakeRefusal> {
        let ppm = U256::from(PPM);
        let fee = U256::from(self.fee_ppm);
        if !self.buy {
            let rest = sub(ppm, fee)?;
            let rest = if rest.is_zero() {
                U256::from(1u8)
            } else {
                rest
            };
            return Ok((mul(self.amount, ppm)?, rest));
        }
        if fee.is_zero() {
            return Ok((self.amount, U256::from(1u8)));
        }
        let n1 = div(mul(self.amount, ppm)?, add(ppm, fee)?)?;
        let n2 = mul(sub(sub(self.amount, n1)?, U256::from(1u8))?, ppm)?;
        Ok(if mul(n1, fee)? >= n2 {
            (n1, U256::from(1u8))
        } else {
            (n2, fee)
        })
    }

    /// `_quoteCap`: the most the sum may reach aligned at `decade`.
    fn cap_at(&self, decade: u32) -> Result<U256, TakeRefusal> {
        let (n, y) = self.budget()?;
        let whole = div(n, y)?;
        if whole > BUDGET_LIMIT {
            return Err(TakeRefusal::AmountOverflow);
        }
        if decade >= UNIT_DECADE {
            return div(whole, pow10(decade.saturating_sub(UNIT_DECADE))?);
        }
        // decade < 43 on this branch.
        let k = pow10(UNIT_DECADE.saturating_sub(decade))?;
        let rem = n.checked_rem(y).ok_or(arith("walk rem"))?;
        add(mul(whole, k)?, div(mul(rem, k)?, y)?)
    }

    /// `_affordable`: the most of `open` units at `tick`, each `unit` base wei, the budget still affords.
    fn affordable(&mut self, open: u32, unit: U256, tick: Tick) -> Result<U256, TakeRefusal> {
        let p = price(tick);
        let per_unit = mul(unit, U256::from(p.mantissa))?;
        // Each decade difference below is taken on the branch that orders the two decades.
        let room = if !self.sum.is_zero() && p.decade >= self.low {
            div(
                div(sub(self.cap, self.sum)?, per_unit)?,
                pow10(p.decade.saturating_sub(self.low))?,
            )?
        } else {
            let mut scaled = U256::ZERO;
            if !self.sum.is_zero() {
                // A lower decade than the sum's on this branch.
                let f = pow10(self.low.saturating_sub(p.decade))?;
                if self.sum > div(SUM_LIMIT, f)? {
                    return Err(TakeRefusal::AmountOverflow);
                }
                scaled = mul(self.sum, f)?;
            }
            let cap = self.cap_at(p.decade)?;
            let room = div(sub(cap, scaled)?, per_unit)?;
            if !room.is_zero() {
                self.cap = cap;
            }
            room
        };
        Ok(room.min(U256::from(open)))
    }

    /// One order reached by an entry: skipped (nothing open, the taker's own side, worse than the entry's tick) or
    /// filled with the whole units base mode or the budget allows. Returns the units taken.
    fn reach(&mut self, order: SimOrder, entry_tick: u32) -> Result<u32, TakeRefusal> {
        let worse = if self.buy {
            order.tick.0 > entry_tick
        } else {
            order.tick.0 < entry_tick
        };
        if order.open == 0 || order.is_bid == self.buy || worse {
            return Ok(0);
        }
        let unit = pow10(u32::from(order.q))?;
        let x = if self.quote_mode {
            self.affordable(order.open, unit, order.tick)?
        } else {
            div(self.remaining, unit)?.min(U256::from(order.open))
        };
        let units = u32::try_from(x).map_err(|_| arith("walk units"))?;
        if units == 0 {
            return Ok(0);
        }
        self.absorb(x, unit, order.tick)?;
        Ok(units)
    }

    /// `x` units of `unit` base wei at `tick` taken: the base left, and the exact sum.
    fn absorb(&mut self, x: U256, unit: U256, tick: Tick) -> Result<(), TakeRefusal> {
        let amount = mul(x, unit)?;
        self.remaining = sub(self.remaining, amount)?;
        let p = price(tick);
        if p.decade == self.low {
            self.sum = add(self.sum, mul(amount, U256::from(p.mantissa))?)?;
        } else {
            self.accrue(amount, tick)?;
        }
        Ok(())
    }

    fn pool_entry(
        &mut self,
        view: &mut Overlay<'_>,
        version: VersionKey,
        entry: PoolEntry,
    ) -> Result<(), TakeRefusal> {
        let key = position(version, entry.pos);
        let Some(order) = view.pool(key) else {
            return Ok(());
        };
        let units = self.reach(order, entry.tick)?;
        if units != 0 {
            view.fill_pool(key, order, units);
            self.fills.push(SimFill {
                order: OrderKey::Pool(key),
                owner: order.owner,
                tick: order.tick,
                q: order.q,
                units,
            });
        }
        Ok(())
    }

    fn group(
        &mut self,
        view: &mut Overlay<'_>,
        version: VersionKey,
        group: &BatchGroup,
    ) -> Result<(), TakeRefusal> {
        let key = slot_key(version, group.maker, group.slot);
        let mut ticks = group.ticks.iter();
        for idx in 0u8..4 {
            if self.remaining.is_zero() {
                break;
            }
            if group.mask >> idx & 1 == 0 {
                continue;
            }
            let Some(&entry_tick) = ticks.next() else {
                break;
            };
            let Some(order) = view.sub(key, idx) else {
                continue;
            };
            let units = self.reach(order, entry_tick)?;
            if units != 0 {
                view.fill_sub(key, idx, order, units);
                self.fills.push(SimFill {
                    order: OrderKey::Batch(key, idx),
                    owner: order.owner,
                    tick: order.tick,
                    q: order.q,
                    units,
                });
            }
        }
        Ok(())
    }

    /// `_fillSegments`: the list in order, stopping once no base is left (base mode).
    fn segments(
        &mut self,
        view: &mut Overlay<'_>,
        version: Option<VersionKey>,
        list: &TakeList,
    ) -> Result<(), TakeRefusal> {
        // A word no version has names no order: every entry is skipped.
        let Some(version) = version else {
            return Ok(());
        };
        for segment in &list.segments {
            match segment {
                Segment::Pool(entries) => {
                    for entry in entries {
                        if self.remaining.is_zero() {
                            break;
                        }
                        self.pool_entry(view, version, *entry)?;
                    }
                }
                Segment::Batch(groups) => {
                    for group in groups {
                        if self.remaining.is_zero() {
                            break;
                        }
                        self.group(view, version, group)?;
                    }
                }
            }
            if self.remaining.is_zero() {
                break;
            }
        }
        Ok(())
    }

    /// `_finishTake`: the quote rounded once, SellBelowFee, FOK.
    fn finish(self) -> Result<TakeOutcome, TakeRefusal> {
        if self.fills.is_empty() {
            if self.fok && self.amount > self.max_left {
                return Err(TakeRefusal::FokNotFilled);
            }
            return Ok(TakeOutcome::default());
        }
        let ppm = U256::from(self.fee_ppm);
        // low ≥ 43 on the first branch, below it on the second: neither difference saturates.
        let (quote, fee) = if self.low >= UNIT_DECADE {
            let quote = mul(self.sum, pow10(self.low.saturating_sub(UNIT_DECADE))?)?;
            (quote, div_up(mul(quote, ppm)?, U256::from(PPM))?)
        } else {
            let d = pow10(UNIT_DECADE.saturating_sub(self.low))?;
            let quote = if self.buy {
                div_up(self.sum, d)?
            } else {
                div(self.sum, d)?
            };
            (
                quote,
                div_up(mul(self.sum, ppm)?, mul(U256::from(PPM), d)?)?,
            )
        };
        let start = if self.quote_mode {
            U256::MAX
        } else {
            self.amount
        };
        let base = sub(start, self.remaining)?;
        let quote_amount = if self.buy {
            add(quote, fee)?
        } else {
            if fee >= quote {
                return Err(TakeRefusal::SellBelowFee);
            }
            sub(quote, fee)?
        };
        if self.fok {
            let left = if self.quote_mode {
                sub(self.amount, quote_amount)?
            } else {
                self.remaining
            };
            if left > self.max_left {
                return Err(TakeRefusal::FokNotFilled);
            }
        }
        Ok(TakeOutcome {
            base,
            quote,
            fee,
            quote_amount,
            fills: self.fills,
        })
    }
}

/// A quote-mode take of `amount` quote wei at `fee_ppm` that filled `fills` (each `(tick, q, units)`, in walk order):
/// whether `_affordable` would still let it take one unit of an order at `next` (`(tick, q)`), as the walk decides
/// its next fill (OLO_INDEXING 3, quote mode; v1-core `_affordable`, `_quoteCap`). A take whose next unit does not fit
/// filled its amount to its unit (BACKEND_API 4.2). Fills the budget could not have afforded
/// are no walk of this take: an arithmetic refusal.
pub fn one_more_unit_fits(
    buy: bool,
    amount: U256,
    fee_ppm: u32,
    fills: &[(Tick, u8, u32)],
    next: (Tick, u8),
) -> Result<bool, TakeRefusal> {
    let mut walk = Walk {
        remaining: U256::MAX,
        sum: U256::ZERO,
        low: 0,
        cap: U256::ZERO,
        quote_mode: true,
        buy,
        amount,
        max_left: U256::ZERO,
        fee_ppm,
        fok: false,
        fills: Vec::new(),
    };
    for &(tick, q, units) in fills {
        let unit = pow10(u32::from(q))?;
        if walk.affordable(units, unit, tick)? < U256::from(units) {
            return Err(arith("fills past the budget"));
        }
        walk.absorb(U256::from(units), unit, tick)?;
    }
    let (tick, q) = next;
    Ok(!walk.affordable(1, pow10(u32::from(q))?, tick)?.is_zero())
}

/// The version a market word and a params tag name: `k | tag << 174` (OLO_INDEXING 3: the book forms it so, with
/// no read), resolved against the state.
fn version_named(view: &Overlay<'_>, k: U256, tag: Tag) -> Result<Option<VersionKey>, TakeRefusal> {
    let bits = tag.bits().map_err(|_| arith("tag"))?;
    // 50 bits moved to 174-223: none leaves the word.
    let c = k | bits.wrapping_shl(174);
    Ok(view.version_of(c))
}

fn new_walk(
    view: &Overlay<'_>,
    version: Option<VersionKey>,
    buy: bool,
    amount: U256,
    mode_byte: u8,
    max_left: U256,
) -> Walk {
    let fee_ppm = version
        .and_then(|key| view.state().book().version(key))
        .map_or(0, |v| v.fee_ppm);
    let quote_mode = mode_byte & mode::QUOTE != 0;
    Walk {
        remaining: if quote_mode { U256::MAX } else { amount },
        sum: U256::ZERO,
        low: 0,
        cap: U256::ZERO,
        quote_mode,
        buy,
        amount,
        max_left,
        fee_ppm,
        fok: mode_byte & mode::FOK != 0,
        fills: Vec::new(),
    }
}

/// `take(k, list, p)` (and `takeAndPay`, which walks alike) on the view: BadFlags, ZeroSize, the walk, the end.
pub fn take(
    view: &mut Overlay<'_>,
    k: U256,
    p: &TakeParams,
    list: &TakeList,
) -> Result<TakeOutcome, TakeRefusal> {
    if p.mode & !TAKE_BITS != 0 {
        return Err(TakeRefusal::BadFlags);
    }
    if p.amount.is_zero() {
        return Err(TakeRefusal::ZeroSize);
    }
    let version = version_named(view, k, p.tag)?;
    let mut walk = new_walk(view, version, p.buy_base, p.amount, p.mode, p.max_left);
    walk.segments(view, version, list)?;
    walk.finish()
}

/// The base a base-mode walk of `take(k, list, p)` fills before the end's checks (SellBelowFee, FOK) on a copy of the
/// view: what the walk reaches, whether or not the take then reverts.
pub fn walked_base(
    view: &Overlay<'_>,
    k: U256,
    p: &TakeParams,
    list: &TakeList,
) -> Result<U256, TakeRefusal> {
    let mut view = view.clone();
    let version = version_named(&view, k, p.tag)?;
    let mut walk = new_walk(
        &view,
        version,
        p.buy_base,
        p.amount,
        p.mode & !mode::QUOTE,
        p.max_left,
    );
    walk.segments(&mut view, version, list)?;
    sub(p.amount, walk.remaining)
}

/// `takeThenRest(k, list, p)` by `taker` on the view: the fills in the version the tag names, then the rest in the
/// market's current version when its stored amount is worth minQuote at the limit, landing at `pos` or one of its
/// probes.
pub fn take_then_rest(
    view: &mut Overlay<'_>,
    taker: Address,
    k: U256,
    p: &RestParams,
    list: &TakeList,
) -> Result<(TakeOutcome, RestOutcome), TakeRefusal> {
    if p.mode & !REST_BITS != 0 {
        return Err(TakeRefusal::BadFlags);
    }
    if p.amount.is_zero() {
        return Err(TakeRefusal::ZeroSize);
    }
    let version = version_named(view, k, p.tag)?;
    let mut walk = new_walk(view, version, p.buy_base, p.amount, p.mode, U256::ZERO);
    walk.segments(view, version, list)?;
    let left = walk.remaining;
    let market = crate::protocol::config_word::ConfigWord::decode(k);
    let listed = view.state().book().market(market.market_id);
    let stored = Stored::of(left)?;
    let stored_amount = stored.amount()?;
    let rests = meets_min_quote(stored_amount, p.limit_tick, market.min_quote)?;
    if !left.is_zero() && !is_maker_tick(p.limit_tick, market.spacing) {
        return Err(TakeRefusal::TickOutOfRange);
    }
    let mut rest = RestOutcome {
        left,
        stored: U256::ZERO,
        escrow: U256::ZERO,
        landed: None,
    };
    if rests {
        let Some(listed) = listed.filter(|m| m.key == k) else {
            return Err(TakeRefusal::UnknownMarket);
        };
        let current = (listed.market_id, listed.current_version);
        let probes = (p.mode & 0x70) >> 4;
        let landed = land(view, current, p.pos, probes).ok_or(TakeRefusal::SlotBusy)?;
        let is_bid = p.buy_base;
        let escrow = if is_bid {
            quote_up(stored_amount, p.limit_tick)?
        } else {
            stored_amount
        };
        view.rest_pool(
            position(current, landed),
            SimOrder {
                maker: taker,
                owner: attr(view.state(), taker),
                is_bid,
                tick: p.limit_tick,
                q: stored.q,
                open: stored.units,
            },
        );
        rest = RestOutcome {
            left,
            stored: stored_amount,
            escrow,
            landed: Some(landed),
        };
    }
    Ok((walk.finish()?, rest))
}

/// Quote mode's budget on the exact quote, Q* = n / y (`_quoteBudget`), for a take of `amount` quote wei at
/// `fee_ppm`.
pub fn budget(buy: bool, amount: U256, fee_ppm: u32) -> Result<(U256, U256), TakeRefusal> {
    Walk {
        remaining: U256::MAX,
        sum: U256::ZERO,
        low: 0,
        cap: U256::ZERO,
        quote_mode: true,
        buy,
        amount,
        max_left: U256::ZERO,
        fee_ppm,
        fok: false,
        fills: Vec::new(),
    }
    .budget()
}

/// What a list can fill at all: every listed order the walk reaches on the consumed side filled whole, in list order,
/// on a copy of the view (a list naming an order twice fills it once). The base and the fills, with no exact sum.
pub fn capacity(
    view: &Overlay<'_>,
    k: U256,
    tag: Tag,
    buy: bool,
    list: &TakeList,
) -> Result<(U256, Vec<SimFill>), TakeRefusal> {
    let mut view = view.clone();
    let version = version_named(&view, k, tag)?;
    let mut base = U256::ZERO;
    let mut fills = Vec::new();
    let Some(version) = version else {
        return Ok((base, fills));
    };
    let mut reach = |view: &mut Overlay<'_>,
                     key: OrderKey,
                     order: SimOrder,
                     entry_tick: u32|
     -> Result<(), TakeRefusal> {
        let worse = if buy {
            order.tick.0 > entry_tick
        } else {
            order.tick.0 < entry_tick
        };
        if order.open == 0 || order.is_bid == buy || worse {
            return Ok(());
        }
        base = add(
            base,
            mul(U256::from(order.open), pow10(u32::from(order.q))?)?,
        )?;
        fills.push(SimFill {
            order: key,
            owner: order.owner,
            tick: order.tick,
            q: order.q,
            units: order.open,
        });
        match key {
            OrderKey::Pool(position) => view.fill_pool(position, order, order.open),
            OrderKey::Batch(slot, idx) => view.fill_sub(slot, idx, order, order.open),
        }
        Ok(())
    };
    for segment in &list.segments {
        match segment {
            Segment::Pool(entries) => {
                for entry in entries {
                    let key = position(version, entry.pos);
                    if let Some(order) = view.pool(key) {
                        reach(&mut view, OrderKey::Pool(key), order, entry.tick)?;
                    }
                }
            }
            Segment::Batch(groups) => {
                for group in groups {
                    let key = slot_key(version, group.maker, group.slot);
                    let mut ticks = group.ticks.iter();
                    for idx in (0u8..4).filter(|i| group.mask >> i & 1 == 1) {
                        let Some(&tick) = ticks.next() else { break };
                        if let Some(order) = view.sub(key, idx) {
                            reach(&mut view, OrderKey::Batch(key, idx), order, tick)?;
                        }
                    }
                }
            }
        }
    }
    Ok((base, fills))
}

/// Where a place lands: `pos` or the first free of `pos + 1 .. pos + probes` (mod 2^32), `None` when all are busy.
pub fn land(view: &Overlay<'_>, version: VersionKey, pos: Pos, probes: u8) -> Option<Pos> {
    (0..=u32::from(probes))
        // A position is a u32 that wraps past 2^32 - 1 (OLO_INDEXING 3, the probes "mod 2^32").
        .map(|i| Pos(pos.0.wrapping_add(i)))
        .find(|candidate| !view.busy(position(version, *candidate)))
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod vectors;
