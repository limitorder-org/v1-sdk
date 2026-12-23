//! A level's orders as the backend writes them (BACKEND_API 2, "A level's orders"): with `depth`'s `orders=true`, each
//! level of the book with the resting orders that make it up, and each JIT level with its JIT orders, their
//! quantities summing to the level's base.

use alloy_primitives::{Address, U256};
use olobook_core::protocol::ids::{MarketId, Pos, Slot, VersionNo};
use serde_json::Value;

use super::{OrderKind, OrderName, owned, small};
use crate::wire::{self, WireError};

/// A resting order of a level of `bids` or `asks` (BACKEND_API 2, "A level's orders"): where it is, as an order's
/// (4.3), the account holding it and the wallet behind it, and its open amount.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct BookOrder {
    /// Its market.
    pub market_id: MarketId,
    /// Its version.
    pub version: VersionNo,
    /// Pool or batch.
    pub kind: OrderKind,
    /// A pool order's position.
    pub pos: Option<Pos>,
    /// A sub-order's slot.
    pub slot: Option<Slot>,
    /// A sub-order's index in its slot.
    pub index: Option<u8>,
    /// The account holding it, the wallet or one of its Broker clones (4.3).
    pub maker: Address,
    /// The wallet behind it: a Broker clone's owner, else the account itself (IS EVENTS 1.4).
    pub owner: Address,
    /// Its open amount, base wei.
    pub quantity: U256,
}

impl BookOrder {
    /// `{ marketId, version, kind, pos, slot, index, maker, owner, quantity }`.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        let at = OrderName::read(v)?;
        Ok(Self {
            market_id: MarketId(small(v, "marketId")?),
            version: at.version,
            kind: at.kind,
            pos: at.pos,
            slot: at.slot,
            index: at.index,
            maker: wire::address(v, "maker")?,
            owner: wire::address(v, "owner")?,
            quantity: wire::amount(v, "quantity")?,
        })
    }
}

/// A JIT order of a level of `jitBids` or `jitAsks` (BACKEND_API 2, "A level's orders"): what a flip of a Flip to Make
/// pair would add to the pair's other leg (IS ALGORITHMS 7.3).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct JitOrder {
    /// Its market.
    pub market_id: MarketId,
    /// The Broker clone whose leg is flip-pending.
    pub maker: Address,
    /// The clone's owner.
    pub owner: Address,
    /// Its pair, `"<clone>:<pairId>"` (4.3).
    pub order_list_id: String,
    /// `n − o`, what the flip adds to the other leg, base wei (IS ALGORITHMS 7.3).
    pub quantity: U256,
}

impl JitOrder {
    /// `{ marketId, maker, owner, orderListId, quantity }`.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        Ok(Self {
            market_id: MarketId(small(v, "marketId")?),
            maker: wire::address(v, "maker")?,
            owner: wire::address(v, "owner")?,
            order_list_id: owned(v, "orderListId")?,
            quantity: wire::amount(v, "quantity")?,
        })
    }
}
