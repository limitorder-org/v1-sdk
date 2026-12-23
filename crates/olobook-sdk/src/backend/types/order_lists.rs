//! A wallet's live Flip to Make pairs as the backend writes them (BACKEND_API 4.5, `openOrderList`): the indexing
//! service's (IS API 6.7), each an order list of its two legs, as Binance's `openOrderList` lists an order list's linked
//! orders, each leg an order of 4.3 with its stored amount, and the JIT orders a flip of the pair would add now
//! (IS ALGORITHMS 7.3).

use alloy_primitives::{Address, B256, U256};
use olobook_core::protocol::ids::{MarketId, Tick, VersionNo};
use olobook_core::protocol::intent::Side;
use serde_json::Value;

use super::orders::{Order, side};
use super::{amount_or_null, or_null, owned, small};
use crate::wire::{self, WireError};

/// A value of each of a pair's legs (BACKEND_API 4.5 `{ bid, ask }`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Legs<T> {
    /// The bid leg's.
    pub bid: T,
    /// The ask leg's.
    pub ask: T,
}

impl<T> Legs<T> {
    fn read(
        v: &Value,
        read: impl Fn(&Value, &str) -> Result<T, WireError>,
    ) -> Result<Self, WireError> {
        Ok(Self {
            bid: read(v, "bid")?,
            ask: read(v, "ask")?,
        })
    }
}

/// A leg that holds an order (BACKEND_API 4.5 `orders`).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct OrderListLeg {
    /// The order, as 4.3 writes one.
    pub order: Order,
    /// `storedQty`: the amount its latest placement, modify or flip stored, base wei, so that `stored_qty − (orig_qty −
    /// executed_qty)` is what its fills took since it last grew (IS ALGORITHMS 11.5); none when the indexing service no
    /// longer holds that row.
    pub stored_qty: Option<U256>,
}

impl OrderListLeg {
    /// An order with its `storedQty`.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        Ok(Self {
            order: Order::read(v)?,
            stored_qty: amount_or_null(v, "storedQty")?,
        })
    }
}

/// A JIT order a flip of a pair would add now (BACKEND_API 4.5 `pending`): on the other leg's side at its tick, in the
/// market's current version.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct PendingFlip {
    /// Its side.
    pub side: Side,
    /// Its tick.
    pub tick: Tick,
    /// Its tick's price (1.2).
    pub price: Option<String>,
    /// `n − o`, what the flip adds to that leg, base wei.
    pub quantity: U256,
}

impl PendingFlip {
    /// `{ side, tick, price, quantity }`.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        Ok(Self {
            side: side(v, "side")?,
            tick: Tick(small(v, "tick")?),
            price: wire::text_or_null(v, "price")?,
            quantity: wire::amount(v, "quantity")?,
        })
    }
}

/// A live Flip to Make pair as an order list of its two legs (BACKEND_API 4.5).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct OrderList {
    /// `"<clone>:<pairId>"` (4.3).
    pub order_list_id: String,
    /// `contingencyType`, `"FTM"`.
    pub contingency_type: String,
    /// The Broker clone hosting it.
    pub clone: Address,
    /// The clone's strategy.
    pub strategy: Address,
    /// Its id in the strategy.
    pub pair_id: u32,
    /// Its market.
    pub market_id: MarketId,
    /// The version it lives in.
    pub version: VersionNo,
    /// Its bid leg's tick.
    pub bid_tick: Tick,
    /// Its price (1.2).
    pub bid_price: Option<String>,
    /// Its ask leg's tick.
    pub ask_tick: Tick,
    /// Its price.
    pub ask_price: Option<String>,
    /// Its legs that hold an order, the bid's first; an empty leg is absent, its tick still given above.
    pub orders: Vec<OrderListLeg>,
    /// The flips that grew each leg over the pair's life.
    pub flips: Legs<u64>,
    /// Its round trips (IS ALGORITHMS 11.4).
    pub round_trips: u64,
    /// Its round trips of the last 24 hours; none when the indexing service's history does not cover them.
    pub round_trips_24h: Option<u64>,
    /// Its hosting's block time, unix milliseconds; none when the indexing service holds no hosting row.
    pub hosted_time: Option<u64>,
    /// Its hosting's transaction, likewise.
    pub hosted_tx: Option<B256>,
    /// Its legs' amounts right after the hosting, base wei, likewise.
    pub hosted_qty: Option<Legs<U256>>,
    /// Its last amend or relocation in its version, unix milliseconds, or none (IS ALGORITHMS 11.5).
    pub updated_time: Option<u64>,
    /// The JIT orders a flip of it would add now, one per flip-pending leg, the bid leg's first; empty when neither
    /// leg is flip-pending. They are olobook-core's at the answer's view.
    pub pending: Vec<PendingFlip>,
}

impl OrderList {
    /// An order list.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        Ok(Self {
            order_list_id: owned(v, "orderListId")?,
            contingency_type: owned(v, "contingencyType")?,
            clone: wire::address(v, "clone")?,
            strategy: wire::address(v, "strategy")?,
            pair_id: small(v, "pairId")?,
            market_id: MarketId(small(v, "marketId")?),
            version: VersionNo(small(v, "version")?),
            bid_tick: Tick(small(v, "bidTick")?),
            bid_price: wire::text_or_null(v, "bidPrice")?,
            ask_tick: Tick(small(v, "askTick")?),
            ask_price: wire::text_or_null(v, "askPrice")?,
            orders: wire::list(v, "orders")?
                .iter()
                .map(OrderListLeg::read)
                .collect::<Result<_, _>>()?,
            flips: Legs::read(wire::field(v, "flips")?, wire::number)?,
            round_trips: wire::number(v, "roundTrips")?,
            round_trips_24h: wire::number_or_null(v, "roundTrips24h")?,
            hosted_time: wire::number_or_null(v, "hostedTime")?,
            hosted_tx: wire::hash_or_null(v, "hostedTx")?,
            hosted_qty: or_null(wire::field(v, "hostedQty")?, |q| {
                Legs::read(q, wire::amount)
            })?,
            updated_time: wire::number_or_null(v, "updatedTime")?,
            pending: wire::list(v, "pending")?
                .iter()
                .map(PendingFlip::read)
                .collect::<Result<_, _>>()?,
        })
    }
}

/// A wallet's live Flip to Make pairs (BACKEND_API 4.5), by clone, then pair id; not paged.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct OrderLists {
    /// The block the indexing service was read at.
    pub as_of_block: u64,
    /// The pairs.
    pub order_lists: Vec<OrderList>,
}

impl OrderLists {
    /// The body of `openOrderList`, beside its view.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        Ok(Self {
            as_of_block: wire::number(v, "asOfBlock")?,
            order_lists: wire::list(v, "orderLists")?
                .iter()
                .map(OrderList::read)
                .collect::<Result<_, _>>()?,
        })
    }
}
