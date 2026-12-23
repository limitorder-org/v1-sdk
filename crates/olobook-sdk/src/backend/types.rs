//! The backend's answers as typed values (BACKEND_API 1.1-1.4, 2, 3.4, 3.6, 4.3-4.5, 5.1, 5.3, 5.4): each read through
//! [`crate::wire`] from the JSON its section writes. Amounts are `U256`, ticks and ids the core's types; a price stays
//! the API's decimal string, since the exact price is its tick's (1.2). Every field the API writes is required, one it
//! may write as `null` an `Option`, and a reader names the field it fails on; only the `next` of a page of markets or
//! of Broker clones may be missing ([`MarketPage`], [`BrokerPage`]). A field this version does not know is ignored, and
//! an enumeration's value it does not know reads as `Other` (1.1). The types are `#[non_exhaustive]`, so that a field or
//! a value the API adds breaks no caller.

use alloy_primitives::{Address, B256, U256};
use olobook_core::protocol::ids::{MarketId, TokenId};
use serde_json::Value;

use crate::wire::{self, WireError};

mod account;
mod brokers;
mod build;
mod exchange;
mod history;
mod level_orders;
mod market;
mod order_lists;
mod orders;
mod quote;
mod rebates;
mod take;

pub use account::{Account, AccountPart, Allowances, Anchored, Balance};
pub use brokers::{Broker, BrokerPage, Brokers, Delegate, FlipStrategy};
pub use build::{BuildResponse, Enforced, ExpectedPair, InsufficientBalance, Simulation};
pub use exchange::{ExchangeInfo, Listing, ListingPair, Market, MarketPage, MarketVersion, Token};
pub use history::{
    BatchSettle, Flip, FlipPair, History, HistoryEvent, HistoryKind, HistoryOrder, HistoryQuery,
    HistoryRow, MarketScope, PairChange, Swap,
};
pub use level_orders::{BookOrder, JitOrder};
pub use market::{
    Depth, DepthQuery, Interval, Kline, KlineRange, Klines, Level, Ticker24h, TickerPrice, Tickers,
    Trade, TradePage, Trades, TradesQuery,
};
pub use order_lists::{Legs, OrderList, OrderListLeg, OrderLists, PendingFlip};
pub use orders::{
    MakerFill, MyTrade, MyTrades, Order, OrderKind, OrderLookup, OrderName, OrderPage, OrderStatus,
    Orders, OwnTake,
};
pub use quote::{BackendQuote, QuoteMaker, QuoteQuery, SuggestedBounds};
pub use rebates::{
    BatchCall, MarketRebate, RebateCell, RebateKind, RebateLifetime, RebateRow, RebateSummary,
    Rebates, SavedVsTaking,
};

/// A response's view (BACKEND_API 1.4): the state it was read from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct BackendView {
    /// The indexing service's generation.
    pub generation: u64,
    /// The block.
    pub block: u64,
    /// Its hash.
    pub hash: B256,
    /// Its time, unix milliseconds (1.2).
    pub time: u64,
}

impl BackendView {
    /// A `view`.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        Ok(Self {
            generation: wire::number(v, "generation")?,
            block: wire::number(v, "block")?,
            hash: wire::hash(v, "hash")?,
            time: wire::number(v, "time")?,
        })
    }
}

/// A value and the view it was read at (BACKEND_API 1.4).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Viewed<T> {
    /// The view.
    pub view: BackendView,
    /// The value.
    pub value: T,
}

impl<T> Viewed<T> {
    /// A body's `view`, and its value as `value` reads it from the same body.
    pub fn read(
        v: &Value,
        value: impl FnOnce(&Value) -> Result<T, WireError>,
    ) -> Result<Self, WireError> {
        Ok(Self {
            view: BackendView::read(wire::field(v, "view")?)?,
            value: value(v)?,
        })
    }
}

/// A chain's WETH in `GET /v1/info` (BACKEND_API 1.1): the router's WETH and the book's id of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct BackendWeth {
    /// Its address.
    pub address: Address,
    /// Its registry id in the book (OLO_INDEXING 1.3).
    pub token_id: TokenId,
}

/// A chain of `GET /v1/info` (BACKEND_API 1.1). Its contracts are for discovery: an SDK's caller checks them, writes them
/// into its own configuration once, and the checks before signing read that configuration, never this answer
/// (TRANSACTIONS 5; [`crate::backend::BackendSource::discover_contracts`]).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct BackendChain {
    /// The chain.
    pub chain_id: u64,
    /// Its book.
    pub book: Address,
    /// Its path under `/v1/` (1.1: the chain id, or `{chainId}:{book}`).
    pub path: String,
    /// The indexing service's generation the backend follows; none until the chain's state is loaded.
    pub generation: Option<u64>,
    /// The reducer's version.
    pub reducer_version: u64,
    /// The deployment's router: none until the chain's state is loaded, and where the deployment has none.
    pub router: Option<Address>,
    /// Its Broker factory, likewise.
    pub broker_factory: Option<Address>,
    /// Its FlipStrategyFactory, likewise, and none where the API is from before the field.
    pub flip_factory: Option<Address>,
    /// The router's WETH and the book's id of it, likewise, and none while the book has not registered it.
    pub weth: Option<BackendWeth>,
}

/// `GET /v1/info` (BACKEND_API 1.1): the backend's version and its chains.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct BackendInfo {
    /// The backend's version.
    pub version: String,
    /// The chains it serves.
    pub chains: Vec<BackendChain>,
}

impl BackendInfo {
    /// The body of `/v1/info`.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        let chains = wire::list(v, "chains")?
            .iter()
            .map(|c| {
                Ok(BackendChain {
                    chain_id: wire::number(c, "chainId")?,
                    book: wire::address(c, "book")?,
                    path: wire::text(c, "path")?.to_owned(),
                    generation: wire::number_or_null(c, "generation")?,
                    reducer_version: wire::number(c, "reducerVersion")?,
                    router: wire::address_or_null(c, "router")?,
                    broker_factory: wire::address_or_null(c, "brokerFactory")?,
                    flip_factory: flip_factory_of(c)?,
                    weth: or_null(wire::field(c, "weth")?, |w| {
                        Ok(BackendWeth {
                            address: wire::address(w, "address")?,
                            token_id: TokenId(small(w, "tokenId")?),
                        })
                    })?,
                })
            })
            .collect::<Result<_, WireError>>()?;
        Ok(Self {
            version: wire::text(v, "version")?.to_owned(),
            chains,
        })
    }
}

/// A text field, owned.
fn owned(v: &Value, name: &str) -> Result<String, WireError> {
    Ok(wire::text(v, name)?.to_owned())
}

/// A number field that fits `T`: an id, a tick, a fee.
fn small<T: TryFrom<u64>>(v: &Value, name: &str) -> Result<T, WireError> {
    T::try_from(wire::number(v, name)?).map_err(|_| out_of_range(name))
}

/// A number field that fits `T`, or `null`.
fn small_or_null<T: TryFrom<u64>>(v: &Value, name: &str) -> Result<Option<T>, WireError> {
    wire::number_or_null(v, name)?
        .map(|n| T::try_from(n).map_err(|_| out_of_range(name)))
        .transpose()
}

/// `next` of a page (BACKEND_API 1.3, 5.3), read by `read`: what to ask the next page `after`, or none on the last
/// page. A service from before the pages writes no `next` and every row at once, so a page without one is the last too.
fn next_of<T>(
    v: &Value,
    read: impl FnOnce(&Value, &str) -> Result<Option<T>, WireError>,
) -> Result<Option<T>, WireError> {
    if v.get("next").is_none() {
        return Ok(None);
    }
    read(v, "next")
}

/// `orderListId` of a fill, a claim or a cancel (BACKEND_API 4.3, 4.4): the order's Flip to Make pair, or none. A
/// service from before the field writes none of it, which reads as none.
fn order_list_of(v: &Value) -> Result<Option<String>, WireError> {
    if v.get("orderListId").is_none() {
        return Ok(None);
    }
    wire::text_or_null(v, "orderListId")
}

/// `flipFactory` of a chain (BACKEND_API 1.1). A service from before the field writes none of it, which reads as none.
fn flip_factory_of(v: &Value) -> Result<Option<Address>, WireError> {
    if v.get("flipFactory").is_none() {
        return Ok(None);
    }
    wire::address_or_null(v, "flipFactory")
}

/// `next` of a page of markets (BACKEND_API 1.3), a market id.
fn next_market(v: &Value) -> Result<Option<MarketId>, WireError> {
    Ok(next_of(v, small_or_null)?.map(MarketId))
}

/// `v` read by `read`, or none for `null`.
pub(crate) fn or_null<T>(
    v: &Value,
    read: impl FnOnce(&Value) -> Result<T, WireError>,
) -> Result<Option<T>, WireError> {
    if v.is_null() {
        Ok(None)
    } else {
        read(v).map(Some)
    }
}

/// An amount field, or `null`.
fn amount_or_null(v: &Value, name: &str) -> Result<Option<U256>, WireError> {
    or_null(wire::field(v, name)?, |_| wire::amount(v, name))
}

/// A flag field, or `null`.
fn flag_or_null(v: &Value, name: &str) -> Result<Option<bool>, WireError> {
    or_null(wire::field(v, name)?, |_| wire::flag(v, name))
}

/// A list field, each of its rows read by `read`.
pub(crate) fn rows<T>(
    v: &Value,
    name: &str,
    read: impl FnMut(&Value) -> Result<T, WireError>,
) -> Result<Vec<T>, WireError> {
    wire::list(v, name)?.iter().map(read).collect()
}

fn out_of_range(name: &str) -> WireError {
    WireError {
        field: name.to_owned(),
        problem: "out of range",
    }
}

/// A row in one of Binance's array forms (a depth level, a candle) as the object whose fields `names` names, place by
/// place, so that each place is read, and fails, by its section's name. Places past the names are ignored, as an
/// unknown field is (1.1).
fn named(v: &Value, row: &str, names: &[&str]) -> Result<Value, WireError> {
    let places = v.as_array().ok_or_else(|| WireError {
        field: row.to_owned(),
        problem: "not a list",
    })?;
    if places.len() < names.len() {
        return Err(WireError {
            field: row.to_owned(),
            problem: "too few places",
        });
    }
    Ok(Value::Object(
        names
            .iter()
            .zip(places)
            .map(|(name, place)| ((*name).to_owned(), place.clone()))
            .collect(),
    ))
}

#[cfg(test)]
mod tests;
