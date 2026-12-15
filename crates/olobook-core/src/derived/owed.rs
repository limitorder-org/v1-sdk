//! What a live book order holds and what a claim of it would pay now (ALGORITHMS.md 6 "Unclaimed", 7.1): settle(r)'s
//! proceeds and maker part for a pool order (EVENTS.md 1.8), and a batch sub-order's split share of what a claim of its
//! slot would pay (ALGORITHMS.md 6.1). The amounts are `state::formulas::settle`'s, the reducer's own.

use alloy_primitives::{Address, U256};

use crate::derived::error::DerivedError;
use crate::protocol::grid::fee_down;
use crate::protocol::ids::{MarketId, Tick, VersionNo};
use crate::state::formulas::settle::{Settle, call_part, split};
use crate::state::types::Version;
use crate::state::{DeploymentState, OrderKey, SlotKey};

/// A live book order's fields, pool or batch alike.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LiveOrder {
    /// Its identity.
    pub key: OrderKey,
    /// Its market.
    pub market: MarketId,
    /// Its version.
    pub version: VersionNo,
    /// The maker as logged: a clone for a Broker's order.
    pub maker: Address,
    /// The attributed owner (EVENTS.md 1.4).
    pub owner: Address,
    /// Its side.
    pub is_bid: bool,
    /// Its tick.
    pub tick: Tick,
    /// Its q.
    pub q: u8,
    /// Open base wei.
    pub open: U256,
    /// Filled, unclaimed base wei.
    pub unclaimed: U256,
}

/// The live record at `key`, or none.
pub fn live_order(state: &DeploymentState, key: OrderKey) -> Option<LiveOrder> {
    match key {
        OrderKey::Pool(position) => {
            let record = state.book().position(position).filter(|r| r.is_live())?;
            Some(LiveOrder {
                key,
                market: position.0,
                version: position.1,
                maker: record.maker,
                owner: record.owner,
                is_bid: record.is_bid,
                tick: record.tick,
                q: record.q,
                open: record.open,
                unclaimed: record.unclaimed,
            })
        }
        OrderKey::Batch(slot, idx) => {
            let record = state
                .book()
                .slot(slot)
                .and_then(|s| s.orders.get(usize::from(idx)))
                .and_then(Option::as_ref)
                .filter(|r| r.is_live())?;
            Some(LiveOrder {
                key,
                market: slot.0,
                version: slot.1,
                maker: slot.2,
                owner: record.owner,
                is_bid: record.is_bid,
                tick: record.tick,
                q: record.q,
                open: record.open,
                unclaimed: record.unclaimed,
            })
        }
    }
}

/// An order's version: its fee and maker share.
pub(crate) fn version_of(
    state: &DeploymentState,
    market: MarketId,
    version: VersionNo,
) -> Result<&Version, DerivedError> {
    state
        .book()
        .version((market, version))
        .ok_or(DerivedError::UnknownVersion { market, version })
}

/// What a claim of an order would pay now (ALGORITHMS.md 7.1).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Owed {
    /// The fills' proceeds: an ask's `quoteDown(unclaimed, tick)` in quote, a bid's `unclaimed` in base.
    pub proceeds: U256,
    /// The maker part, quote wei: settle(r)'s for a pool order, the split share for a batch sub-order (6).
    pub part: U256,
}

/// What a claim of `order` would pay now: nothing when it has no unclaimed fills.
pub fn owed(state: &DeploymentState, order: &LiveOrder) -> Result<Owed, DerivedError> {
    if order.unclaimed.is_zero() {
        return Ok(Owed::default());
    }
    let version = version_of(state, order.market, order.version)?;
    let paid = Settle::of(
        order.unclaimed,
        order.tick,
        order.is_bid,
        version.fee_ppm,
        version.maker_bps,
    )?;
    let part = match order.key {
        OrderKey::Pool(_) => paid.part,
        OrderKey::Batch(slot, idx) => {
            let parts = slot_parts(state, slot, version)?;
            parts.get(usize::from(idx)).copied().unwrap_or_default()
        }
    };
    Ok(Owed {
        proceeds: paid.proceeds,
        part,
    })
}

/// A slot's unclaimed maker parts (ALGORITHMS.md 6, "Unclaimed, batch sub-order"): over its sub-orders with fills,
/// `fee_i = feeDown(fills_i, tick_i, feePpm)`, `part = floor(Σ fee_i × makerBps / 10^4)`, sub-order i's
/// `split(part, fee)_i` (6.1). A live sub-order's `unclaimed` is its fills (STATE.md 2's invariant).
pub fn slot_parts(
    state: &DeploymentState,
    slot: SlotKey,
    version: &Version,
) -> Result<[U256; 4], DerivedError> {
    let mut fees = [U256::ZERO; 4];
    if let Some(found) = state.book().slot(slot) {
        for (fee, record) in fees.iter_mut().zip(found.orders.iter()) {
            if let Some(record) = record.as_ref().filter(|r| r.is_live()) {
                *fee = fee_down(record.unclaimed, record.tick, version.fee_ppm)?;
            }
        }
    }
    let (_, part) = call_part(fees, version.maker_bps)?;
    Ok(split(part, fees)?)
}
