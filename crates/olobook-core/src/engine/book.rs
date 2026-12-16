//! A market's book as the engine reads it (STATE.md 3, 5.1, 5.2; OLO_INDEXING 6, "Building a take"): one side's
//! orders, best price first and each tick in queue order, of one version or of every version, resting or crossing,
//! with what simulated fills left; and the depth BACKEND_API 2 serves (resting orders of every version, by tick, best
//! first; crossing orders only when asked; a pair's markets merged when asked), or one version's of one market. Apart
//! from it, the JIT levels: the Flip to Make pairs' flip-pending fills at their flip ticks (ALGORITHMS.md 7.3), which
//! are in no book (2).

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

/// BACKEND_API 2, `GET depth`: the resting orders of every version of `markets` (one market, or a pair's merged), at
/// their ticks before fees, the first `limit` levels of each side best first; crossing orders too when `crossing`.
pub fn depth(
    view: &Overlay<'_>,
    markets: &[MarketId],
    crossing: bool,
    limit: usize,
) -> Result<Depth, ArithmeticError> {
    let filter = SideFilter {
        version: None,
        resting: true,
        crossing,
    };
    levels(view, markets, filter, limit)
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
    let filter = SideFilter {
        version: Some(version),
        resting: true,
        crossing,
    };
    levels(view, &[market], filter, limit)
}

/// The orders `filter` keeps of `markets`, summed per tick, the first `limit` levels of each side best first.
fn levels(
    view: &Overlay<'_>,
    markets: &[MarketId],
    filter: SideFilter,
    limit: usize,
) -> Result<Depth, ArithmeticError> {
    let mut sides = [BTreeMap::<Tick, U256>::new(), BTreeMap::new()];
    for (index, is_bid) in [(0, true), (1, false)] {
        let Some(levels) = sides.get_mut(index) else {
            continue;
        };
        for market in markets {
            for order in side(view, *market, is_bid, filter) {
                let open = order.open_base()?;
                let level = levels.entry(order.order.tick).or_insert(U256::ZERO);
                *level = level
                    .checked_add(open)
                    .ok_or(ArithmeticError { op: "depth" })?;
            }
        }
    }
    let [bids, asks] = sides;
    Ok(Depth {
        bids: bids.into_iter().rev().take(limit).collect(),
        asks: asks.into_iter().take(limit).collect(),
    })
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
    // Each leg's position once: a position holds one record, a leg of at most one pair (its clone's strategy's).
    let legs: BTreeSet<PositionKey> = state
        .book()
        .flip_pairs()
        .filter(|(_, pair)| markets.contains(&pair.market_id))
        .flat_map(|(_, pair)| {
            [pair.bid_pos, pair.ask_pos].map(|pos| (pair.market_id, pair.version, pos))
        })
        .collect();
    let (mut bids, mut asks) = (BTreeMap::<Tick, U256>::new(), BTreeMap::<Tick, U256>::new());
    for key in legs {
        let Some(jit) = flip_pending(state, key)? else {
            continue;
        };
        let side = if jit.is_bid { &mut bids } else { &mut asks };
        let level = side.entry(jit.tick).or_insert(U256::ZERO);
        *level = level
            .checked_add(jit.size())
            .ok_or(ArithmeticError { op: "JIT depth" })?;
    }
    Ok(Depth {
        bids: bids.into_iter().rev().take(limit).collect(),
        asks: asks.into_iter().take(limit).collect(),
    })
}

#[cfg(test)]
mod tests;
