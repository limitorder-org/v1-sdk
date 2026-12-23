//! A take's walk exactly as the book runs it (OLO_INDEXING 3: base mode, quote mode's budget Q* and its cap per decade,
//! the exact sum aligned to its lowest decade with one rounding, AmountOverflow at 2^235, SellBelowFee, FOK; 3.1: pool
//! entries and batch groups, an entry's tick the taker's bound; v1-core `OloBookTakes`, whose arithmetic `running`
//! follows step for step), and a takeThenRest's rest (OLO_INDEXING 3, "takeThenRest"). The fills are written to the
//! overlay as the walk goes; a take's prices are ALGORITHMS.md 2's, from its totals and its fills. `listed` walks the
//! orders a list names, read once, at as many amounts as a build tries.

mod listed;
mod running;

pub(crate) use listed::{Listed, Tail};
use running::{Walk, arith};

use alloy_primitives::{Address, U256};

use crate::derived::error::DerivedError;
use crate::derived::prices::{self, TakePrices};
use crate::engine::error::TakeRefusal;
use crate::engine::overlay::{Overlay, SimOrder, position, slot_key};
use crate::protocol::grid::{Stored, is_maker_tick, meets_min_quote, quote_up};
use crate::protocol::ids::{Pos, Tick};
use crate::protocol::params::{RestParams, Tag, TakeParams, mode};
use crate::protocol::take_list::{BatchGroup, ListItem, PoolEntry, TakeList};
use crate::state::{OrderKey, VersionKey, attr};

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

impl SimFill {
    fn of(key: OrderKey, order: SimOrder, units: u32) -> Self {
        Self {
            order: key,
            owner: order.owner,
            tick: order.tick,
            q: order.q,
            units,
        }
    }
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

impl TakeOutcome {
    /// What the taker pays and receives: a buy's quote and fee for its base, a sale's base for its quote less the fee.
    pub fn amounts(&self, is_buy: bool) -> (U256, U256) {
        if is_buy {
            (self.quote_amount, self.base)
        } else {
            (self.base, self.quote_amount)
        }
    }
}

/// A take's prices (ALGORITHMS.md 2: the first and last fills' `P(t)`, `quote / base` before the fee and with it), from
/// the take's own totals and its fills in walk order; none when nothing filled (no Take event). An answer's average
/// price is `engine::estimate`'s.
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

/// A walk over the view: each order it reaches is filled there, so that a list naming one twice reads what the first
/// left.
struct OnView<'v, 'a> {
    view: &'v mut Overlay<'a>,
    walk: Walk,
    fills: Vec<SimFill>,
}

impl OnView<'_, '_> {
    /// The walk's fill of an order on the view.
    fn reach(
        &mut self,
        key: OrderKey,
        order: Option<SimOrder>,
        entry_tick: u32,
    ) -> Result<(), TakeRefusal> {
        let Some(order) = order else {
            return Ok(());
        };
        let units = self.walk.reach(order, entry_tick)?;
        if units != 0 {
            match key {
                OrderKey::Pool(position) => self.view.fill_pool(position, order, units),
                OrderKey::Batch(slot, idx) => self.view.fill_sub(slot, idx, order, units),
            }
            self.fills.push(SimFill::of(key, order, units));
        }
        Ok(())
    }

    fn pool_entry(&mut self, version: VersionKey, entry: PoolEntry) -> Result<(), TakeRefusal> {
        let key = position(version, entry.pos);
        self.reach(OrderKey::Pool(key), self.view.pool(key), entry.tick)
    }

    fn group(&mut self, version: VersionKey, group: &BatchGroup) -> Result<(), TakeRefusal> {
        let key = slot_key(version, group.maker, group.slot);
        let named = (0u8..4).filter(|idx| group.mask >> idx & 1 == 1);
        for (idx, tick) in named.zip(&group.ticks) {
            if self.walk.remaining.is_zero() {
                break;
            }
            self.reach(OrderKey::Batch(key, idx), self.view.sub(key, idx), *tick)?;
        }
        Ok(())
    }

    /// `_fillSegments`: the list in order, stopping once no base is left (base mode).
    fn segments(
        &mut self,
        version: Option<VersionKey>,
        list: &TakeList,
    ) -> Result<(), TakeRefusal> {
        // A word no version has names no order: every entry is skipped.
        let Some(version) = version else {
            return Ok(());
        };
        for item in list.items() {
            if self.walk.remaining.is_zero() {
                break;
            }
            match item {
                ListItem::Pool(entry) => self.pool_entry(version, entry)?,
                ListItem::Batch(group) => self.group(version, &group)?,
            }
        }
        Ok(())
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
    let mut walk = Walk::new(buy, fee_ppm, amount, mode::QUOTE, U256::ZERO);
    for &(tick, q, units) in fills {
        let unit = running::pow10(u32::from(q))?;
        if walk.affordable(units, unit, tick)? < U256::from(units) {
            return Err(arith("fills past the budget"));
        }
        walk.absorb(U256::from(units), unit, tick)?;
    }
    let (tick, q) = next;
    Ok(!walk
        .affordable(1, running::pow10(u32::from(q))?, tick)?
        .is_zero())
}

/// The version a market word and a params tag name: `k | tag << 174` (OLO_INDEXING 3: the book forms it so, with
/// no read), resolved against the state.
fn version_named(view: &Overlay<'_>, k: U256, tag: Tag) -> Result<Option<VersionKey>, TakeRefusal> {
    let bits = tag.bits().map_err(|_| arith("tag"))?;
    // 50 bits moved to 174-223: none leaves the word.
    let c = k | bits.wrapping_shl(174);
    Ok(view.version_of(c))
}

/// The fee of a version's takes, 0 for a word no version has.
fn fee_of(view: &Overlay<'_>, version: Option<VersionKey>) -> u32 {
    version
        .and_then(|key| view.state().book().version(key))
        .map_or(0, |v| v.fee_ppm)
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
    let fee_ppm = fee_of(view, version);
    let mut on = OnView {
        view,
        walk: Walk::new(p.buy_base, fee_ppm, p.amount, p.mode, p.max_left),
        fills: Vec::new(),
    };
    on.segments(version, list)?;
    on.walk.finish(on.fills)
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
    let fee_ppm = fee_of(view, version);
    let mut on = OnView {
        view,
        walk: Walk::new(p.buy_base, fee_ppm, p.amount, p.mode, U256::ZERO),
        fills: Vec::new(),
    };
    on.segments(version, list)?;
    let (walk, fills) = (on.walk, on.fills);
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
    Ok((walk.finish(fills)?, rest))
}

/// Quote mode's budget on the exact quote, Q* = n / y (`_quoteBudget`), for a take of `amount` quote wei at
/// `fee_ppm`.
pub fn budget(buy: bool, amount: U256, fee_ppm: u32) -> Result<(U256, U256), TakeRefusal> {
    Walk::new(buy, fee_ppm, amount, mode::QUOTE, U256::ZERO).budget()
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
