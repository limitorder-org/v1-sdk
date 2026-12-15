//! A mock backend for the thin examples (tests/examples.rs), on 127.0.0.1 (CONTRIBUTING.md R28): the reads they make,
//! each answered in its section's shape (BACKEND_API 1.2-1.4, 2, 4.3, 5.1) for one market at one block, and the
//! WebSocket (6): a subscription's reply, one trade, one depth change above that block, then a close. It records the
//! path of every request, so a test can tell which reads an example made.

use axum::Router;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, State};
use axum::http::Uri;
use axum::response::Response;
use axum::routing::get;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

/// The chain path the mock serves.
pub(crate) const CHAIN: u64 = 1;

/// The block every answer is read at.
const BLOCK: u64 = 100;

/// The mock's record of requests.
#[derive(Default)]
pub(crate) struct Backend {
    /// The path of every request, in order.
    pub(crate) paths: Mutex<Vec<String>>,
}

fn view() -> Value {
    json!({ "generation": 1, "block": BLOCK, "hash": format!("0x{:064x}", BLOCK), "time": 1_700_000_000_000_u64 })
}

/// Market 1, WETH (18 decimals) for USDC (6): a tick's `price` is `P(tick) × 10^12` (1.2), so tick 26,250,010, whose
/// `P` is `250,010 × 10^(29 − 43)`, is 2500.1.
fn market() -> Value {
    json!({
        "marketId": 1, "version": 1, "symbol": "WETH-USDC", "default": true,
        "base": { "address": format!("0x{:040x}", 0xa), "symbol": "WETH", "decimals": 18 },
        "quote": { "address": format!("0x{:040x}", 0xb), "symbol": "USDC", "decimals": 6 },
        "feePpm": 500, "makerBps": 10_000, "sigFigs": 6, "minQuote": "1000000", "tickSpacing": 1, "proprietary": false,
    })
}

async fn read(
    State(backend): State<Arc<Backend>>,
    uri: Uri,
    Path(rest): Path<String>,
) -> axum::Json<Value> {
    backend.paths.lock().unwrap().push(uri.path().to_owned());
    let answer = match rest.as_str() {
        "exchangeInfo" => json!({ "view": view(), "markets": [market()] }),
        "depth" => json!({
            "view": view(),
            "asks": [["2500.100000000000000000", 26_250_010, "2000000000000000000"]],
            "bids": [["2499.900000000000000000", 26_249_990, "1500000000000000000"]],
        }),
        "trades" => json!({ "asOfBlock": BLOCK, "trades": [{
            "id": "99.3.0", "price": "2500.100000000000000000", "tick": 26_250_010, "base": "100000000000000000",
            "quote": "250010000", "time": 1_699_999_990_000_u64, "isBuyerMaker": false, "tx": format!("0x{:064x}", 7),
        }] }),
        "klines" => json!({ "asOfBlock": BLOCK, "klines": [[
            1_699_999_200_000_u64, "2500.100000000000000000", "2500.100000000000000000", "2500.100000000000000000",
            "2500.100000000000000000", "100000000000000000", 1_700_002_799_999_u64, "250010000", 1,
        ]] }),
        "account" => {
            json!({ "view": view(), "address": format!("0x{:040x}", 0xc), "asOfBlock": BLOCK, "balances": [{
            "tokenId": 1, "token": format!("0x{:040x}", 0xa), "symbol": "WETH",
            "wallet": { "amount": "5000000000000000000", "block": BLOCK, "hash": format!("0x{:064x}", BLOCK) },
            "book": "0", "claimable": "0", "locked": "1500000000000000000", "internal": "0",
            "allowances": { "book": null, "router": null, "clones": {} },
        }] })
        }
        "openOrders" => json!({ "asOfBlock": BLOCK, "next": null, "orders": [{
            "orderId": "1", "marketId": 1, "version": 1, "kind": "pool", "pos": 1, "slot": null, "index": null,
            "side": "BUY", "type": "LIMIT", "timeInForce": "GTC", "price": "2499.900000000000000000",
            "tick": 26_249_990, "origQty": "1500000000000000000", "executedQty": "0", "status": "NEW",
            "claimable": "0", "time": 1_699_999_000_000_u64, "updateTime": 1_699_999_000_000_u64,
            "tx": format!("0x{:064x}", 8),
        }] }),
        _ => json!({ "code": -1121, "msg": "unknown path", "details": null }),
    };
    axum::Json(answer)
}

async fn ws(State(backend): State<Arc<Backend>>, uri: Uri, upgrade: WebSocketUpgrade) -> Response {
    backend.paths.lock().unwrap().push(uri.path().to_owned());
    upgrade.on_upgrade(stream)
}

/// Waits for a SUBSCRIBE, replies, sends one trade and one depth change, and closes.
async fn stream(mut socket: WebSocket) {
    let Some(Ok(Message::Text(request))) = socket.recv().await else {
        return;
    };
    let request: Value = serde_json::from_str(request.as_str()).unwrap();
    let next = json!({ "generation": 1, "block": BLOCK + 1, "hash": format!("0x{:064x}", BLOCK + 1), "time": 0 });
    let messages = [
        json!({ "result": null, "id": request["id"] }),
        json!({ "stream": "1@trade", "view": next, "data": {
            "id": "101.0.0", "price": "2499.900000000000000000", "tick": 26_249_990, "base": "100000000000000000",
            "quote": "249990000", "time": 0, "isBuyerMaker": true, "tx": format!("0x{:064x}", 9),
        } }),
        json!({ "stream": "1@depth", "view": next, "data": {
            "bids": [["2499.900000000000000000", 26_249_990, "1400000000000000000"]], "asks": [],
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
    socket.send(Message::Close(None)).await.ok();
}

/// Serves the mock; its address.
pub(crate) async fn serve(backend: Arc<Backend>) -> url::Url {
    let app = Router::new()
        .route(&format!("/v1/{CHAIN}/ws"), get(ws))
        .route(&format!("/v1/{CHAIN}/{{*rest}}"), get(read))
        .with_state(backend);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.ok() });
    url::Url::parse(&format!("http://{addr}")).unwrap()
}
