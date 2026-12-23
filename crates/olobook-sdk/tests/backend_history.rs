//! A wallet's history, Flip to Make pairs and rebates read through the backend client from a fixture of its own on
//! 127.0.0.1 (CONTRIBUTING.md R28; BACKEND_API 1.4, 1.5, 4.4, 4.5, 5.4): each asks its path with its section's
//! parameters, `minBlock` when given, and reads the answer into its type; an answer refusing the read is the API's
//! error with its `details`.

#![cfg(test)]

use std::sync::{Arc, Mutex};

use alloy_primitives::{Address, U256};
use axum::Router;
use axum::extract::{Path, State};
use axum::http::{StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use olobook_sdk::backend::BackendSource;
use olobook_sdk::backend::types::{
    HistoryEvent, HistoryKind, HistoryQuery, MarketScope, RebateKind,
};
use olobook_sdk::core::protocol::ids::{MarketId, Tick};
use olobook_sdk::error::BackendError;
use serde_json::{Value, json};

/// The block every answer is read at.
const BLOCK: u64 = 100;

/// The fixture's record of requests, and whether it refuses them as an indexing service it cannot read (1.5).
#[derive(Default)]
struct Fixture {
    requests: Mutex<Vec<String>>,
    refuse: Mutex<Option<&'static str>>,
}

fn view() -> Value {
    json!({ "generation": 1, "block": BLOCK, "hash": format!("0x{:064x}", BLOCK), "time": 1_700_000_000_000_u64 })
}

/// A fill of the wallet's bid in market 1 (4.4).
fn history() -> Value {
    json!({ "view": view(), "asOfBlock": BLOCK, "next": "cursor-2", "rows": [{
        "kind": "fill", "id": "99.3.0.0", "time": 1_699_999_990_000_u64, "tx": format!("0x{:064x}", 7),
        "marketId": 1, "version": 1, "order": { "kind": "pool", "version": 1, "pos": 1, "slot": null, "index": null },
        "side": "BUY", "tick": 26_249_990, "price": "2499.900000000000000000", "base": "100000000000000000",
        "quote": "249990000", "rebate": "12499", "orderListId": null,
    }] })
}

/// Clone 0xd's pair 1 in market 1, its bid leg empty, nothing flip-pending (4.5).
fn order_lists() -> Value {
    json!({ "view": view(), "asOfBlock": BLOCK, "orderLists": [{
        "orderListId": format!("0x{:040x}:1", 0xd), "contingencyType": "FTM", "clone": format!("0x{:040x}", 0xd),
        "strategy": format!("0x{:040x}", 0xe), "pairId": 1, "marketId": 1, "version": 1,
        "bidTick": 26_249_990, "bidPrice": "2499.900000000000000000", "askTick": 26_250_010,
        "askPrice": "2500.100000000000000000", "orders": [], "flips": { "bid": 0, "ask": 0 }, "roundTrips": 0,
        "roundTrips24h": 0, "hostedTime": null, "hostedTx": null, "hostedQty": null, "updatedTime": null,
        "pending": [],
    }] })
}

/// A later page of the wallet's rebates in market 1, its history not covering the last 24 hours (5.4).
fn rebates() -> Value {
    let none = json!({ "spread": "0", "slippage": "0", "fee": "0", "total": "0", "throughBest": false,
                       "excluded": false });
    json!({
        "asOfBlock": BLOCK, "apr": null, "rebate24h": null, "covered24h": false,
        "uncoveredReason": "history_incomplete", "avgLiquidity24h": "0", "markets": [], "cells": null,
        "savedVsTaking24h": null, "openOrders": 1, "openValue": "3749850000",
        "summary": { "savedVsTaking": none, "rebate": "12499", "orders": 1 },
        "lifetime": { "paid": "12499", "unclaimed": "0" }, "unclaimed": null, "unclaimedComplete": null,
        "rows": [{
            "kind": "claim", "block": 99, "logIndex": 5, "subIndex": 0, "time": 1_699_999_990_000_u64,
            "tx": format!("0x{:064x}", 7), "marketId": 1, "version": 1,
            "order": { "kind": "pool", "version": 1, "pos": 1, "slot": null, "index": null }, "side": "BUY",
            "tick": 26_249_990, "price": "2499.900000000000000000", "filled": "100000000000000000", "orders": 1,
            "rebate": "12499", "call": null, "savedVsTaking": null,
        }],
        "next": null,
    })
}

async fn read(State(fixture): State<Arc<Fixture>>, uri: Uri, Path(rest): Path<String>) -> Response {
    let request = uri.path_and_query().map_or(uri.path(), |p| p.as_str());
    fixture.requests.lock().unwrap().push(request.to_owned());
    if let Some(reason) = *fixture.refuse.lock().unwrap() {
        let body = json!({ "code": -1001, "msg": "unavailable", "details": { "reason": reason } });
        return (StatusCode::SERVICE_UNAVAILABLE, axum::Json(body)).into_response();
    }
    let answer = match rest.as_str() {
        "history" => history(),
        "openOrderList" => order_lists(),
        "rebates" => rebates(),
        _ => json!({ "code": -1121, "msg": "unknown path", "details": null }),
    };
    axum::Json(answer).into_response()
}

/// The fixture and a client of it, chain 1's path.
async fn backend() -> (Arc<Fixture>, BackendSource) {
    let fixture = Arc::new(Fixture::default());
    let app = Router::new()
        .route("/v1/1/{*rest}", get(read))
        .with_state(Arc::clone(&fixture));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.ok() });
    let url = url::Url::parse(&format!("http://{addr}")).unwrap();
    (fixture, BackendSource::new(url, "1".to_owned()).unwrap())
}

/// The last request the fixture was asked, without the chain's prefix.
fn last(fixture: &Fixture) -> String {
    let requests = fixture.requests.lock().unwrap();
    requests
        .last()
        .unwrap()
        .trim_start_matches("/v1/1/")
        .to_owned()
}

const ME: &str = "0x0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c";

/// Spec: BACKEND_API 4.4 (`history`: `address`, `kinds` a comma list, a market (`marketId`) or a pair (`base` and
/// `quote`), `before` and `limit`, answering `{ view, asOfBlock, rows, next }`), 1.4 (`minBlock`)
#[tokio::test]
async fn a_wallets_history_sends_its_kinds_scope_and_page() {
    let (fixture, api) = backend().await;
    let who = Address::repeat_byte(0xc);
    let all = api
        .history(who, HistoryQuery::default(), Some(100))
        .await
        .unwrap();
    assert_eq!(last(&fixture), format!("history?address={ME}&minBlock=100"));
    assert_eq!(
        (
            all.view.block,
            all.value.as_of_block,
            all.value.next.as_deref()
        ),
        (100, 100, Some("cursor-2"))
    );
    assert!(matches!(
        &all.value.rows[0].event,
        HistoryEvent::Fill { order, rebate, .. }
            if order.tick == Tick(26_249_990) && *rebate == U256::from(12_499u16)
    ));
    let market = HistoryQuery {
        kinds: vec![HistoryKind::Fill, HistoryKind::PairCancelled],
        scope: Some(MarketScope::Market(MarketId(1))),
        before: Some("cursor-2".into()),
        limit: Some(50),
    };
    api.history(who, market, None).await.unwrap();
    // The comma list's comma form-encoded, as every query value is: the backend reads `fill,pair_cancelled`.
    assert_eq!(
        last(&fixture),
        format!(
            "history?address={ME}&kinds=fill%2Cpair_cancelled&marketId=1&before=cursor-2&limit=50"
        )
    );
    let pair = HistoryQuery {
        scope: Some(MarketScope::Pair {
            base: Address::with_last_byte(0xa),
            quote: Address::with_last_byte(0xb),
        }),
        ..HistoryQuery::default()
    };
    api.history(who, pair, None).await.unwrap();
    assert_eq!(
        last(&fixture),
        format!(
            "history?address={ME}&base=0x{:040x}&quote=0x{:040x}",
            0xa, 0xb
        )
    );
}

/// Spec: BACKEND_API 4.5 (`openOrderList`: `address` and a market, optional, answering `{ view, asOfBlock, orderLists
/// }`), 1.4 (`minBlock`)
#[tokio::test]
async fn a_wallets_order_lists_are_read_of_a_market_or_of_all() {
    let (fixture, api) = backend().await;
    let who = Address::repeat_byte(0xc);
    let lists = api.open_order_list(who, None, Some(100)).await.unwrap();
    assert_eq!(
        last(&fixture),
        format!("openOrderList?address={ME}&minBlock=100")
    );
    let pair = &lists.value.order_lists[0];
    assert_eq!(
        (
            pair.order_list_id.as_str(),
            pair.orders.len(),
            pair.round_trips_24h
        ),
        ("0x000000000000000000000000000000000000000d:1", 0, Some(0))
    );
    api.open_order_list(who, Some(MarketId(1)), None)
        .await
        .unwrap();
    assert_eq!(
        last(&fixture),
        format!("openOrderList?address={ME}&marketId=1")
    );
}

/// Spec: BACKEND_API 5.4 (`rebates`: `address`, a market (`marketId`) or a pair (`base` and `quote`), `before` and
/// `limit`, answering `{ asOfBlock, …, rows, next }`), 1.4 (`minBlock`)
#[tokio::test]
async fn a_wallets_rebates_send_their_scope_and_page() {
    let (fixture, api) = backend().await;
    let who = Address::repeat_byte(0xc);
    let market = MarketScope::Market(MarketId(1));
    let page = api
        .rebates(who, market, Some("cursor-1"), Some(10), Some(100))
        .await
        .unwrap();
    assert_eq!(
        last(&fixture),
        format!("rebates?address={ME}&marketId=1&before=cursor-1&limit=10&minBlock=100")
    );
    assert_eq!(
        (
            page.covered_24h,
            page.uncovered_reason.as_deref(),
            page.unclaimed.is_none(),
            page.rows[0].kind.clone()
        ),
        (false, Some("history_incomplete"), true, RebateKind::Claim)
    );
    let pair = MarketScope::Pair {
        base: Address::with_last_byte(0xa),
        quote: Address::with_last_byte(0xb),
    };
    api.rebates(who, pair, None, None, None).await.unwrap();
    assert_eq!(
        last(&fixture),
        format!(
            "rebates?address={ME}&base=0x{:040x}&quote=0x{:040x}",
            0xa, 0xb
        )
    );
}

/// Spec: BACKEND_API 1.5 (`503 -1001` for a read that needs the indexing service when it cannot be read, `history`
/// 4.4, `openOrderList` 4.5 and `rebates` 5.4 among them, `details.reason` saying which)
#[tokio::test]
async fn a_read_the_indexing_service_cannot_serve_is_the_apis_error() {
    let (fixture, api) = backend().await;
    let who = Address::repeat_byte(0xc);
    let reason = "the indexing service's history could not be read";
    *fixture.refuse.lock().unwrap() = Some(reason);
    let refused = api
        .history(who, HistoryQuery::default(), None)
        .await
        .unwrap_err();
    assert!(matches!(
        &refused,
        BackendError::Api { status: 503, code: -1001, details: Some(d), .. } if d["reason"] == reason
    ));
    for read in [
        api.open_order_list(who, None, None).await.err(),
        api.rebates(who, MarketScope::Market(MarketId(1)), None, None, None)
            .await
            .err(),
    ] {
        assert!(matches!(
            read,
            Some(BackendError::Api {
                status: 503,
                code: -1001,
                ..
            })
        ));
    }
}
