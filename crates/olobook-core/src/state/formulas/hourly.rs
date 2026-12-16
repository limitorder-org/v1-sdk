//! The hourly values (ALGORITHMS.md 9.2): per owner and market, in the market's quote wei, asks and bids alike, the
//! value of the owner's live book orders with something open, `Σ quoteDown(open, tick)`, and of the JIT orders of its
//! flip-pending legs (7.3), `Σ quoteDown(n − o, t)` at the tick `t` of each leg's other leg, where a router's take
//! finds them. Other filled, unclaimed amounts do not count. 7.3's "now" is the time the value is for: the hour `H` of
//! an hourly value, whatever blocks without logs were applied before it, or the time of a read.

use alloy_primitives::{Address, U256};
use std::collections::BTreeMap;

use crate::protocol::error::ArithmeticError;
use crate::protocol::grid::quote_down;
use crate::protocol::ids::{MarketId, Tick};
use crate::state::deployment::{DeploymentState, OrderKey};
use crate::state::formulas::flip::{FlipPendingError, flip_pending};

/// An order's tick and open base wei when it is live; none otherwise.
pub(crate) fn open_order(state: &DeploymentState, order: OrderKey) -> Option<(Tick, U256)> {
    match order {
        OrderKey::Pool(key) => state
            .book()
            .position(key)
            .filter(|record| record.is_live())
            .map(|record| (record.tick, record.open)),
        OrderKey::Batch(key, idx) => state
            .book()
            .slot(key)
            .and_then(|slot| slot.orders.get(usize::from(idx)))
            .and_then(Option::as_ref)
            .filter(|record| record.is_live())
            .map(|record| (record.tick, record.open)),
    }
}

/// An owner's nonzero value per market, from the state as it stands, its flip-pending legs judged at `now` (ALGORITHMS.md
/// 9.2, 7.3): an hourly value at its hour, or `V_now` of 9.1 at the read's time.
pub(crate) fn owner_values(
    state: &DeploymentState,
    owner: Address,
    now: u64,
) -> Result<BTreeMap<MarketId, U256>, FlipPendingError> {
    let mut out: BTreeMap<MarketId, U256> = BTreeMap::new();
    for order in state.owned(owner) {
        // The book order: what it has open, at its tick.
        if let Some((tick, open)) = open_order(state, *order) {
            add(&mut out, order.market(), quote_down(open, tick)?)?;
        }
        // A flip-pending leg's JIT order: `n − o` at the other leg's tick. The other leg's own `o` is a book order
        // above, so the two never count the same amount.
        if let OrderKey::Pool(key) = order
            && let Some(jit) = flip_pending(state, *key, now)?
        {
            add(&mut out, order.market(), quote_down(jit.size(), jit.tick)?)?;
        }
    }
    Ok(out)
}

/// Adds a nonzero `value` to the market's sum.
fn add(
    out: &mut BTreeMap<MarketId, U256>,
    market: MarketId,
    value: U256,
) -> Result<(), ArithmeticError> {
    if value.is_zero() {
        return Ok(());
    }
    let sum = out.entry(market).or_default();
    *sum = sum.checked_add(value).ok_or(ArithmeticError {
        op: "an hourly value",
    })?;
    Ok(())
}

/// Every owner's nonzero value per market for the hour `hour`, from the state as it stands (ALGORITHMS.md 9.2: rows of
/// 0 are not written).
pub(crate) fn values(
    state: &DeploymentState,
    hour: u64,
) -> Result<BTreeMap<(Address, MarketId), U256>, FlipPendingError> {
    let mut out = BTreeMap::new();
    for (owner, _) in state.owners() {
        for (market, value) in owner_values(state, *owner, hour)? {
            out.insert((*owner, market), value);
        }
    }
    Ok(out)
}
