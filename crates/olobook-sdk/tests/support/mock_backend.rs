//! A mock backend for the thin examples (tests/examples.rs) and the typed reads (tests/backend.rs), on 127.0.0.1
//! (CONTRIBUTING.md R28): `/v1/info` (BACKEND_API 1.1) and the reads under the chain's path, each answered in its
//! section's shape (1.2-1.4, 2, 3.4, 4.3-4.5, 5.1, 5.3, 5.4) for one market at one block, the builds (3.6: one main
//! transaction, or the transactions a test gives, or `409 not_synced` to a `minBlock` above that block, 1.4, 1.5), and
//! the WebSocket (6): a
//! subscription's reply, one trade and one depth change above that block. The wallet holds a bid of its own and two
//! Broker clones, one of them hosting a Flip to Make pair whose ask leg filled in part; another wallet's orders rest at
//! the best ask. `depth` answers each level's orders when asked, and `trades` its pages, newest first or oldest first.
//! It records the path and query of every request, so a test can tell which reads an example made and what each sent.

use axum::Router;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, State};
use axum::http::{StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

/// The chain path the mock serves.
pub(crate) const CHAIN: u64 = 1;

/// The book `/v1/info` lists.
pub(crate) const BOOK: u64 = 0xbb00;

/// The block every answer is read at.
const BLOCK: u64 = 100;

/// The mock's record of requests.
#[derive(Default)]
pub(crate) struct Backend {
    /// The path of every request, its query after a `?` when it has one, in order.
    pub(crate) requests: Mutex<Vec<String>>,
    /// Fields `/v1/info` adds to the chain, over its own (its contracts, say, or a `generation` of `null`); none by
    /// default, as a backend that lists no contracts.
    pub(crate) chain: Mutex<serde_json::Map<String, Value>>,
    /// The bounds every build lacks, when some: each build is then a preview naming them (BACKEND_API 3.6); none by
    /// default.
    pub(crate) missing: Mutex<Option<Vec<&'static str>>>,
    /// The transactions every build answers, in BACKEND_API 3.6's shape, when a test gives some; one main transaction
    /// to the book by default.
    pub(crate) transactions: Mutex<Option<Value>>,
}

impl Backend {
    fn record(&self, uri: &Uri) {
        let request = uri.path_and_query().map_or(uri.path(), |p| p.as_str());
        self.requests.lock().unwrap().push(request.to_owned());
    }
}

/// The value of the request's parameter `name`, when it has one.
fn parameter(uri: &Uri, name: &str) -> Option<String> {
    uri.query()?
        .split('&')
        .find_map(|p| p.strip_prefix(name)?.strip_prefix('='))
        .map(str::to_owned)
}

fn view() -> Value {
    json!({ "generation": 1, "block": BLOCK, "hash": format!("0x{:064x}", BLOCK), "time": 1_700_000_000_000_u64 })
}

/// Market 1, WETH (18 decimals) for USDC (6): a tick's `price` is `P(tick) × 10^12` (1.2), so tick 26,250,010, whose
/// `P` is `250,010 × 10^(29 − 43)`, is 2500.1.
fn market() -> Value {
    json!({
        "marketId": 1, "version": 1, "symbol": "WETH-USDC", "default": true,
        "base": { "address": format!("0x{:040x}", 0xa), "tokenId": 1, "symbol": "WETH", "name": "Wrapped Ether",
                  "decimals": 18 },
        "quote": { "address": format!("0x{:040x}", 0xb), "tokenId": 2, "symbol": "USDC", "name": "USD Coin",
                   "decimals": 6 },
        "feePpm": 500, "makerBps": 10_000, "sigFigs": 6, "minQuote": "1000000", "tickSpacing": 1, "proprietary": false,
        "versions": [{ "version": 1, "feePpm": 500, "makerBps": 10_000, "time": 1_699_000_000_000_u64 }],
        "listedTime": 1_699_000_000_000_u64,
    })
}

/// Market 1's 24-hour ticker (BACKEND_API 2): one take of the trade below, no USD price.
fn day() -> Value {
    json!({
        "symbol": "WETH-USDC", "marketId": 1, "lastPrice": "2500.100000000000000000",
        "bestBid": "2499.900000000000000000", "bestBidTick": 26_249_990, "bestAsk": "2500.100000000000000000",
        "bestAskTick": 26_250_010, "mid": "2500.000000000000000000", "priceChangePercent": "0.00000000", "count": 1,
        "quoteVolume": "250010000", "quoteVolumeUsd": null, "quoteFee": "125005", "baseUsdPrice": null,
        "quoteUsdPrice": null,
    })
}

/// A ticker of market 1 when the request names it, else of every market (BACKEND_API 2).
fn one_or_all(uri: &Uri, ticker: Value) -> Value {
    let named = uri.query().is_some_and(|q| q.contains("marketId="));
    if named {
        let mut one = ticker;
        one["view"] = view();
        one
    } else {
        json!({ "view": view(), "tickers": [ticker] })
    }
}

/// `GET /v1/info` (BACKEND_API 1.1): this chain, loaded.
async fn info(State(backend): State<Arc<Backend>>, uri: Uri) -> axum::Json<Value> {
    backend.record(&uri);
    let mut chain = json!({
        "chainId": CHAIN, "book": format!("0x{:040x}", BOOK), "path": CHAIN.to_string(), "generation": 1,
        "reducerVersion": 4,
    });
    if let Some(fields) = chain.as_object_mut() {
        fields.extend(backend.chain.lock().unwrap().clone());
    }
    axum::Json(json!({ "version": "0.0.0-dev", "chains": [chain] }))
}

async fn read(
    State(backend): State<Arc<Backend>>,
    uri: Uri,
    Path(rest): Path<String>,
) -> axum::Json<Value> {
    backend.record(&uri);
    let answer = match rest.as_str() {
        "exchangeInfo" => json!({
            "view": view(),
            "listing": { "fee": "0", "feeFloorPpm": 100, "makerBps": 5_000, "pairs": [] },
            "markets": [market()],
        }),
        "ticker/24hr" => one_or_all(&uri, day()),
        "ticker/price" => one_or_all(
            &uri,
            json!({ "symbol": "WETH-USDC", "marketId": 1, "price": "2500.100000000000000000" }),
        ),
        "depth" => depth(&uri),
        "trades" => trades(&uri),
        "klines" => json!({ "asOfBlock": BLOCK, "klines": [[
            1_699_999_200_000_u64, "2500.100000000000000000", "2500.100000000000000000", "2500.100000000000000000",
            "2500.100000000000000000", "100000000000000000", 1_700_002_799_999_u64, "250010000", 1,
        ]] }),
        "quote" => quote(),
        wallet => wallet_read(wallet)
            .unwrap_or_else(|| json!({ "code": -1121, "msg": "unknown path", "details": null })),
    };
    axum::Json(answer)
}

/// An account's address, `0x` and 40 hex digits: the wallet is `0xc`, its Broker clones `0xd` and `0xe`, the latter's
/// FlipStrategy `0xf`; another wallet is `0x1c`, its Broker clone `0x1d`.
fn address(n: u64) -> String {
    format!("0x{n:040x}")
}

/// A transaction's hash.
fn hash(n: u64) -> String {
    format!("0x{n:064x}")
}

/// The wallet's bid on market 1 (BACKEND_API 4.3), open or, once cancelled, closed: nothing filled, so `origQty` is
/// what it holds open, at its close once closed.
fn bid(open: bool) -> Value {
    let (status, closed) = if open {
        ("NEW", 1_699_999_000_000_u64)
    } else {
        ("CANCELED", 1_699_999_600_000_u64)
    };
    json!({
        "orderId": "1", "marketId": 1, "version": 1, "kind": "pool", "pos": 1, "slot": null, "index": null,
        "side": "BUY", "type": "LIMIT", "timeInForce": "GTC", "price": "2499.900000000000000000",
        "tick": 26_249_990, "origQty": "1500000000000000000", "executedQty": "0", "status": status,
        "claimable": "0", "time": 1_699_999_000_000_u64, "updateTime": closed, "tx": format!("0x{:064x}", 8),
        "maker": address(0xc), "flipPending": false, "orderListId": null,
    })
}

/// Market 1's best bid, the wallet's own, at 2499.9 (tick 26,249,990), and its best ask at 2500.1 (tick 26,250,010).
const BEST_BID: (u64, &str) = (26_249_990, "2499.900000000000000000");
const BEST_ASK: (u64, &str) = (26_250_010, "2500.100000000000000000");

/// The Flip to Make pair `0xe:1` (BACKEND_API 4.5), in market 1's version 1: its bid leg at 2498 (tick 26,249,800) and
/// its ask leg at 2502 (tick 26,250,200).
const PAIR_BID: (u64, &str) = (26_249_800, "2498.000000000000000000");
const PAIR_ASK: (u64, &str) = (26_250_200, "2502.000000000000000000");

/// The pair's `orderListId` (BACKEND_API 4.3): `"<clone>:<pairId>"`.
fn order_list_id() -> String {
    format!("{}:1", address(0xe))
}

/// A leg of the pair as an order of BACKEND_API 4.3, both placed by its hosting: the bid's 0.3 WETH unfilled; the
/// ask's 0.5 WETH filled 0.2, so `origQty − executedQty`, 0.3, still rests, and a flip would claim its fill now.
fn leg(bid: bool) -> Value {
    let (pos, side, (tick, price), orig, executed, status) = if bid {
        (2, "BUY", PAIR_BID, "300000000000000000", "0", "NEW")
    } else {
        (
            3,
            "SELL",
            PAIR_ASK,
            "500000000000000000",
            "200000000000000000",
            "PARTIALLY_FILLED",
        )
    };
    json!({
        "orderId": pos.to_string(), "marketId": 1, "version": 1, "kind": "pool", "pos": pos, "slot": null,
        "index": null, "side": side, "type": "LIMIT", "timeInForce": "GTC", "price": price,
        "tick": tick, "origQty": orig, "executedQty": executed, "status": status, "claimable": executed,
        "time": 1_699_600_000_000_u64, "updateTime": 1_699_600_000_000_u64, "tx": hash(0xa),
        "maker": address(0xe), "flipPending": !bid, "orderListId": order_list_id(),
    })
}

/// `openOrderList`'s pair (BACKEND_API 4.5): both legs with what their hosting stored, and the bid a flip of the ask's
/// fill would add, 500.4 USDC at 2498.
fn order_list() -> Value {
    let stored = |mut order: Value, qty: &str| {
        order["storedQty"] = json!(qty);
        order
    };
    json!({
        "orderListId": order_list_id(), "contingencyType": "FTM", "clone": address(0xe), "strategy": address(0xf),
        "pairId": 1, "marketId": 1, "version": 1,
        "bidTick": PAIR_BID.0, "bidPrice": PAIR_BID.1, "askTick": PAIR_ASK.0, "askPrice": PAIR_ASK.1,
        "orders": [stored(leg(true), "300000000000000000"), stored(leg(false), "500000000000000000")],
        "flips": { "bid": 0, "ask": 0 }, "roundTrips": 0, "roundTrips24h": 0,
        "hostedTime": 1_699_600_000_000_u64, "hostedTx": hash(0xa),
        "hostedQty": { "bid": "300000000000000000", "ask": "500000000000000000" }, "updatedTime": null,
        "pending": [{ "side": "BUY", "tick": PAIR_BID.0, "price": PAIR_BID.1, "quantity": PENDING }],
    })
}

/// What a flip of the pair would add to its bid leg, `n − o` (IS ALGORITHMS 7.3): the ask leg's 500.4 USDC at 2498.
const PENDING: &str = "200320256204963971";

/// Market 1's book (BACKEND_API 2, `depth`): at the best ask, 0x1c's clone's pool order and a batch sub-order of 0x1c's
/// own; the wallet's bid at the best bid; the pair's legs, 0.3 WETH each; and the JIT bid a flip of the ask leg would
/// add. With `orders=true`, each level with its orders ("A level's orders"), pool orders first.
fn depth(uri: &Uri) -> Value {
    let with_orders = parameter(uri, "orders").as_deref() == Some("true");
    let level = |(tick, price): (u64, &str), base: &str, orders: Value| {
        if with_orders {
            json!([price, tick, base, orders])
        } else {
            json!([price, tick, base])
        }
    };
    let order = |maker: u64, owner: u64, at: Value, quantity: &str| {
        let mut order = json!({ "marketId": 1, "version": 1, "kind": "pool", "pos": null, "slot": null,
                                "index": null, "maker": address(maker), "owner": address(owner), "quantity": quantity });
        if let (Some(order), Some(at)) = (order.as_object_mut(), at.as_object()) {
            order.extend(at.clone());
        }
        order
    };
    let pool = |pos: u64| json!({ "pos": pos });
    json!({
        "view": view(),
        "asks": [
            level(BEST_ASK, "2000000000000000000", json!([
                order(0x1d, 0x1c, pool(4), "1200000000000000000"),
                order(0x1c, 0x1c, json!({ "kind": "batch", "slot": 9, "index": 0 }), "800000000000000000"),
            ])),
            level(PAIR_ASK, "300000000000000000", json!([order(0xe, 0xc, pool(3), "300000000000000000")])),
        ],
        "bids": [
            level(BEST_BID, "1500000000000000000", json!([order(0xc, 0xc, pool(1), "1500000000000000000")])),
            level(PAIR_BID, "300000000000000000", json!([order(0xe, 0xc, pool(2), "300000000000000000")])),
        ],
        "jitBids": [level(PAIR_BID, PENDING, json!([{ "marketId": 1, "maker": address(0xe), "owner": address(0xc),
                                                       "orderListId": order_list_id(), "quantity": PENDING }]))],
        "jitAsks": [],
    })
}

/// `trades` (BACKEND_API 2, "Trades"): one fill, the wallet's take of 0.1 WETH from 0x1c's clone at the best ask, its
/// whole fee the maker's rebate (`makerBps` 10,000), at the cursor `cursor-3`. Newest first it is the last page, `next`
/// null. Oldest first, from block 99 or after an earlier cursor, the page holds it and `next` is its cursor; after
/// `cursor-3`, or from a later block, the page is empty, `next` the request's own `after`, or null for `fromBlock`.
fn trades(uri: &Uri) -> Value {
    let fill = json!({
        "id": "99.3.0", "marketId": 1, "price": BEST_ASK.1, "tick": BEST_ASK.0, "base": "100000000000000000",
        "quote": "250010000", "time": 1_699_999_990_000_u64, "isBuyerMaker": false, "tx": hash(7),
        "taker": address(0xc), "maker": address(0x1d), "makerOwner": address(0x1c), "rebate": "125005", "version": 1,
    });
    let from = parameter(uri, "fromBlock").map(|b| b.parse::<u64>().unwrap());
    let (trades, next) = match (parameter(uri, "after"), from) {
        (Some(after), _) if after == "cursor-3" => (json!([]), json!(after)),
        (None, Some(block)) if block > 99 => (json!([]), Value::Null),
        (Some(_), _) | (None, Some(_)) => (json!([fill]), json!("cursor-3")),
        (None, None) => (json!([fill]), Value::Null),
    };
    json!({ "asOfBlock": BLOCK, "next": next, "trades": trades })
}

/// `history`'s rows (BACKEND_API 4.4), newest first: the ask leg's fill, a batch call's settle, the pair's hosting.
fn history() -> Value {
    json!({ "view": view(), "asOfBlock": BLOCK, "next": null, "rows": [
        { "kind": "fill", "id": "99.4.0.0", "time": 1_699_999_995_000_u64, "tx": hash(0xb), "marketId": 1,
          "version": 1, "order": { "kind": "pool", "pos": 3, "slot": null, "index": null }, "side": "SELL",
          "tick": PAIR_ASK.0, "price": PAIR_ASK.1, "base": "200000000000000000", "quote": "500400000",
          "rebate": "250200" },
        { "kind": "batch_settle", "id": "95.1.0.0", "time": 1_699_999_500_000_u64, "tx": hash(0x5), "marketId": 1,
          "version": 1, "slot": 7, "orders": 2, "base": "300000000000000000", "quote": "0", "fee": "37500",
          "rebate": "37500" },
        { "kind": "pair_hosted", "id": "90.2.0.0", "time": 1_699_600_000_000_u64, "tx": hash(0xa), "marketId": 1,
          "version": 1, "orderListId": order_list_id(), "clone": address(0xe), "pairId": 1,
          "bidTick": PAIR_BID.0, "bidPrice": PAIR_BID.1, "askTick": PAIR_ASK.0, "askPrice": PAIR_ASK.1,
          "bidQty": "300000000000000000", "askQty": "500000000000000000" },
    ] })
}

/// `rebates` in market 1 (BACKEND_API 5.4): the last 24 hours, whose last 15-minute cell holds the ask leg's fill;
/// that fill unclaimed; one settled row, a batch call's.
fn rebates() -> Value {
    let saved = |spread: &str, fee: &str, total: &str| {
        json!({ "spread": spread, "slippage": "0", "fee": fee, "total": total, "throughBest": false,
                "excluded": false })
    };
    let cells: Vec<Value> = (0..96)
        .map(|i| match i {
            95 => json!({ "rebate": "250200", "fills": 1, "volume": "500400000" }),
            _ => json!({ "rebate": "0", "fills": 0, "volume": "0" }),
        })
        .collect();
    json!({
        "asOfBlock": BLOCK, "apr": "0.07305840", "rebate24h": "250200", "covered24h": true, "uncoveredReason": null,
        "avgLiquidity24h": "1250000000",
        "markets": [{ "marketId": 1, "apr": "0.07305840", "rebate24h": "250200", "avgLiquidity24h": "1250000000" }],
        "cells": cells, "savedVsTaking24h": saved("400000", "250200", "650200"),
        "openOrders": 3, "openValue": "5249850000",
        "summary": { "savedVsTaking": saved("60000", "37500", "97500"), "rebate": "37500", "orders": 2 },
        "lifetime": { "paid": "37500", "unclaimed": "250200" },
        "unclaimed": [{ "kind": "unclaimed", "block": 99, "logIndex": 4, "subIndex": 0,
            "time": 1_699_999_995_000_u64, "tx": hash(0xb), "marketId": 1, "version": 1,
            "order": { "kind": "pool", "pos": 3, "slot": null, "index": null }, "side": "SELL", "tick": PAIR_ASK.0,
            "price": PAIR_ASK.1, "filled": "200000000000000000", "orders": 1, "rebate": "250200", "call": null,
            "savedVsTaking": saved("400000", "250200", "650200") }],
        "unclaimedComplete": true,
        "rows": [{ "kind": "batch_settle", "block": 95, "logIndex": 1, "subIndex": 0,
            "time": 1_699_999_500_000_u64, "tx": hash(0x5), "marketId": 1, "version": 1,
            "order": { "kind": "batch", "pos": null, "slot": 7, "index": null }, "side": null, "tick": null,
            "price": null, "filled": "300000000000000000", "orders": 2, "rebate": "37500",
            "call": { "block": 94, "logIndex": 2 }, "savedVsTaking": saved("60000", "37500", "97500") }],
        "next": null,
    })
}

/// USDC's row of `account` (BACKEND_API 5.1): what the wallet's bid and the pair's bid leg hold, 3,749.85 and 749.4
/// USDC; the book balance unknown, as 0xd's part is not current; and the pair's ask leg flip-pending (IS ALGORITHMS
/// 7.2): its 0.2 WETH filled at 2502, 500.4 USDC, and its maker part, 0.2502 USDC, which a flip would claim.
fn usdc_row() -> Value {
    json!({
        "tokenId": 2, "token": address(0xb), "symbol": "USDC",
        "wallet": { "amount": "10000000000", "block": BLOCK, "hash": hash(BLOCK) },
        "book": null, "claimable": "0", "locked": "4499250000", "internal": null, "flipPending": "500650200",
        "accounts": [
            { "address": address(0xc), "book": "0", "claimable": "0" },
            { "address": address(0xd), "book": null, "claimable": "0" },
            { "address": address(0xe), "book": "0", "claimable": "0" },
        ],
        "allowances": { "book": null, "router": null, "clones": {} },
    })
}

/// A wallet's reads (BACKEND_API 4.3-4.5, 5.1, 5.3, 5.4): its account, its orders, its trades, its history, its Flip
/// to Make pairs, its Broker clones and its rebates.
fn wallet_read(rest: &str) -> Option<Value> {
    Some(match rest {
        // WETH's row: what the pair's ask leg holds, 0.3 WETH; the book balance unknown, as 0xd's part is not current
        // (IS ALGORITHMS 7.2); nothing flip-pending in WETH, as the ask leg's fill pays USDC.
        "account" => {
            json!({ "view": view(), "address": format!("0x{:040x}", 0xc), "asOfBlock": BLOCK, "balances": [{
            "tokenId": 1, "token": format!("0x{:040x}", 0xa), "symbol": "WETH",
            "wallet": { "amount": "5000000000000000000", "block": BLOCK, "hash": format!("0x{:064x}", BLOCK) },
            "native": null, "book": null, "claimable": "0", "locked": "300000000000000000", "internal": null,
            "flipPending": "0",
            "accounts": [
                { "address": address(0xc), "book": "0", "claimable": "0" },
                { "address": address(0xd), "book": null, "claimable": "0" },
                { "address": address(0xe), "book": "0", "claimable": "0" },
            ],
            "allowances": { "book": null, "router": null, "clones": {} },
        }, usdc_row()] })
        }
        "openOrders" => {
            json!({ "asOfBlock": BLOCK, "next": null, "orders": [bid(true), leg(true), leg(false)] })
        }
        "allOrders" => json!({ "asOfBlock": BLOCK, "next": "cursor-2", "orders": [bid(false)] }),
        "order" => json!({ "asOfBlock": BLOCK, "order": bid(true) }),
        "myTrades" => json!({ "asOfBlock": BLOCK, "next": null, "trades": [
            { "id": "99.3.0", "isMaker": true, "isBuyer": true, "marketId": 1, "price": "2499.900000000000000000",
              "tick": 26_249_990, "base": "100000000000000000", "quote": "249990000", "rebate": "12499",
              "time": 1_699_999_990_000_u64, "tx": format!("0x{:064x}", 7),
              "order": { "kind": "pool", "pos": 1, "slot": null, "index": null }, "version": 1 },
            { "id": "98.1", "isMaker": false, "isBuyer": false, "marketId": 1,
              "averagePrice": "2500.100000000000000000", "firstPrice": "2500.100000000000000000",
              "firstTick": 26_250_010, "lastPrice": "2500.100000000000000000", "lastTick": 26_250_010,
              "base": "100000000000000000", "quote": "250010000", "fee": "125005", "time": 1_699_999_980_000_u64,
              "tx": format!("0x{:064x}", 6), "version": 1 },
        ] }),
        "brokers" => json!({ "view": view(), "asOfBlock": BLOCK, "brokers": [{
            "clone": format!("0x{:040x}", 0xd), "paused": false, "createdTime": 1_699_000_000_000_u64,
            "homeMarketId": 1, "strategy": null, "delegates": [],
        }, {
            "clone": address(0xe), "paused": false, "createdTime": 1_699_500_000_000_u64, "homeMarketId": 1,
            "strategy": { "address": address(0xf), "enabled": true, "minEligibleFilled": "10000000000000000" },
            "delegates": [],
        }] }),
        "history" => history(),
        "openOrderList" => {
            json!({ "view": view(), "asOfBlock": BLOCK, "orderLists": [order_list()] })
        }
        "rebates" => rebates(),
        _ => return None,
    })
}

/// A buy of 0.1 WETH at the ask (BACKEND_API 3.4): one fill, a 0.05% fee, the bounds of a wallet's take.
fn quote() -> Value {
    json!({
        "view": view(), "marketId": 1, "version": 1,
        "fills": [{ "tick": 26_250_010, "base": "100000000000000000", "quote": "250010000" }],
        "amountIn": "250135005", "amountOut": "100000000000000000", "averagePrice": "2500.100000000000000000",
        "fee": "125005",
        "suggestedBounds": { "limitTick": 26_250_030, "maxIn": "250155005", "minOut": "100000000000000000",
                             "maxExtraOut": "0" },
    })
}

async fn ws(State(backend): State<Arc<Backend>>, uri: Uri, upgrade: WebSocketUpgrade) -> Response {
    backend.record(&uri);
    upgrade.on_upgrade(stream)
}

/// Waits for a SUBSCRIBE, replies, sends one trade and one depth change, and stays open until the client goes.
async fn stream(mut socket: WebSocket) {
    let Some(Ok(Message::Text(request))) = socket.recv().await else {
        return;
    };
    let request: Value = serde_json::from_str(request.as_str()).unwrap();
    let next = json!({ "generation": 1, "block": BLOCK + 1, "hash": format!("0x{:064x}", BLOCK + 1), "time": 0 });
    let messages = [
        json!({ "result": null, "id": request["id"] }),
        json!({ "stream": "1@trade", "view": next, "data": {
            "id": "101.0.0", "marketId": 1, "price": BEST_BID.1, "tick": BEST_BID.0, "base": "100000000000000000",
            "quote": "249990000", "time": 0, "isBuyerMaker": true, "tx": hash(9), "taker": address(0x1c),
            "maker": address(0xc), "makerOwner": address(0xc), "rebate": "124995", "version": 1,
        } }),
        json!({ "stream": "1@depth", "view": next, "data": {
            "bids": [["2499.900000000000000000", 26_249_990, "1400000000000000000"]], "asks": [],
            "jitBids": [], "jitAsks": [],
        } }),
    ];
    for message in messages {
        if socket
            .send(Message::Text(message.to_string().into()))
            .await
            .is_err()
        {
            return;
        }
    }
    while let Some(Ok(_)) = socket.recv().await {}
}

/// A build (BACKEND_API 3.6) at the mock's block: `409 not_synced` (1.4, 1.5: `-1007`, `details.syncedBlock`) when its
/// `minBlock` is above it, else a preview naming the mock's missing bounds when it has some, else the transactions the
/// test gave, or one main transaction to the book, whatever the body asked.
async fn build(State(backend): State<Arc<Backend>>, uri: Uri) -> Response {
    backend.record(&uri);
    let min_block = uri.query().and_then(|q| {
        q.split('&')
            .find_map(|p| p.strip_prefix("minBlock="))
            .and_then(|b| b.parse::<u64>().ok())
    });
    if min_block.is_some_and(|b| b > BLOCK) {
        let body =
            json!({ "code": -1007, "msg": "not_synced", "details": { "syncedBlock": BLOCK } });
        return (StatusCode::CONFLICT, axum::Json(body)).into_response();
    }
    if let Some(missing) = backend.missing.lock().unwrap().clone() {
        return axum::Json(json!({
            "view": view(), "transactions": null, "enforced": null, "estimated": null, "simulation": null,
            "simulationSkipped": null, "intent": {}, "missing": missing,
        }))
        .into_response();
    }
    let transactions = backend.transactions.lock().unwrap().clone().unwrap_or_else(|| {
        json!([{
            "kind": "main", "chainId": CHAIN, "from": format!("0x{:040x}", 0xc), "to": format!("0x{:040x}", BOOK),
            "value": "0", "data": "0x00",
        }])
    });
    axum::Json(json!({
        "view": view(),
        "transactions": transactions,
        "enforced": null, "estimated": null, "simulation": null, "simulationSkipped": null, "intent": {},
        "missing": [],
    }))
    .into_response()
}

/// Serves the mock; its address.
pub(crate) async fn serve(backend: Arc<Backend>) -> url::Url {
    let app = Router::new()
        .route("/v1/info", get(info))
        .route(&format!("/v1/{CHAIN}/ws"), get(ws))
        .route(&format!("/v1/{CHAIN}/{{*rest}}"), get(read).post(build))
        .with_state(backend);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.ok() });
    url::Url::parse(&format!("http://{addr}")).unwrap()
}
