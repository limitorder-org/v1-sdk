//! Market data as the backend writes it (BACKEND_API 1.2, 2): `depth`'s levels, with their orders when asked, `trades`,
//! `klines` and the tickers.

use alloy_primitives::{Address, B256, U256};
use olobook_core::protocol::ids::{MarketId, Tick, VersionNo};
use serde_json::Value;

use super::{BookOrder, JitOrder, named, next_market, rows, small, small_or_null};
use crate::wire::{self, WireError};

/// A level of the book (BACKEND_API 2, `[price, tick, baseAmount]`, and `[price, tick, baseAmount, orders]` with
/// `orders=true`): resting orders at a tick, before fees, of `O`, a [`BookOrder`] for a level of `bids` or `asks` and a
/// [`JitOrder`] for a JIT level.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Level<O = BookOrder> {
    /// The tick's price (1.2), null when a token's decimals are unknown.
    pub price: Option<String>,
    /// The tick.
    pub tick: Tick,
    /// The base resting there, in wei.
    pub base: U256,
    /// The orders that make it up, their quantities summing to `base` ("A level's orders"): none unless the request
    /// asked for them, and in `@depth`'s levels, which carry levels alone (6).
    pub orders: Option<Vec<O>>,
}

impl<O> Level<O> {
    /// A level, its fourth place, the orders, read by `order` when it has one.
    fn read_with(v: &Value, order: fn(&Value) -> Result<O, WireError>) -> Result<Self, WireError> {
        let with_orders = v.as_array().is_some_and(|p| p.len() > 3);
        let names: &[&str] = if with_orders {
            &["price", "tick", "baseAmount", "orders"]
        } else {
            &["price", "tick", "baseAmount"]
        };
        let level = named(v, "level", names)?;
        Ok(Self {
            price: wire::text_or_null(&level, "price")?,
            tick: Tick(small(&level, "tick")?),
            base: wire::amount(&level, "baseAmount")?,
            orders: with_orders
                .then(|| rows(&level, "orders", order))
                .transpose()?,
        })
    }
}

impl Level {
    /// A level of `bids` or `asks`.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        Self::read_with(v, BookOrder::read)
    }
}

impl Level<JitOrder> {
    /// A level of `jitBids` or `jitAsks`.
    pub fn read_jit(v: &Value) -> Result<Self, WireError> {
        Self::read_with(v, JitOrder::read)
    }
}

/// A market's book (BACKEND_API 2, `GET depth`): levels best first.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Depth {
    /// The bids, the highest first.
    pub bids: Vec<Level>,
    /// The asks, the lowest first.
    pub asks: Vec<Level>,
    /// The JIT bids of the market's (or the pair's) Flip to Make pairs: each flip-pending leg's fill shown on its
    /// pair's other side at that leg's tick (IS ALGORITHMS 7.3), best first. In no book: a take on the book cannot fill
    /// them, only a route's hop that carries the flip.
    pub jit_bids: Vec<Level<JitOrder>>,
    /// The JIT asks, likewise.
    pub jit_asks: Vec<Level<JitOrder>>,
}

impl Depth {
    /// `bids`, `asks`, `jitBids` and `jitAsks`.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        Ok(Self {
            bids: rows(v, "bids", Level::read)?,
            asks: rows(v, "asks", Level::read)?,
            jit_bids: rows(v, "jitBids", Level::read_jit)?,
            jit_asks: rows(v, "jitAsks", Level::read_jit)?,
        })
    }
}

/// Which levels `GET depth` answers (BACKEND_API 2); the default is the backend's: 100 levels a side of the market's
/// resting orders of every version, crossing ones left out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DepthQuery {
    /// `limit`, levels a side: 5 to 1,000; none is the backend's 100.
    pub limit: Option<u32>,
    /// `merged`: the pair's markets merged into one book. The hosted API no longer joins markets and refuses the
    /// parameter, so `true` gets that refusal (`-1100`); leave it `false`, which is not sent. For a pair's book, read
    /// each of its markets and join them by the price after each one's fee.
    pub merged: bool,
    /// `crossing`: crossing orders included (IS STATE 5).
    pub crossing: bool,
    /// `version`: the levels a take of that version of the market can reach (3.4), its JIT levels empty when it is not
    /// the current one. A version the market does not have is refused (`-1100`).
    pub version: Option<VersionNo>,
    /// `orders`: each level with its orders ("A level's orders"), a side's levels ending before the first whose orders
    /// would pass 5,000.
    pub orders: bool,
}

/// A fill (BACKEND_API 2, `GET trades`; 6, `@trade`).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Trade {
    /// `<block>.<logIndex>.<subIndex>`.
    pub id: String,
    /// Its market.
    pub market_id: MarketId,
    /// The tick's price (1.2).
    pub price: Option<String>,
    /// The order's tick.
    pub tick: Tick,
    /// The base filled, in wei.
    pub base: U256,
    /// Its quote, `quoteDown(base, tick)`, in wei.
    pub quote: U256,
    /// Its block's time, unix milliseconds.
    pub time: u64,
    /// The order filled is a bid.
    pub is_buyer_maker: bool,
    /// Its transaction.
    pub tx: B256,
    /// The wallet behind the take, the take's owner (IS API 3.3 `takerOwner`; IS EVENTS 7.2).
    pub taker_owner: Address,
    /// The account whose order filled, the wallet or one of its Broker clones (4.3; IS API 3.3 `maker`).
    pub maker: Address,
    /// The wallet behind it, a Broker clone's owner, else the account itself (IS API 3.3 `owner`; IS EVENTS 1.4).
    pub maker_owner: Address,
    /// The fill's maker rebate, quote wei (IS ALGORITHMS 6, per fill).
    pub rebate: U256,
    /// The market's version the fill took.
    pub version: VersionNo,
}

impl Trade {
    /// A row of `trades`.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        Ok(Self {
            id: wire::text(v, "id")?.to_owned(),
            market_id: MarketId(small(v, "marketId")?),
            price: wire::text_or_null(v, "price")?,
            tick: Tick(small(v, "tick")?),
            base: wire::amount(v, "base")?,
            quote: wire::amount(v, "quote")?,
            time: wire::number(v, "time")?,
            is_buyer_maker: wire::flag(v, "isBuyerMaker")?,
            tx: wire::hash(v, "tx")?,
            taker_owner: wire::address(v, "takerOwner")?,
            maker: wire::address(v, "maker")?,
            maker_owner: wire::address(v, "makerOwner")?,
            rebate: wire::amount(v, "rebate")?,
            version: VersionNo(small(v, "version")?),
        })
    }
}

/// Which fills `GET trades` answers (BACKEND_API 2, "Trades"); the default is the backend's: the newest 500 fills of
/// every market but a proprietary one's.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TradesQuery {
    /// The market; none for every market's fills, the indexing service's fill feed.
    pub market: Option<MarketId>,
    /// `includeProprietary`: a proprietary market's fills too (1.3).
    pub include_proprietary: bool,
    /// The page.
    pub page: TradePage,
    /// `limit`, fills: 1 to 1,000; none is the backend's 500. A page without a market holds fewer when it leaves a
    /// proprietary market's out.
    pub limit: Option<u32>,
}

/// A page of `GET trades` (BACKEND_API 2, "Trades"): the newest fills, or the oldest from a block or a cursor on, so
/// that asking again with each page's `next` follows the fills as they come.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum TradePage {
    /// The newest fills.
    #[default]
    Newest,
    /// `before`, a newest-first page's `next`: the fills below it, newest first.
    Before(String),
    /// `after`, an oldest-first page's `next`: the fills above it, oldest first, up to `asOfBlock`.
    After(String),
    /// `fromBlock`: the fills from that block on, oldest first, up to `asOfBlock`.
    FromBlock(u64),
}

impl TradePage {
    /// Its parameter, none for the newest.
    pub(crate) fn parameter(&self) -> Option<(&'static str, String)> {
        match self {
            Self::Newest => None,
            Self::Before(cursor) => Some(("before", cursor.clone())),
            Self::After(cursor) => Some(("after", cursor.clone())),
            Self::FromBlock(block) => Some(("fromBlock", block.to_string())),
        }
    }
}

/// A page of fills (BACKEND_API 2, `GET trades`): newest first, or oldest first after a cursor or from a block.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Trades {
    /// The block the fills were read at.
    pub as_of_block: u64,
    /// The fills.
    pub trades: Vec<Trade>,
    /// The next page's cursor, the indexing service's (1.6). After a newest-first page, the next one's `before`, none at
    /// the oldest fill. After an oldest-first page, the next one's `after`: its last fill's cursor, or on an empty page
    /// the request's own `after`, and none for a `fromBlock` request, which a client asks again.
    pub next: Option<String>,
}

impl Trades {
    /// The body of `trades`.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        Ok(Self {
            as_of_block: wire::number(v, "asOfBlock")?,
            trades: wire::list(v, "trades")?
                .iter()
                .map(Trade::read)
                .collect::<Result<_, _>>()?,
            next: wire::text_or_null(v, "next")?,
        })
    }
}

/// A candle's interval (BACKEND_API 2, `GET klines`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Interval {
    /// `1m`.
    M1,
    /// `5m`.
    M5,
    /// `15m`.
    M15,
    /// `1h`.
    H1,
    /// `4h`.
    H4,
    /// `1d`.
    D1,
}

impl Interval {
    /// Its name in a request and a stream's name (6, `@kline_<interval>`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::M1 => "1m",
            Self::M5 => "5m",
            Self::M15 => "15m",
            Self::H1 => "1h",
            Self::H4 => "4h",
            Self::D1 => "1d",
        }
    }
}

impl std::str::FromStr for Interval {
    type Err = WireError;

    /// The interval a name names: `1m`, `5m`, `15m`, `1h`, `4h` or `1d`.
    fn from_str(name: &str) -> Result<Self, WireError> {
        match name {
            "1m" => Ok(Self::M1),
            "5m" => Ok(Self::M5),
            "15m" => Ok(Self::M15),
            "1h" => Ok(Self::H1),
            "4h" => Ok(Self::H4),
            "1d" => Ok(Self::D1),
            _ => Err(WireError {
                field: "interval".to_owned(),
                problem: "not 1m, 5m, 15m, 1h, 4h or 1d",
            }),
        }
    }
}

/// A candle (BACKEND_API 2, Binance's array form `[openTime, open, high, low, close, baseVolume, closeTime,
/// quoteVolume, trades]`): prices as 1.2's, volumes in wei, times in unix milliseconds.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Kline {
    /// The span's start.
    pub open_time: u64,
    /// The first fill's price.
    pub open: Option<String>,
    /// The highest.
    pub high: Option<String>,
    /// The lowest.
    pub low: Option<String>,
    /// The last fill's price.
    pub close: Option<String>,
    /// The base filled.
    pub base_volume: U256,
    /// The span's end, `openTime + interval − 1` ms.
    pub close_time: u64,
    /// The quote filled.
    pub quote_volume: U256,
    /// The fills.
    pub trades: u64,
}

impl Kline {
    /// A candle.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        let k = named(
            v,
            "kline",
            &[
                "openTime",
                "open",
                "high",
                "low",
                "close",
                "baseVolume",
                "closeTime",
                "quoteVolume",
                "trades",
            ],
        )?;
        Ok(Self {
            open_time: wire::number(&k, "openTime")?,
            open: wire::text_or_null(&k, "open")?,
            high: wire::text_or_null(&k, "high")?,
            low: wire::text_or_null(&k, "low")?,
            close: wire::text_or_null(&k, "close")?,
            base_volume: wire::amount(&k, "baseVolume")?,
            close_time: wire::number(&k, "closeTime")?,
            quote_volume: wire::amount(&k, "quoteVolume")?,
            trades: wire::number(&k, "trades")?,
        })
    }
}

/// A market's candles (BACKEND_API 2, `GET klines`), oldest first.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Klines {
    /// The block the candles are complete up to, which can stay below the newest that the backend's fills job read
    /// (BACKEND_API 1.4, 2); none before it started.
    pub as_of_block: Option<u64>,
    /// The candles.
    pub klines: Vec<Kline>,
}

impl Klines {
    /// The body of `klines`.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        Ok(Self {
            as_of_block: wire::number_or_null(v, "asOfBlock")?,
            klines: wire::list(v, "klines")?
                .iter()
                .map(Kline::read)
                .collect::<Result<_, _>>()?,
        })
    }
}

/// Which candles `GET klines` answers (BACKEND_API 2): from the span holding `start`, else the latest; up to the span
/// holding `end`; at most `limit` (1 to 1,000, 500 by default). Times in unix milliseconds; none is the backend's
/// default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KlineRange {
    /// `startTime`.
    pub start: Option<u64>,
    /// `endTime`.
    pub end: Option<u64>,
    /// `limit`.
    pub limit: Option<u32>,
}

/// A page of every market's tickers (BACKEND_API 2): `GET ticker/24hr`'s, of [`Ticker24h`], or `GET ticker/price`'s, of
/// [`TickerPrice`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Tickers<T> {
    /// The page's tickers, one a market, in market id order.
    pub tickers: Vec<T>,
    /// The next page's [`MarketPage::after`](super::MarketPage::after); none when no market follows.
    pub next: Option<MarketId>,
}

impl<T> Tickers<T> {
    /// `{ tickers, next }`, each ticker read by `ticker`.
    fn read(
        v: &Value,
        ticker: impl FnMut(&Value) -> Result<T, WireError>,
    ) -> Result<Self, WireError> {
        Ok(Self {
            tickers: rows(v, "tickers", ticker)?,
            next: next_market(v)?,
        })
    }
}

/// A market's 24-hour ticker (BACKEND_API 2, `GET ticker/24hr`): prices as 1.2's, null when unknown.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Ticker24h {
    /// `BASE-QUOTE` (1.3).
    pub symbol: String,
    /// The market.
    pub market_id: MarketId,
    /// The last fill's price.
    pub last_price: Option<String>,
    /// The best bid's price, crossing orders included.
    pub best_bid: Option<String>,
    /// Its tick.
    pub best_bid_tick: Option<Tick>,
    /// The best ask's price.
    pub best_ask: Option<String>,
    /// Its tick.
    pub best_ask_tick: Option<Tick>,
    /// The mid price.
    pub mid: Option<String>,
    /// The day's change × 100, floored to 8 places.
    pub price_change_percent: Option<String>,
    /// The day's takes.
    pub count: u64,
    /// Their quote before fees, in wei.
    pub quote_volume: U256,
    /// That volume in USD, floored to 2 places; null without a USD price.
    pub quote_volume_usd: Option<String>,
    /// Their fees, the maker's and the protocol's parts together, in quote wei.
    pub quote_fee: U256,
    /// The base token's USD price per whole token, floored to 18 places (IS ALGORITHMS 4); none without one.
    pub base_usd_price: Option<String>,
    /// The quote token's, likewise.
    pub quote_usd_price: Option<String>,
}

impl Ticker24h {
    /// A market's ticker.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        Ok(Self {
            symbol: wire::text(v, "symbol")?.to_owned(),
            market_id: MarketId(small(v, "marketId")?),
            last_price: wire::text_or_null(v, "lastPrice")?,
            best_bid: wire::text_or_null(v, "bestBid")?,
            best_bid_tick: small_or_null(v, "bestBidTick")?.map(Tick),
            best_ask: wire::text_or_null(v, "bestAsk")?,
            best_ask_tick: small_or_null(v, "bestAskTick")?.map(Tick),
            mid: wire::text_or_null(v, "mid")?,
            price_change_percent: wire::text_or_null(v, "priceChangePercent")?,
            count: wire::number(v, "count")?,
            quote_volume: wire::amount(v, "quoteVolume")?,
            quote_volume_usd: wire::text_or_null(v, "quoteVolumeUsd")?,
            quote_fee: wire::amount(v, "quoteFee")?,
            base_usd_price: wire::text_or_null(v, "baseUsdPrice")?,
            quote_usd_price: wire::text_or_null(v, "quoteUsdPrice")?,
        })
    }

    /// A page of every market's.
    pub fn read_all(v: &Value) -> Result<Tickers<Self>, WireError> {
        Tickers::read(v, Self::read)
    }
}

/// A market's last price (BACKEND_API 2, `GET ticker/price`).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct TickerPrice {
    /// `BASE-QUOTE` (1.3).
    pub symbol: String,
    /// The market.
    pub market_id: MarketId,
    /// The last fill's price (1.2).
    pub price: Option<String>,
}

impl TickerPrice {
    /// A market's price.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        Ok(Self {
            symbol: wire::text(v, "symbol")?.to_owned(),
            market_id: MarketId(small(v, "marketId")?),
            price: wire::text_or_null(v, "price")?,
        })
    }

    /// A page of every market's.
    pub fn read_all(v: &Value) -> Result<Tickers<Self>, WireError> {
        Tickers::read(v, Self::read)
    }
}
