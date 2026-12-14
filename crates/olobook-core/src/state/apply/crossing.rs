//! Crossing classes (STATE.md 5.2): after each event, in every market whose orders it changed, the orders it placed
//! or gave a new queue ordinal (which it left without a class) are classified in queue order against the resting
//! tops, each resting arrival joining them; then every crossing order that crosses no resting opposite order any more
//! rests, in queue order. Ticks are compared as they are, over every version; equal ticks never cross.

use std::collections::BTreeSet;

use crate::protocol::ids::{MarketId, Tick};
use crate::state::apply::context::LogAt;
use crate::state::deployment::{DeploymentState, OrderKey, Positions, QueueKey, Slots};
use crate::state::error::ApplyError;

/// The best resting bid and ask of a market: the highest tick of a resting bid, the lowest of a resting ask.
fn resting_tops(state: &DeploymentState, market: MarketId) -> (Option<Tick>, Option<Tick>) {
    let top = |is_bid| {
        state
            .levels(market, is_bid)
            .find(|(_, level)| !level.resting.is_empty())
            .map(|((_, _, tick), _)| *tick)
    };
    (top(true), top(false))
}

/// An order's side and tick, when it is in the book (live, something open).
fn in_book(state: &DeploymentState, order: OrderKey) -> Option<(bool, Tick, QueueKey)> {
    match order {
        OrderKey::Pool(key) => state
            .book()
            .position(key)
            .filter(|record| record.is_live() && !record.open.is_zero())
            .map(|record| (record.is_bid, record.tick, (record.queue, order))),
        OrderKey::Batch(key, idx) => state
            .book()
            .slot(key)
            .and_then(|slot| slot.orders.get(usize::from(idx)))
            .and_then(Option::as_ref)
            .filter(|record| record.is_live() && !record.open.is_zero())
            .map(|record| (record.is_bid, record.tick, (record.queue, order))),
    }
}

/// Stores an order's class.
fn store(
    state: &mut DeploymentState,
    at: &LogAt,
    order: OrderKey,
    crossing: bool,
) -> Result<(), ApplyError> {
    match order {
        OrderKey::Pool(key) => {
            let mut record = state
                .book()
                .position(key)
                .ok_or(at.state("a classified order without its record"))?
                .clone();
            record.crossing = Some(crossing);
            state
                .set::<Positions>(key, Some(record))
                .map_err(|e| at.invariant(e))
        }
        OrderKey::Batch(key, idx) => {
            let mut slot = state
                .book()
                .slot(key)
                .ok_or(at.state("a classified order without its slot"))?
                .clone();
            let record = slot
                .orders
                .get_mut(usize::from(idx))
                .and_then(Option::as_mut)
                .ok_or(at.state("a classified order without its record"))?;
            record.crossing = Some(crossing);
            state
                .set::<Slots>(key, Some(slot))
                .map_err(|e| at.invariant(e))
        }
    }
}

/// Whether an order at `tick` crosses the resting tops: a bid above the best resting ask, an ask below the best
/// resting bid.
fn crosses(is_bid: bool, tick: Tick, bid: Option<Tick>, ask: Option<Tick>) -> bool {
    if is_bid {
        ask.is_some_and(|ask| tick > ask)
    } else {
        bid.is_some_and(|bid| tick < bid)
    }
}

/// A resting order at `tick` joins the tops.
fn join(is_bid: bool, tick: Tick, bid: &mut Option<Tick>, ask: &mut Option<Tick>) {
    if is_bid {
        *bid = Some(bid.map_or(tick, |bid| bid.max(tick)));
    } else {
        *ask = Some(ask.map_or(tick, |ask| ask.min(tick)));
    }
}

/// Settles a market's classes after an event (STATE.md 5.2), `pending` its arrivals.
pub(crate) fn settle_market(
    state: &mut DeploymentState,
    at: &LogAt,
    market: MarketId,
    pending: &BTreeSet<OrderKey>,
) -> Result<(), ApplyError> {
    // 1. Tops: the arrivals have no class yet, so the resting orders are the others'.
    let (mut bid, mut ask) = resting_tops(state, market);
    // 2. Arrivals, in queue order.
    let mut arrivals: Vec<(QueueKey, bool, Tick)> = pending
        .iter()
        .filter_map(|order| in_book(state, *order))
        .map(|(is_bid, tick, queue)| (queue, is_bid, tick))
        .collect();
    arrivals.sort_by_key(|arrival| arrival.0);
    for (queue, is_bid, tick) in arrivals {
        let crossing = crosses(is_bid, tick, bid, ask);
        if !crossing {
            join(is_bid, tick, &mut bid, &mut ask);
        }
        store(state, at, queue.1, crossing)?;
    }
    // 3. Release: the crossing orders a resting top can no longer hold crossing, in queue order. Each release only
    // raises the resting bid or lowers the ask, so the candidates are fixed up front: crossing asks at or above the
    // resting bid, crossing bids at or below the resting ask.
    let mut candidates: Vec<(QueueKey, bool, Tick)> = Vec::new();
    for is_bid in [true, false] {
        for ((_, _, tick), level) in state.levels(market, is_bid) {
            let reachable = if is_bid {
                ask.is_none_or(|ask| *tick <= ask)
            } else {
                bid.is_none_or(|bid| *tick >= bid)
            };
            if reachable {
                candidates.extend(level.crossing.iter().map(|queue| (*queue, is_bid, *tick)));
            }
        }
    }
    candidates.sort_by_key(|candidate| candidate.0);
    for (queue, is_bid, tick) in candidates {
        if crosses(is_bid, tick, bid, ask) {
            continue;
        }
        join(is_bid, tick, &mut bid, &mut ask);
        store(state, at, queue.1, false)?;
    }
    Ok(())
}
