//! A wallet's history as the backend writes it (BACKEND_API 4.4): the indexing service's merged list (IS API 6.3, IS
//! ALGORITHMS 10), newest first, each row with its key, time, transaction, market and version and its kind's fields,
//! in the API's encodings (1.2), paged by the indexing service's cursors (1.6). An amount the indexing service gives
//! none of is none; a kind this version does not know is read as [`HistoryEvent::Other`] (1.1).

use alloy_primitives::{Address, B256, U256};
use olobook_core::protocol::ids::{MarketId, Tick, VersionNo};
use olobook_core::protocol::intent::Side;
use serde_json::Value;

use super::orders::{OrderName, OwnTake, side};
use super::{amount_or_null, order_list_of, owned, small, small_or_null};
use crate::wire::{self, WireError};

/// What a wallet's read looks at (BACKEND_API 4.4, 5.4): one market, or a pair's markets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarketScope {
    /// One market, `marketId`.
    Market(MarketId),
    /// A pair, `base` and `quote`: its tokens' markets.
    Pair {
        /// The base token.
        base: Address,
        /// The quote token.
        quote: Address,
    },
}

impl MarketScope {
    /// The request's parameters: `marketId`, or `base` and `quote`.
    pub(crate) fn query(self) -> Vec<(&'static str, String)> {
        match self {
            Self::Market(m) => vec![("marketId", m.0.to_string())],
            Self::Pair { base, quote } => vec![
                ("base", wire::write_address(base)),
                ("quote", wire::write_address(quote)),
            ],
        }
    }
}

/// A kind of history row (BACKEND_API 4.4 `kinds`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum HistoryKind {
    /// `fill`.
    Fill,
    /// `claim`.
    Claim,
    /// `cancel`.
    Cancel,
    /// `market`.
    Market,
    /// `swap`.
    Swap,
    /// `flip`.
    Flip,
    /// `batch_settle`.
    BatchSettle,
    /// `pair_hosted`.
    PairHosted,
    /// `pair_updated`.
    PairUpdated,
    /// `pair_moved`.
    PairMoved,
    /// `pair_cancelled`.
    PairCancelled,
}

impl HistoryKind {
    /// Its name in `kinds` and in a row's `kind`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Fill => "fill",
            Self::Claim => "claim",
            Self::Cancel => "cancel",
            Self::Market => "market",
            Self::Swap => "swap",
            Self::Flip => "flip",
            Self::BatchSettle => "batch_settle",
            Self::PairHosted => "pair_hosted",
            Self::PairUpdated => "pair_updated",
            Self::PairMoved => "pair_moved",
            Self::PairCancelled => "pair_cancelled",
        }
    }
}

/// Which page of a wallet's history (BACKEND_API 4.4).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HistoryQuery {
    /// `kinds`, each named once (a kind named twice is refused, `400 -1100`); every kind when empty.
    pub kinds: Vec<HistoryKind>,
    /// A market or a pair; every market when none.
    pub scope: Option<MarketScope>,
    /// `before`: the previous page's `next`.
    pub before: Option<String>,
    /// `limit`, 1 to 1,000; the backend's 100 when none.
    pub limit: Option<u32>,
}

/// The order a row is about (BACKEND_API 4.4): its name, its side, its tick and its tick's price (1.2).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct HistoryOrder {
    /// Its name (1.2).
    pub order: OrderName,
    /// Buy for a bid, sell for an ask.
    pub side: Side,
    /// Its tick.
    pub tick: Tick,
    /// Its tick's price.
    pub price: Option<String>,
}

impl HistoryOrder {
    fn read(v: &Value) -> Result<Self, WireError> {
        Ok(Self {
            order: OrderName::read(wire::field(v, "order")?)?,
            side: side(v, "side")?,
            tick: Tick(small(v, "tick")?),
            price: wire::text_or_null(v, "price")?,
        })
    }
}

/// A swap of the wallet's own through the router, at its last take (BACKEND_API 4.4 `swap`): the indexing service's,
/// each side's fields none when not determined (IS ALGORITHMS 10.1). A side paid in the chain's native token has that
/// token's address (1.2) as its token, and no payer or recipient, since no log names one.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Swap {
    /// Who called the router.
    pub sender: Address,
    /// Whether the swap's token flows are known: when not, neither side is determined.
    pub flows_known: bool,
    /// The token paid in; the native token's address for native ETH.
    pub token_in: Option<Address>,
    /// Its amount, in wei.
    pub amount_in: Option<U256>,
    /// Who paid it; none for native ETH.
    pub payer: Option<Address>,
    /// The token paid out; the native token's address for native ETH.
    pub token_out: Option<Address>,
    /// Its amount, in wei.
    pub amount_out: Option<U256>,
    /// Who received it; none for native ETH.
    pub recipient: Option<Address>,
    /// Its takes, each as `myTrades` writes a take (4.3).
    pub takes: Vec<OwnTake>,
}

impl Swap {
    fn read(v: &Value) -> Result<Self, WireError> {
        Ok(Self {
            sender: wire::address(v, "sender")?,
            flows_known: wire::flag(v, "flowsKnown")?,
            token_in: wire::address_or_null(v, "tokenIn")?,
            amount_in: amount_or_null(v, "amountIn")?,
            payer: wire::address_or_null(v, "payer")?,
            token_out: wire::address_or_null(v, "tokenOut")?,
            amount_out: amount_or_null(v, "amountOut")?,
            recipient: wire::address_or_null(v, "recipient")?,
            takes: wire::list(v, "takes")?
                .iter()
                .map(OwnTake::read)
                .collect::<Result<_, _>>()?,
        })
    }
}

/// A flip that grew a leg of one of the wallet's Flip to Make pairs (BACKEND_API 4.4 `flip`).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Flip {
    /// The leg, its side, tick and price.
    pub leg: HistoryOrder,
    /// Its pair, `"<clone>:<pairId>"` (4.3).
    pub order_list_id: String,
    /// The version the flipped fills were in.
    pub from_version: VersionNo,
    /// What the flip added to the leg, base wei.
    pub quantity: U256,
    /// The leg's stored amount after it, base wei.
    pub leg_qty: U256,
    /// The flip completed a round trip.
    pub round_trip: bool,
}

impl Flip {
    fn read(v: &Value) -> Result<Self, WireError> {
        Ok(Self {
            leg: HistoryOrder::read(v)?,
            order_list_id: owned(v, "orderListId")?,
            from_version: VersionNo(small(v, "fromVersion")?),
            quantity: wire::amount(v, "quantity")?,
            leg_qty: wire::amount(v, "legQty")?,
            round_trip: wire::flag(v, "roundTrip")?,
        })
    }
}

/// A batch call that settled fills of the wallet's sub-orders (BACKEND_API 4.4 `batch_settle`).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct BatchSettle {
    /// The slot, by its name (1.2, `kind` `slot`).
    pub order: OrderName,
    /// Its sub-orders with fills settled.
    pub orders: u32,
    /// The base its bids received.
    pub base: Option<U256>,
    /// The quote its asks received.
    pub quote: Option<U256>,
    /// The call's settled fees, quote wei.
    pub fee: U256,
    /// Their maker part, quote wei.
    pub rebate: U256,
}

impl BatchSettle {
    fn read(v: &Value) -> Result<Self, WireError> {
        Ok(Self {
            order: OrderName::read(wire::field(v, "order")?)?,
            orders: small(v, "orders")?,
            base: amount_or_null(v, "base")?,
            quote: amount_or_null(v, "quote")?,
            fee: wire::amount(v, "fee")?,
            rebate: wire::amount(v, "rebate")?,
        })
    }
}

/// What happened to a Flip to Make pair (BACKEND_API 4.4, IS EVENTS 5.6).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PairChange {
    /// `pair_hosted`: hosted.
    Hosted,
    /// `pair_updated`: amended or relocated in its version.
    Updated,
    /// `pair_moved`: moved to a newer version.
    Moved,
    /// `pair_cancelled`: cancelled.
    Cancelled,
}

/// A Flip to Make pair after a change (BACKEND_API 4.4, the `pair_*` kinds).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct FlipPair {
    /// `"<clone>:<pairId>"` (4.3).
    pub order_list_id: String,
    /// The Broker clone hosting it.
    pub clone: Address,
    /// Its id in the clone's strategy.
    pub pair_id: u32,
    /// Its bid leg's tick.
    pub bid_tick: Tick,
    /// Its price (1.2).
    pub bid_price: Option<String>,
    /// Its ask leg's tick.
    pub ask_tick: Tick,
    /// Its price.
    pub ask_price: Option<String>,
    /// The bid leg's stored amount after the change, base wei; for a cancel, what the leg's cancel returned.
    pub bid_qty: U256,
    /// The ask leg's, likewise.
    pub ask_qty: U256,
}

impl FlipPair {
    fn read(v: &Value) -> Result<Self, WireError> {
        Ok(Self {
            order_list_id: owned(v, "orderListId")?,
            clone: wire::address(v, "clone")?,
            pair_id: small(v, "pairId")?,
            bid_tick: Tick(small(v, "bidTick")?),
            bid_price: wire::text_or_null(v, "bidPrice")?,
            ask_tick: Tick(small(v, "askTick")?),
            ask_price: wire::text_or_null(v, "askPrice")?,
            bid_qty: wire::amount(v, "bidQty")?,
            ask_qty: wire::amount(v, "askQty")?,
        })
    }
}

/// A history row's kind and its kind's fields (BACKEND_API 4.4).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum HistoryEvent {
    /// `fill`: a fill of one of the wallet's orders.
    #[non_exhaustive]
    Fill {
        /// The order.
        order: HistoryOrder,
        /// The base filled.
        base: Option<U256>,
        /// Its quote.
        quote: Option<U256>,
        /// This fill's rebate, quote wei.
        rebate: U256,
        /// The order's Flip to Make pair, as [`Order::order_list_id`](super::Order::order_list_id) names it; none for
        /// any other order, and for every one where the API is from before the field.
        order_list_id: Option<String>,
    },
    /// `claim`: a claim of one of its orders.
    #[non_exhaustive]
    Claim {
        /// The order.
        order: HistoryOrder,
        /// The base it received.
        base: Option<U256>,
        /// The quote it received.
        quote: Option<U256>,
        /// The maker part it was paid, quote wei.
        rebate: U256,
        /// The order's Flip to Make pair, as [`Order::order_list_id`](super::Order::order_list_id) names it; none for
        /// any other order, and for every one where the API is from before the field.
        order_list_id: Option<String>,
    },
    /// `cancel`: a cancel of one of its orders.
    #[non_exhaustive]
    Cancel {
        /// The order.
        order: HistoryOrder,
        /// The base it refunded.
        base: Option<U256>,
        /// The quote it refunded.
        quote: Option<U256>,
        /// The order's Flip to Make pair, as [`Order::order_list_id`](super::Order::order_list_id) names it; none for
        /// any other order, and for every one where the API is from before the field.
        order_list_id: Option<String>,
    },
    /// `market`: a take of its own, not through the router.
    #[non_exhaustive]
    Market {
        /// The take's side.
        side: Side,
        /// The base.
        base: Option<U256>,
        /// The quote.
        quote: Option<U256>,
        /// The taker fee, quote wei.
        fee: U256,
        /// The take as `myTrades` writes one (4.3).
        take: OwnTake,
    },
    /// `swap`: a swap of its own through the router.
    Swap(Swap),
    /// `flip`: a flip that grew a leg of one of its Flip to Make pairs.
    Flip(Flip),
    /// `batch_settle`: a batch call that settled fills of its sub-orders.
    BatchSettle(BatchSettle),
    /// `pair_hosted`, `pair_updated`, `pair_moved`, `pair_cancelled`: a change of one of its Flip to Make pairs.
    #[non_exhaustive]
    Pair {
        /// Which change.
        change: PairChange,
        /// The pair after it.
        pair: FlipPair,
    },
    /// A kind this version does not know, as sent (1.1).
    Other(String),
}

impl HistoryEvent {
    /// A row's `kind` and its kind's fields.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        let pair = |change| {
            Ok(Self::Pair {
                change,
                pair: FlipPair::read(v)?,
            })
        };
        let base = || amount_or_null(v, "base");
        let quote = || amount_or_null(v, "quote");
        match wire::text(v, "kind")? {
            "fill" => Ok(Self::Fill {
                order: HistoryOrder::read(v)?,
                base: base()?,
                quote: quote()?,
                rebate: wire::amount(v, "rebate")?,
                order_list_id: order_list_of(v)?,
            }),
            "claim" => Ok(Self::Claim {
                order: HistoryOrder::read(v)?,
                base: base()?,
                quote: quote()?,
                rebate: wire::amount(v, "rebate")?,
                order_list_id: order_list_of(v)?,
            }),
            "cancel" => Ok(Self::Cancel {
                order: HistoryOrder::read(v)?,
                base: base()?,
                quote: quote()?,
                order_list_id: order_list_of(v)?,
            }),
            "market" => Ok(Self::Market {
                side: side(v, "side")?,
                base: base()?,
                quote: quote()?,
                fee: wire::amount(v, "fee")?,
                take: OwnTake::read(wire::field(v, "take")?)?,
            }),
            "swap" => Ok(Self::Swap(Swap::read(wire::field(v, "swap")?)?)),
            "flip" => Ok(Self::Flip(Flip::read(v)?)),
            "batch_settle" => Ok(Self::BatchSettle(BatchSettle::read(v)?)),
            "pair_hosted" => pair(PairChange::Hosted),
            "pair_updated" => pair(PairChange::Updated),
            "pair_moved" => pair(PairChange::Moved),
            "pair_cancelled" => pair(PairChange::Cancelled),
            other => Ok(Self::Other(other.to_owned())),
        }
    }
}

/// A row of a wallet's history (BACKEND_API 4.4).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct HistoryRow {
    /// `"<block>.<logIndex>.<subIndex>.<seq>"`, its key in the indexing service's list.
    pub id: String,
    /// Its block's time, unix milliseconds.
    pub time: u64,
    /// Its log's transaction.
    pub tx: B256,
    /// Its market; none for a swap.
    pub market_id: Option<MarketId>,
    /// The market's version it is in; none for a swap.
    pub version: Option<VersionNo>,
    /// Its kind and its kind's fields.
    pub event: HistoryEvent,
}

impl HistoryRow {
    /// A row.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        Ok(Self {
            id: owned(v, "id")?,
            time: wire::number(v, "time")?,
            tx: wire::hash(v, "tx")?,
            market_id: small_or_null(v, "marketId")?.map(MarketId),
            version: small_or_null(v, "version")?.map(VersionNo),
            event: HistoryEvent::read(v)?,
        })
    }
}

/// A page of a wallet's history (BACKEND_API 4.4), newest first.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct History {
    /// The block the indexing service was read at.
    pub as_of_block: u64,
    /// The rows.
    pub rows: Vec<HistoryRow>,
    /// The next page's `before`, none on the last page.
    pub next: Option<String>,
}

impl History {
    /// The body of `history`, beside its view.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        Ok(Self {
            as_of_block: wire::number(v, "asOfBlock")?,
            rows: wire::list(v, "rows")?
                .iter()
                .map(HistoryRow::read)
                .collect::<Result<_, _>>()?,
            next: wire::text_or_null(v, "next")?,
        })
    }
}
