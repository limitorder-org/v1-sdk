//! The hourly values (ALGORITHMS.md 9.2): per owner and market, the value of the owner's live book orders with
//! something open, `Σ quoteDown(open, tick)` in the market's quote wei, asks and bids alike.

use alloy_primitives::{Address, U256};
use std::collections::BTreeMap;

use crate::protocol::error::ArithmeticError;
use crate::protocol::grid::quote_down;
use crate::protocol::ids::{MarketId, Tick};
use crate::state::deployment::{DeploymentState, OrderKey};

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

/// An owner's nonzero value per market, from the state as it stands (ALGORITHMS.md 9.2): `V_now` of 9.1.
pub(crate) fn owner_values(
    state: &DeploymentState,
    owner: Address,
) -> Result<BTreeMap<MarketId, U256>, ArithmeticError> {
    let mut out: BTreeMap<MarketId, U256> = BTreeMap::new();
    for order in state.owned(owner) {
        let Some((tick, open)) = open_order(state, *order) else {
            continue;
        };
        if open.is_zero() {
            continue;
        }
        let value = quote_down(open, tick)?;
        if value.is_zero() {
            continue;
        }
        let sum = out.entry(order.market()).or_default();
        *sum = sum.checked_add(value).ok_or(ArithmeticError {
            op: "an hourly value",
        })?;
    }
    Ok(out)
}

/// Every owner's nonzero value per market, from the state as it stands (ALGORITHMS.md 9.2: rows of 0 are not written).
pub(crate) fn values(
    state: &DeploymentState,
) -> Result<BTreeMap<(Address, MarketId), U256>, ArithmeticError> {
    let mut out = BTreeMap::new();
    for (owner, _) in state.owners() {
        for (market, value) in owner_values(state, *owner)? {
            out.insert((*owner, market), value);
        }
    }
    Ok(out)
}
