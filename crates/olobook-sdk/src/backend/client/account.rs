//! A wallet's account, orders, trades, history, Flip to Make pairs, Broker clones and rebates as typed reads
//! (BACKEND_API 4.3-4.5, 5.1, 5.3, 5.4): `account`, `openOrders`, `allOrders`, `order`, `myTrades`, `history`,
//! `openOrderList`, `brokers` and `rebates`, each of an address, each taking `minBlock` (1.4); the order reads, the
//! history and the rebates page by the indexing service's cursors (1.6), the clones by their addresses (5.3).

use alloy_primitives::Address;
use olobook_core::protocol::ids::MarketId;

use super::BackendSource;
use crate::backend::types::{
    Account, BrokerPage, Brokers, History, HistoryQuery, MarketScope, MyTrades, Order, OrderLists,
    OrderLookup, OrderPage, Orders, Rebates, Viewed,
};
use crate::error::BackendError;
use crate::wire;

/// `address` of a request.
fn address(a: Address) -> (&'static str, String) {
    ("address", wire::write_address(a))
}

/// A page's parameters: the market, `before` and `limit`, each when given.
fn page_query(who: Address, page: OrderPage) -> Vec<(&'static str, String)> {
    let mut q = vec![address(who)];
    q.extend(page.market.map(|m| ("marketId", m.0.to_string())));
    q.extend(page.before.map(|b| ("before", b)));
    q.extend(page.limit.map(|l| ("limit", l.to_string())));
    q
}

/// A history page's parameters: `kinds`, the market or the pair, `before` and `limit`, each when given.
fn history_query(who: Address, query: HistoryQuery) -> Vec<(&'static str, String)> {
    let mut q = vec![address(who)];
    if !query.kinds.is_empty() {
        let kinds: Vec<&str> = query.kinds.iter().map(|k| k.name()).collect();
        q.push(("kinds", kinds.join(",")));
    }
    q.extend(query.scope.map(MarketScope::query).into_iter().flatten());
    q.extend(query.before.map(|b| ("before", b)));
    q.extend(query.limit.map(|l| ("limit", l.to_string())));
    q
}

impl BackendSource {
    /// `GET account` (BACKEND_API 5.1): a row for each of `tokens`, 1 to 100 token addresses, or with none for every
    /// token the indexing service lists for the wallet and the tokens of the markets, the first 1,000 by token id. One
    /// that is neither a market's nor listed for the wallet is refused (`400`, `-1100`, `details.param` `tokens`).
    pub async fn account(
        &self,
        who: Address,
        tokens: &[Address],
        min_block: Option<u64>,
    ) -> Result<Viewed<Account>, BackendError> {
        let mut q = vec![address(who)];
        if !tokens.is_empty() {
            let tokens: Vec<String> = tokens.iter().map(|t| wire::write_address(*t)).collect();
            q.push(("tokens", tokens.join(",")));
        }
        let body = self.get("account", &q, min_block).await?;
        Ok(Viewed::read(&body, Account::read)?)
    }

    /// `GET openOrders` (BACKEND_API 4.3): a page of the wallet's open orders (open, partially filled, and filled but
    /// not claimed), newest first.
    pub async fn open_orders(
        &self,
        who: Address,
        page: OrderPage,
        min_block: Option<u64>,
    ) -> Result<Orders, BackendError> {
        let body = self
            .get("openOrders", &page_query(who, page), min_block)
            .await?;
        Ok(Orders::read(&body)?)
    }

    /// `GET allOrders` (BACKEND_API 4.3): a page of the wallet's closed orders (claimed, settled, cancelled), newest
    /// closed first; unlike Binance's, no open order.
    pub async fn all_orders(
        &self,
        who: Address,
        page: OrderPage,
        min_block: Option<u64>,
    ) -> Result<Orders, BackendError> {
        let body = self
            .get("allOrders", &page_query(who, page), min_block)
            .await?;
        Ok(Orders::read(&body)?)
    }

    /// `GET order` (BACKEND_API 4.3): one of the wallet's orders of `market`, and the block it was read at. One it does
    /// not find is `404 -2013`; a `version` the market does not have, an `orderId` whose tag is none of the market's
    /// versions' and a `maker` that is another account are `400 -1100`.
    pub async fn order(
        &self,
        who: Address,
        market: MarketId,
        at: OrderLookup,
        min_block: Option<u64>,
    ) -> Result<(u64, Order), BackendError> {
        let mut q = vec![address(who), ("marketId", market.0.to_string())];
        match at {
            OrderLookup::Id { order_id } => q.push(("orderId", wire::write_word(order_id))),
            OrderLookup::Pool { version, pos } => {
                q.push(("version", version.0.to_string()));
                q.push(("pos", pos.0.to_string()));
            }
            OrderLookup::Batch {
                version,
                maker,
                slot,
                index,
            } => {
                q.push(("slot", slot.0.to_string()));
                q.push(("index", index.to_string()));
                q.push(("version", version.0.to_string()));
                q.push(("maker", wire::write_address(maker)));
            }
        }
        let body = self.get("order", &q, min_block).await?;
        let order = Order::read(wire::field(&body, "order")?)?;
        Ok((wire::number(&body, "asOfBlock")?, order))
    }

    /// `GET myTrades` (BACKEND_API 4.3): a page of the wallet's trades, newest first: the fills of its orders and its
    /// own takes, a swap's each apart, so a page may hold more than `limit` trades.
    pub async fn my_trades(
        &self,
        who: Address,
        page: OrderPage,
        min_block: Option<u64>,
    ) -> Result<MyTrades, BackendError> {
        let body = self
            .get("myTrades", &page_query(who, page), min_block)
            .await?;
        Ok(MyTrades::read(&body)?)
    }

    /// `GET brokers` (BACKEND_API 5.3): a page of the wallet's Broker clones by address, its one-click accounts and
    /// hostings, with their strategies and their delegates' seats, as the indexing service holds them.
    pub async fn brokers(
        &self,
        who: Address,
        page: BrokerPage,
        min_block: Option<u64>,
    ) -> Result<Viewed<Brokers>, BackendError> {
        let mut q = vec![address(who)];
        q.extend(page.parameters());
        let body = self.get("brokers", &q, min_block).await?;
        Ok(Viewed::read(&body, Brokers::read)?)
    }

    /// `GET history` (BACKEND_API 4.4): a page of the wallet's history, newest first: the fills, claims and cancels of
    /// its orders, its market orders and swaps, its flips, batch settles and Flip to Make pairs' changes, of the kinds
    /// and the market or pair `query` names.
    pub async fn history(
        &self,
        who: Address,
        query: HistoryQuery,
        min_block: Option<u64>,
    ) -> Result<Viewed<History>, BackendError> {
        let body = self
            .get("history", &history_query(who, query), min_block)
            .await?;
        Ok(Viewed::read(&body, History::read)?)
    }

    /// `GET openOrderList` (BACKEND_API 4.5): the wallet's live Flip to Make pairs, its Broker clones' strategies', of
    /// `market` or of every market, each an order list of its two legs, with the JIT orders a flip of it would add now.
    pub async fn open_order_list(
        &self,
        who: Address,
        market: Option<MarketId>,
        min_block: Option<u64>,
    ) -> Result<Viewed<OrderLists>, BackendError> {
        let mut q = vec![address(who)];
        q.extend(market.map(|m| ("marketId", m.0.to_string())));
        let body = self.get("openOrderList", &q, min_block).await?;
        Ok(Viewed::read(&body, OrderLists::read)?)
    }

    /// `GET rebates` (BACKEND_API 5.4): the maker rebates of the wallet and its Broker clones in `scope`: the last 24
    /// hours, its open orders, its rebates ever paid and owed now, its unclaimed rows on the first page, and a page of
    /// its settled rows after `before` (a page's `next`), at most `limit` (1 to 1,000; the backend's 100 when none).
    pub async fn rebates(
        &self,
        who: Address,
        scope: MarketScope,
        before: Option<&str>,
        limit: Option<u32>,
        min_block: Option<u64>,
    ) -> Result<Rebates, BackendError> {
        let mut q = vec![address(who)];
        q.extend(scope.query());
        q.extend(before.map(|b| ("before", b.to_owned())));
        q.extend(limit.map(|l| ("limit", l.to_string())));
        let body = self.get("rebates", &q, min_block).await?;
        Ok(Rebates::read(&body)?)
    }
}
