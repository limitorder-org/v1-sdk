//! A market's book as the engine reads it (STATE.md 3, 5.1, 5.2; OLO_INDEXING 6, "Building a take"): one side's
//! orders, best price first and each tick in queue order, of one version or of every version, resting or crossing,
//! with what simulated fills left; and the depth BACKEND_API 2 serves (resting orders of every version, by tick, best
//! first; crossing orders only when asked; a pair's markets merged when asked), or one version's of one market. Apart
//! from it, the JIT levels: the Flip to Make pairs' flip-pending fills at their flip ticks (ALGORITHMS.md 7.3), which
//! are in no book (2).
//!
//! Each of the three depths also comes with its levels' orders, the levels the same (BACKEND_API 2, `GET depth` with
//! `orders`): a book level's orders with their makers, owners (EVENTS.md 1.4) and open amounts, a JIT level's JIT
//! orders with their clones, owners, pairs and sizes `n − o` (ALGORITHMS.md 7.3), each level's amount its orders' sum.
//! A side so listed stops at a number of orders: its levels end before the first whose orders would take it past that.

use alloy_primitives::{Address, U256};
use std::collections::{BTreeMap, BTreeSet};

use crate::derived::balances::flip_pending;
use crate::derived::error::DerivedError;
use crate::engine::overlay::{Overlay, SimOrder};
use crate::protocol::amount::pow10;
use crate::protocol::error::ArithmeticError;
use crate::protocol::ids::{MarketId, Tick, VersionNo};
use crate::state::{DeploymentState, Level, OrderKey, PositionKey, QueueKey};

/// One order of a side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BookOrder {
    /// The order.
    pub key: OrderKey,
    /// Its version.
    pub version: VersionNo,
    /// Its owner, its side, tick, q and open units (after simulated fills).
    pub order: SimOrder,
    /// Whether STATE.md 5.2 classes it crossing.
    pub crossing: bool,
}

impl BookOrder {
    /// The base wei it has open: `open × 10^q`.
    pub fn open_base(&self) -> Result<U256, ArithmeticError> {
        U256::from(self.order.open)
            .checked_mul(pow10(u32::from(self.order.q))?)
            .ok_or(ArithmeticError { op: "open base" })
    }

    /// Its maker: the address the chain holds as a pool order's owner (its Placed's `maker`, a clone for a clone's
    /// order, never its attribution), the slot's maker of a sub-order (OLO_INDEXING 2, 1.5; TRANSACTIONS 3, "Crossing":
    /// the request's maker is the wallet, or the clone it goes `via`).
    pub fn maker(&self) -> Address {
        match self.key {
            OrderKey::Pool(_) => self.order.maker,
            OrderKey::Batch((_, _, maker, _), _) => maker,
        }
    }
}

/// Which orders a side lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SideFilter {
    /// One version's orders, or every version's.
    pub version: Option<VersionNo>,
    /// Resting orders.
    pub resting: bool,
    /// Crossing orders.
    pub crossing: bool,
}

fn version_of(key: &OrderKey) -> VersionNo {
    match key {
        OrderKey::Pool((_, version, _)) | OrderKey::Batch((_, version, _, _), _) => *version,
    }
}

fn read(view: &Overlay<'_>, key: OrderKey) -> Option<SimOrder> {
    match key {
        OrderKey::Pool(position) => view.pool(position),
        OrderKey::Batch(slot, idx) => view.sub(slot, idx),
    }
}

/// A level's orders the filter keeps, in queue order (STATE.md 5.1: `queue` ordinal, none first, then identity);
/// the classes merged by that order.
fn level_orders(view: &Overlay<'_>, level: &Level, filter: SideFilter) -> Vec<BookOrder> {
    let mut keys: Vec<(QueueKey, bool)> = Vec::new();
    if filter.resting {
        keys.extend(level.resting.iter().map(|k| (*k, false)));
    }
    if filter.crossing {
        keys.extend(level.crossing.iter().map(|k| (*k, true)));
    }
    keys.sort();
    keys.into_iter()
        .filter(|((_, key), _)| filter.version.is_none_or(|v| version_of(key) == v))
        .filter_map(|((_, key), crossing)| {
            let order = read(view, key)?;
            (order.open > 0).then_some(BookOrder {
                key,
                version: version_of(&key),
                order,
                crossing,
            })
        })
        .collect()
}

/// One side of a market, best first: bids by tick descending, asks ascending, each tick in queue order; an order a
/// simulated place rested comes last at its tick (the newest), and one the view moved off its level is left there.
pub fn side(
    view: &Overlay<'_>,
    market: MarketId,
    is_bid: bool,
    filter: SideFilter,
) -> Vec<BookOrder> {
    let mut out: Vec<BookOrder> = Vec::new();
    for ((_, _, tick), level) in view.state().levels(market, is_bid) {
        out.extend(
            level_orders(view, level, filter)
                .into_iter()
                .filter(|o| o.order.is_bid == is_bid && o.order.tick == *tick),
        );
    }
    if filter.resting {
        for (key, order) in view.rested() {
            let fits = key.0 == market && order.is_bid == is_bid && order.open > 0;
            if !fits
                || filter.version.is_some_and(|v| v != key.1)
                || out.iter().any(|o| o.key == OrderKey::Pool(key))
            {
                continue;
            }
            let rest = BookOrder {
                key: OrderKey::Pool(key),
                version: key.1,
                order,
                crossing: false,
            };
            let better = |a: Tick, b: Tick| if is_bid { a > b } else { a < b };
            let at = out
                .iter()
                .position(|o| better(order.tick, o.order.tick))
                .unwrap_or(out.len());
            out.insert(at, rest);
        }
    }
    out
}

/// A depth's levels, best first: each tick and the base wei open there.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Depth {
    /// Bids, tick descending.
    pub bids: Vec<(Tick, U256)>,
    /// Asks, tick ascending.
    pub asks: Vec<(Tick, U256)>,
}

/// A level with the orders that make it up.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LevelWithOrders<O> {
    /// Its tick.
    pub tick: Tick,
    /// The base wei open there: its orders' quantities summed.
    pub amount: U256,
    /// Its orders.
    pub orders: Vec<O>,
}

/// A depth whose levels keep their orders, best first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DepthWithOrders<O> {
    /// Bids, tick descending.
    pub bids: Vec<LevelWithOrders<O>>,
    /// Asks, tick ascending.
    pub asks: Vec<LevelWithOrders<O>>,
}

impl<O> DepthWithOrders<O> {
    /// Its levels without their orders: each tick and the base wei open there.
    pub fn levels(&self) -> Depth {
        let amounts =
            |side: &[LevelWithOrders<O>]| side.iter().map(|l| (l.tick, l.amount)).collect();
        Depth {
            bids: amounts(&self.bids),
            asks: amounts(&self.asks),
        }
    }
}

/// An order of a book level, resting or (when asked) crossing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LevelOrder {
    /// The order: a pool position or a batch slot's sub-order index, with its market and version.
    pub key: OrderKey,
    /// Its maker ([`BookOrder::maker`]).
    pub maker: Address,
    /// The wallet behind it, `attr(maker)` (EVENTS.md 1.4): a clone's owner for a clone's order, else the maker.
    pub owner: Address,
    /// Its open amount, base wei, after simulated fills.
    pub quantity: U256,
}

/// A JIT order of a JIT level (ALGORITHMS.md 7.3): a flip-pending leg's, on its pair's other leg's side at that leg's
/// tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JitLevelOrder {
    /// The pair's market.
    pub market: MarketId,
    /// The clone whose leg is flip-pending.
    pub clone: Address,
    /// The clone's owner (EVENTS.md 1.4).
    pub owner: Address,
    /// The pair's id in the clone's strategy.
    pub pair_id: u32,
    /// Its size, `n − o`, base wei.
    pub quantity: U256,
}

/// BACKEND_API 2, `GET depth`: the resting orders of every version of `markets` (one market, or a pair's merged), at
/// their ticks before fees, the first `limit` levels of each side best first; crossing orders too when `crossing`.
pub fn depth(
    view: &Overlay<'_>,
    markets: &[MarketId],
    crossing: bool,
    limit: usize,
) -> Result<Depth, ArithmeticError> {
    depth_with_orders(view, markets, crossing, limit, usize::MAX).map(|d| d.levels())
}

/// `depth`'s levels with their orders, each level's by market, version and kind (pool orders first), then position: a
/// pool order's `pos`; a sub-order's slot and index, then its maker. Each side ends before the first level whose
/// orders would take it past `max_orders`.
pub fn depth_with_orders(
    view: &Overlay<'_>,
    markets: &[MarketId],
    crossing: bool,
    limit: usize,
    max_orders: usize,
) -> Result<DepthWithOrders<LevelOrder>, ArithmeticError> {
    let filter = SideFilter {
        version: None,
        resting: true,
        crossing,
    };
    let sides = (
        book_side(view, markets, true, filter)?,
        book_side(view, markets, false, filter)?,
    );
    Ok(list_sides(sides, limit, max_orders))
}

/// `depth` of one version of one market: its resting orders of `version` only, crossing ones too when `crossing`, the
/// first `limit` levels of each side best first. A take fills one version (OLO_INDEXING 6, "Versions"), so these are
/// the levels a take of that version can reach.
pub fn depth_of_version(
    view: &Overlay<'_>,
    market: MarketId,
    version: VersionNo,
    crossing: bool,
    limit: usize,
) -> Result<Depth, ArithmeticError> {
    depth_of_version_with_orders(view, market, version, crossing, limit, usize::MAX)
        .map(|d| d.levels())
}

/// `depth_of_version`'s levels with their orders, listed and bounded as `depth_with_orders` lists and bounds them.
pub fn depth_of_version_with_orders(
    view: &Overlay<'_>,
    market: MarketId,
    version: VersionNo,
    crossing: bool,
    limit: usize,
    max_orders: usize,
) -> Result<DepthWithOrders<LevelOrder>, ArithmeticError> {
    let filter = SideFilter {
        version: Some(version),
        resting: true,
        crossing,
    };
    let sides = (
        book_side(view, &[market], true, filter)?,
        book_side(view, &[market], false, filter)?,
    );
    Ok(list_sides(sides, limit, max_orders))
}

/// One side's levels by tick: the base wei open at each, and its orders.
type SideLevels<O> = BTreeMap<Tick, (U256, Vec<O>)>;

/// Adds `order`, of `quantity` base wei, to the level at `tick`.
fn add_order<O>(
    levels: &mut SideLevels<O>,
    tick: Tick,
    order: O,
    quantity: U256,
    op: &'static str,
) -> Result<(), ArithmeticError> {
    let (amount, orders) = levels.entry(tick).or_default();
    *amount = amount.checked_add(quantity).ok_or(ArithmeticError { op })?;
    orders.push(order);
    Ok(())
}

/// The orders `filter` keeps of `markets` on one side, by tick, each level's listed as `depth_with_orders` says.
fn book_side(
    view: &Overlay<'_>,
    markets: &[MarketId],
    is_bid: bool,
    filter: SideFilter,
) -> Result<SideLevels<LevelOrder>, ArithmeticError> {
    let mut levels = SideLevels::new();
    for market in markets {
        for order in side(view, *market, is_bid, filter) {
            let quantity = order.open_base()?;
            let entry = LevelOrder {
                key: order.key,
                maker: order.maker(),
                owner: order.order.owner,
                quantity,
            };
            add_order(&mut levels, order.order.tick, entry, quantity, "depth")?;
        }
    }
    // By market, version, kind (pool `false` before batch `true`), then position.
    for (_, orders) in levels.values_mut() {
        orders.sort_by_key(|o| match o.key {
            OrderKey::Pool((market, version, pos)) => {
                (market, version, false, pos.0, 0, Address::ZERO)
            }
            OrderKey::Batch((market, version, maker, slot), index) => {
                (market, version, true, u32::from(slot.0), index, maker)
            }
        });
    }
    Ok(levels)
}

/// A depth's sides, bids then asks, best first: the first `limit` levels of each, ending before the first level whose
/// orders would take the side past `max_orders`.
fn list_sides<O>(
    (bids, asks): (SideLevels<O>, SideLevels<O>),
    limit: usize,
    max_orders: usize,
) -> DepthWithOrders<O> {
    DepthWithOrders {
        bids: bounded(bids.into_iter().rev(), limit, max_orders),
        asks: bounded(asks.into_iter(), limit, max_orders),
    }
}

/// One side's levels, best first: the first `limit`, up to the first whose orders would take the count past
/// `max_orders`.
fn bounded<O>(
    best_first: impl Iterator<Item = (Tick, (U256, Vec<O>))>,
    limit: usize,
    max_orders: usize,
) -> Vec<LevelWithOrders<O>> {
    let mut count = 0usize;
    best_first
        .take(limit)
        .map_while(|(tick, (amount, orders))| {
            // The count of orders held in memory cannot reach usize::MAX; at the cap it still passes any smaller bound,
            // and `usize::MAX` (the level-only forms') bounds nothing.
            count = count.saturating_add(orders.len());
            (count <= max_orders).then_some(LevelWithOrders {
                tick,
                amount,
                orders,
            })
        })
        .collect()
}

/// The JIT levels of `markets` (one market, or a pair's merged), the first `limit` of each side best first: each
/// flip-pending leg's JIT order (ALGORITHMS.md 7.3), on its pair's other leg's side at that leg's tick, in the
/// market's current version, of size `n − o`, summed per tick. Each leg of every live pair of the markets is judged on
/// its own, so a pair whose legs both filled can show on both sides. They are no book's (ALGORITHMS.md 2): a take on
/// the book cannot fill them, only a route's hop that carries the flip (`engine::jit`).
pub fn jit_depth(
    state: &DeploymentState,
    markets: &[MarketId],
    limit: usize,
) -> Result<Depth, DerivedError> {
    jit_depth_with_orders(state, markets, limit, usize::MAX).map(|d| d.levels())
}

/// `jit_depth`'s levels with their JIT orders, each level's by market, clone, then pair id. Each side ends before the
/// first level whose JIT orders would take it past `max_orders`.
pub fn jit_depth_with_orders(
    state: &DeploymentState,
    markets: &[MarketId],
    limit: usize,
    max_orders: usize,
) -> Result<DepthWithOrders<JitLevelOrder>, DerivedError> {
    // Each leg's position once: a position holds one record, a leg of at most one pair (its clone's strategy's).
    let legs: BTreeSet<PositionKey> = state
        .book()
        .flip_pairs()
        .filter(|(_, pair)| markets.contains(&pair.market_id))
        .flat_map(|(_, pair)| {
            [pair.bid_pos, pair.ask_pos].map(|pos| (pair.market_id, pair.version, pos))
        })
        .collect();
    let (mut bids, mut asks) = (SideLevels::new(), SideLevels::new());
    for key in legs {
        let Some(jit) = flip_pending(state, key)? else {
            continue;
        };
        let order = JitLevelOrder {
            market: key.0,
            clone: jit.clone,
            // `attr(clone)` (EVENTS.md 1.4): a flip-pending leg's clone is registered (ALGORITHMS.md 7.3, step 1).
            owner: state
                .book()
                .broker(jit.clone)
                .map_or(jit.clone, |b| b.owner),
            pair_id: jit.pair_id,
            quantity: jit.size(),
        };
        let side = if jit.is_bid { &mut bids } else { &mut asks };
        add_order(side, jit.tick, order, jit.size(), "JIT depth")?;
    }
    for (_, orders) in bids.values_mut().chain(asks.values_mut()) {
        orders.sort_by_key(|o| (o.market, o.clone, o.pair_id));
    }
    Ok(list_sides((bids, asks), limit, max_orders))
}

#[cfg(test)]
mod tests;
