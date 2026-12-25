//! The backend's market data as typed reads (BACKEND_API 1.3, 2): `exchangeInfo`, `depth`, `trades`, `klines` and the
//! tickers. A market is named by its id alone, never beside a symbol (1.3); every read takes `minBlock` (1.4); a list
//! of every market holds a proprietary one only when the caller asks, and is read a page at a time (1.3).

use olobook_core::protocol::ids::MarketId;
use serde_json::Value;

use super::BackendSource;
use crate::backend::types::{
    Depth, DepthQuery, ExchangeInfo, Interval, KlineRange, Klines, MarketPage, Ticker24h,
    TickerPrice, Tickers, Trades, TradesQuery, Viewed,
};
use crate::error::BackendError;
use crate::wire::WireError;

/// `marketId` of a request.
fn market_id(market: MarketId) -> (&'static str, String) {
    ("marketId", market.0.to_string())
}

/// `includeProprietary` of a request, always named (1.3: the backend reads its absence as false).
fn proprietary(include: bool) -> (&'static str, String) {
    ("includeProprietary", include.to_string())
}

/// The parameters of a read that lists the markets (1.3): `includeProprietary`, and the page's.
fn listed(include_proprietary: bool, page: MarketPage) -> Vec<(&'static str, String)> {
    let mut q = vec![proprietary(include_proprietary)];
    q.extend(page.parameters());
    q
}

impl BackendSource {
    /// A read of `rest` whose body `read` reads.
    async fn typed<T>(
        &self,
        rest: &str,
        query: &[(&str, String)],
        min_block: Option<u64>,
        read: impl FnOnce(&Value) -> Result<T, WireError>,
    ) -> Result<T, BackendError> {
        Ok(read(&self.get(rest, query, min_block).await?)?)
    }

    /// `GET exchangeInfo` (BACKEND_API 1.3): the book's listing settings and a page of the markets the backend serves,
    /// in market id order, proprietary ones only with `include_proprietary`.
    pub async fn exchange_info(
        &self,
        include_proprietary: bool,
        page: MarketPage,
        min_block: Option<u64>,
    ) -> Result<Viewed<ExchangeInfo>, BackendError> {
        let q = listed(include_proprietary, page);
        self.typed("exchangeInfo", &q, min_block, |v| {
            Viewed::read(v, ExchangeInfo::read)
        })
        .await
    }

    /// `GET depth` of a market (BACKEND_API 2): the levels `query` names, and the JIT levels beside them, each level with
    /// its orders when `query` asks.
    pub async fn depth(
        &self,
        market: MarketId,
        query: DepthQuery,
        min_block: Option<u64>,
    ) -> Result<Viewed<Depth>, BackendError> {
        let mut q = vec![market_id(market)];
        q.extend(query.limit.map(|l| ("limit", l.to_string())));
        q.extend(query.merged.then(|| ("merged", "true".to_owned())));
        q.push(("crossing", query.crossing.to_string()));
        q.extend(query.version.map(|v| ("version", v.0.to_string())));
        q.push(("orders", query.orders.to_string()));
        self.typed("depth", &q, min_block, |v| Viewed::read(v, Depth::read))
            .await
    }

    /// `GET trades` (BACKEND_API 2, "Trades"): a page of the fills of `query`'s market or, with none, of every market,
    /// a proprietary one's only with `include_proprietary`; the newest, below a `before`, or the oldest from a block or
    /// above an `after`, as its page says. `includeProprietary` is always sent, the market, the page's cursor or block
    /// and `limit` when given.
    pub async fn trades(
        &self,
        query: TradesQuery,
        min_block: Option<u64>,
    ) -> Result<Trades, BackendError> {
        let mut q: Vec<_> = query.market.map(market_id).into_iter().collect();
        q.push(proprietary(query.include_proprietary));
        q.extend(query.page.parameter());
        q.extend(query.limit.map(|l| ("limit", l.to_string())));
        self.typed("trades", &q, min_block, Trades::read).await
    }

    /// `GET klines` of a market (BACKEND_API 2): its candles of `interval` within `range`.
    pub async fn klines(
        &self,
        market: MarketId,
        interval: Interval,
        range: KlineRange,
        min_block: Option<u64>,
    ) -> Result<Klines, BackendError> {
        let mut q = vec![
            market_id(market),
            ("interval", interval.as_str().to_owned()),
        ];
        q.extend(range.start.map(|t| ("startTime", t.to_string())));
        q.extend(range.end.map(|t| ("endTime", t.to_string())));
        q.extend(range.limit.map(|l| ("limit", l.to_string())));
        self.typed("klines", &q, min_block, Klines::read).await
    }

    /// `GET ticker/24hr` of a market (BACKEND_API 2).
    pub async fn ticker_24hr(
        &self,
        market: MarketId,
        min_block: Option<u64>,
    ) -> Result<Viewed<Ticker24h>, BackendError> {
        self.typed("ticker/24hr", &[market_id(market)], min_block, |v| {
            Viewed::read(v, Ticker24h::read)
        })
        .await
    }

    /// `GET ticker/24hr` of every market (BACKEND_API 2), a page at a time as [`Self::exchange_info`]'s markets,
    /// proprietary ones only with `include_proprietary`.
    pub async fn tickers_24hr(
        &self,
        include_proprietary: bool,
        page: MarketPage,
        min_block: Option<u64>,
    ) -> Result<Viewed<Tickers<Ticker24h>>, BackendError> {
        let q = listed(include_proprietary, page);
        self.typed("ticker/24hr", &q, min_block, |v| {
            Viewed::read(v, Ticker24h::read_all)
        })
        .await
    }

    /// `GET ticker/price` of a market (BACKEND_API 2): its last price.
    pub async fn ticker_price(
        &self,
        market: MarketId,
        min_block: Option<u64>,
    ) -> Result<Viewed<TickerPrice>, BackendError> {
        self.typed("ticker/price", &[market_id(market)], min_block, |v| {
            Viewed::read(v, TickerPrice::read)
        })
        .await
    }

    /// `GET ticker/price` of every market (BACKEND_API 2), a page at a time as [`Self::exchange_info`]'s markets,
    /// proprietary ones only with `include_proprietary`.
    pub async fn ticker_prices(
        &self,
        include_proprietary: bool,
        page: MarketPage,
        min_block: Option<u64>,
    ) -> Result<Viewed<Tickers<TickerPrice>>, BackendError> {
        let q = listed(include_proprietary, page);
        self.typed("ticker/price", &q, min_block, |v| {
            Viewed::read(v, TickerPrice::read_all)
        })
        .await
    }
}
