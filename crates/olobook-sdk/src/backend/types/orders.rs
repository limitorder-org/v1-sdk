//! A wallet's orders and trades as the backend writes them (BACKEND_API 4.3): `openOrders`, `allOrders` and `order`'s
//! orders, in Binance's fields where they exist, each with its maker, its flip state and its Flip to Make pair, and
//! `myTrades`' two rows, a fill of the wallet's order and a take of its own.

use alloy_primitives::{Address, B256, U256};
use olobook_core::protocol::ids::{MarketId, Pos, Slot, Tick, VersionNo};
use olobook_core::protocol::intent::{OrderRef, Side};
use serde_json::Value;

use super::{amount_or_null, or_null, order_list_of, small, small_or_null};
use crate::wire::{self, WireError};

/// An order's kind (BACKEND_API 1.2, "An order's name").
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum OrderKind {
    /// `pool`: a pool order, by its position.
    Pool,
    /// `batch`: a batch sub-order, by its slot and index.
    Batch,
    /// `slot`: a slot whole, a batch settle's (4.4, 5.4).
    Slot,
    /// A value this version does not know, as sent (1.1).
    Other(String),
}

impl OrderKind {
    fn read(v: &Value) -> Result<Self, WireError> {
        Ok(match wire::text(v, "kind")? {
            "pool" => Self::Pool,
            "batch" => Self::Batch,
            "slot" => Self::Slot,
            other => Self::Other(other.to_owned()),
        })
    }
}

/// An order's name, `order` (BACKEND_API 1.2): the version it rests in, and what its kind names it by.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct OrderName {
    /// Pool, batch or slot.
    pub kind: OrderKind,
    /// The version of its market it rests in.
    pub version: VersionNo,
    /// A pool order's position.
    pub pos: Option<Pos>,
    /// A sub-order's or a whole slot's slot.
    pub slot: Option<Slot>,
    /// A sub-order's index in its slot.
    pub index: Option<u8>,
}

impl OrderName {
    /// `{ kind, version, pos, slot, index }`, the fields its kind does not have null.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        Ok(Self {
            kind: OrderKind::read(v)?,
            version: VersionNo(small(v, "version")?),
            pos: small_or_null(v, "pos")?.map(Pos),
            slot: small_or_null(v, "slot")?.map(Slot),
            index: small_or_null(v, "index")?,
        })
    }

    /// The order as an intent names it, so that a name read in an answer goes into a build (1.2); none for a kind this
    /// version does not know, or without a field its kind has.
    pub fn order(&self) -> Option<OrderRef> {
        let version = self.version;
        match self.kind {
            OrderKind::Pool => self.pos.map(|pos| OrderRef::Pool { version, pos }),
            OrderKind::Batch => self
                .slot
                .zip(self.index)
                .map(|(slot, index)| OrderRef::Batch {
                    version,
                    slot,
                    index,
                }),
            OrderKind::Slot => self.slot.map(|slot| OrderRef::Slot { version, slot }),
            OrderKind::Other(_) => None,
        }
    }
}

/// An order's status (BACKEND_API 4.3 `status`).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum OrderStatus {
    /// `NEW`: open, nothing filled.
    New,
    /// `PARTIALLY_FILLED`.
    PartiallyFilled,
    /// `FILLED`: filled, claimed or settled.
    Filled,
    /// `CANCELED`.
    Canceled,
    /// A value this version does not know, as sent (1.1).
    Other(String),
}

impl OrderStatus {
    fn read(v: &Value) -> Result<Self, WireError> {
        Ok(match wire::text(v, "status")? {
            "NEW" => Self::New,
            "PARTIALLY_FILLED" => Self::PartiallyFilled,
            "FILLED" => Self::Filled,
            "CANCELED" => Self::Canceled,
            other => Self::Other(other.to_owned()),
        })
    }
}

/// `BUY` (a bid) or `SELL` (an ask), of the field `name`.
pub(super) fn side(v: &Value, name: &str) -> Result<Side, WireError> {
    match wire::text(v, name)? {
        "BUY" => Ok(Side::Buy),
        "SELL" => Ok(Side::Sell),
        _ => Err(WireError {
            field: name.to_owned(),
            problem: "not BUY or SELL",
        }),
    }
}

/// A wallet's order (BACKEND_API 4.3): its type and time in force are always `LIMIT` and `GTC`, a resting order's.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Order {
    /// A pool order's id, `pos | tag << 206` (1.2; OLO_INDEXING 1.4); none for a sub-order.
    pub order_id: Option<U256>,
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
    /// Buy for a bid, sell for an ask.
    pub side: Side,
    /// Its tick's price (1.2).
    pub price: Option<String>,
    /// Its current tick.
    pub tick: Tick,
    /// Its filled total plus the amount it holds open, base wei: now while it is open, just before it closed once
    /// closed, so `orig_qty − executed_qty` is what still rests, after a modify too, as Binance's amend sets `origQty`.
    /// None for a closed order that closed before the indexing service's history begins or in a month of history it
    /// has dropped: the open amount then is not known (IS API 3.1 `closed.open`).
    pub orig_qty: Option<U256>,
    /// Its filled total, base wei.
    pub executed_qty: U256,
    /// Its status.
    pub status: OrderStatus,
    /// The base filled and not claimed yet.
    pub claimable: U256,
    /// Its creation's block time, unix milliseconds.
    pub time: u64,
    /// Its close's; none while it is open.
    pub closed_time: Option<u64>,
    /// Its creation's transaction.
    pub tx: B256,
    /// The account holding it, the wallet or one of its Broker clones (IS API 3.1).
    pub maker: Address,
    /// A flip of its pair would claim its fill now (IS ALGORITHMS 7.3); false for an order that is no Flip to Make
    /// leg.
    pub flip_pending: bool,
    /// The Flip to Make pair it was placed for, `"<clone>:<pairId>"` (IS API 3.1 `pair`), whether it is open or closed
    /// and whether the pair is still live; none for any other order. The legs of the live pairs are the `orders` of
    /// their [`OrderList`](super::OrderList)s (4.5).
    pub order_list_id: Option<String>,
}

impl Order {
    /// An order.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        Ok(Self {
            order_id: or_null(wire::field(v, "orderId")?, |_| wire::word(v, "orderId"))?,
            market_id: MarketId(small(v, "marketId")?),
            version: VersionNo(small(v, "version")?),
            kind: OrderKind::read(v)?,
            pos: small_or_null(v, "pos")?.map(Pos),
            slot: small_or_null(v, "slot")?.map(Slot),
            index: small_or_null(v, "index")?,
            side: side(v, "side")?,
            price: wire::text_or_null(v, "price")?,
            tick: Tick(small(v, "tick")?),
            orig_qty: amount_or_null(v, "origQty")?,
            executed_qty: wire::amount(v, "executedQty")?,
            status: OrderStatus::read(v)?,
            claimable: wire::amount(v, "claimable")?,
            time: wire::number(v, "time")?,
            closed_time: wire::number_or_null(v, "closedTime")?,
            tx: wire::hash(v, "tx")?,
            maker: wire::address(v, "maker")?,
            flip_pending: wire::flag(v, "flipPending")?,
            order_list_id: wire::text_or_null(v, "orderListId")?,
        })
    }
}

/// A page of a wallet's orders (BACKEND_API 4.3, `openOrders` and `allOrders`).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Orders {
    /// The block the indexing service was read at.
    pub as_of_block: u64,
    /// The orders: open ones newest first, closed ones newest closed first.
    pub orders: Vec<Order>,
    /// The next page's `before`, none on the last page.
    pub next: Option<String>,
}

impl Orders {
    /// The body of `openOrders` or `allOrders`.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        Ok(Self {
            as_of_block: wire::number(v, "asOfBlock")?,
            orders: wire::list(v, "orders")?
                .iter()
                .map(Order::read)
                .collect::<Result<_, _>>()?,
            next: wire::text_or_null(v, "next")?,
        })
    }
}

/// Which page of a wallet's orders or trades (BACKEND_API 4.3): of one market or of all, after a page's `next`, at most
/// `limit` (1 to 1,000; the backend's 100 when none).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OrderPage {
    /// The market, or every market.
    pub market: Option<MarketId>,
    /// `before`: the previous page's `next`.
    pub before: Option<String>,
    /// `limit`.
    pub limit: Option<u32>,
}

/// The order `GET order` looks for (BACKEND_API 4.3), by one name of the three and nothing of another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrderLookup {
    /// A pool order by its id.
    Id {
        /// `orderId`, `pos | tag << 206` (1.2; OLO_INDEXING 1.4), which holds its version but not its market. The
        /// backend refuses one whose tag is none of the market's versions' (`400 -1100`, `details.param` `orderId`).
        /// That does not catch every id of another market: two markets can have equal ids, and such an id, sent with
        /// the wrong market, names the order at its position in that market. Keep an order's market with its id.
        order_id: U256,
    },
    /// A pool order by its version and its position.
    Pool {
        /// `version`: the market's version the order is in.
        version: VersionNo,
        /// `pos`.
        pos: Pos,
    },
    /// A batch sub-order by its version, its maker, its slot and its index. A sub-order is its maker's in its version
    /// (OLO_INDEXING 5.3), so the wallet and its Broker clones, or two versions of a market, can each hold one at the
    /// same slot and index: the lookup names all four.
    Batch {
        /// `version`: the market's version the sub-order is in.
        version: VersionNo,
        /// `maker`: the account holding it, the wallet or one of its Broker clones at the view (an [`Order`]'s
        /// `maker`); another account answers `400 -1100` (BACKEND_API 4.3).
        maker: Address,
        /// `slot`.
        slot: Slot,
        /// `index`.
        index: u8,
    },
}

/// A fill of one of the wallet's orders (BACKEND_API 4.3, `myTrades` with `isMaker` true).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct MakerFill {
    /// `<block>.<logIndex>.<subIndex>`.
    pub id: String,
    /// The order is a bid.
    pub is_buyer: bool,
    /// Its market.
    pub market_id: MarketId,
    /// The order's tick's price (1.2).
    pub price: Option<String>,
    /// The order's tick.
    pub tick: Tick,
    /// The base filled, in wei.
    pub base: U256,
    /// Its quote, in wei.
    pub quote: U256,
    /// The maker's rebate, in wei.
    pub rebate: U256,
    /// Its block's time, unix milliseconds.
    pub time: u64,
    /// Its transaction.
    pub tx: B256,
    /// The name of the order filled.
    pub order: OrderName,
    /// The market's version the fill took (IS API 6.3).
    pub version: VersionNo,
    /// The order's Flip to Make pair, as [`Order::order_list_id`] names it; none for any other order, and for every one
    /// where the API is from before the field.
    pub order_list_id: Option<String>,
}

/// A take of the wallet's own (BACKEND_API 4.3, `myTrades` with `isMaker` false): a market order, or one of a swap's
/// takes.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct OwnTake {
    /// `<block>.<logIndex>`.
    pub id: String,
    /// The wallet bought base.
    pub is_buyer: bool,
    /// Its market.
    pub market_id: MarketId,
    /// Its quote / base before the fee (1.2).
    pub average_price: Option<String>,
    /// The first order's price.
    pub first_price: Option<String>,
    /// Its tick.
    pub first_tick: Tick,
    /// The last order's price.
    pub last_price: Option<String>,
    /// Its tick.
    pub last_tick: Tick,
    /// The base, in wei.
    pub base: U256,
    /// The quote before the fee, in wei.
    pub quote: U256,
    /// The fee, in wei.
    pub fee: U256,
    /// Its block's time, unix milliseconds.
    pub time: u64,
    /// Its transaction.
    pub tx: B256,
    /// The market's version the take filled (IS API 6.3).
    pub version: VersionNo,
}

/// A row of `myTrades` (BACKEND_API 4.3).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum MyTrade {
    /// A fill of the wallet's order.
    Fill(MakerFill),
    /// A take of its own.
    Take(OwnTake),
}

impl MakerFill {
    /// A fill of the wallet's order, `myTrades`' row with `isMaker` true.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        Ok(Self {
            id: wire::text(v, "id")?.to_owned(),
            is_buyer: wire::flag(v, "isBuyer")?,
            market_id: MarketId(small(v, "marketId")?),
            price: wire::text_or_null(v, "price")?,
            tick: Tick(small(v, "tick")?),
            base: wire::amount(v, "base")?,
            quote: wire::amount(v, "quote")?,
            rebate: wire::amount(v, "rebate")?,
            time: wire::number(v, "time")?,
            tx: wire::hash(v, "tx")?,
            order: OrderName::read(wire::field(v, "order")?)?,
            version: VersionNo(small(v, "version")?),
            order_list_id: order_list_of(v)?,
        })
    }
}

impl OwnTake {
    /// A take of the wallet's own, `myTrades`' row with `isMaker` false, as a history row's takes are written too
    /// (BACKEND_API 4.4).
    pub fn read(v: &Value) -> Result<Self, WireError> {
        Ok(Self {
            id: wire::text(v, "id")?.to_owned(),
            is_buyer: wire::flag(v, "isBuyer")?,
            market_id: MarketId(small(v, "marketId")?),
            average_price: wire::text_or_null(v, "averagePrice")?,
            first_price: wire::text_or_null(v, "firstPrice")?,
            first_tick: Tick(small(v, "firstTick")?),
            last_price: wire::text_or_null(v, "lastPrice")?,
            last_tick: Tick(small(v, "lastTick")?),
            base: wire::amount(v, "base")?,
            quote: wire::amount(v, "quote")?,
            fee: wire::amount(v, "fee")?,
            time: wire::number(v, "time")?,
            tx: wire::hash(v, "tx")?,
            version: VersionNo(small(v, "version")?),
        })
    }
}

impl MyTrade {
    /// A row, by its `isMaker`.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        if wire::flag(v, "isMaker")? {
            MakerFill::read(v).map(Self::Fill)
        } else {
            OwnTake::read(v).map(Self::Take)
        }
    }
}

/// A page of a wallet's trades (BACKEND_API 4.3, `myTrades`), newest first.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct MyTrades {
    /// The block the indexing service was read at.
    pub as_of_block: u64,
    /// The trades.
    pub trades: Vec<MyTrade>,
    /// The next page's `before`, none on the last page.
    pub next: Option<String>,
}

impl MyTrades {
    /// The body of `myTrades`.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        Ok(Self {
            as_of_block: wire::number(v, "asOfBlock")?,
            trades: wire::list(v, "trades")?
                .iter()
                .map(MyTrade::read)
                .collect::<Result<_, _>>()?,
            next: wire::text_or_null(v, "next")?,
        })
    }
}
