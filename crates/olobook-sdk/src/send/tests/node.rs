//! A node on 127.0.0.1 (CONTRIBUTING.md R28) for the sends of TRANSACTIONS 5 and BACKEND_API 4.1. It mines nothing:
//! its count of every sender's mined transactions stays [`COUNTED`], and its pool's, however many it is sent, holds
//! only the ones a test says another wallet pooled. It answers what a send asks (`eth_call`, `eth_estimateGas`, the
//! fees, `eth_getTransactionCount`, `eth_sendRawTransaction`, an ERC-20's `allowance`), counts each method's requests
//! as they arrive, and holds those of a method a test holds until the test releases them. Every token's allowance is 1
//! until a test sets another or mines a block, taken for one that holds a reset, which makes it 0; and every token
//! refuses to change a non-zero allowance (TRANSACTIONS 4, "Reset first"), as USDT does: an estimate of an `approve`
//! to a non-zero amount reverts while the allowance is not 0.
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use alloy_primitives::{hex, keccak256};
use axum::extract::State;
use axum::routing::post;
use axum::{Json, Router};
use serde_json::{Value, json};
use tokio::sync::{Semaphore, watch};

use super::WAIT;

/// The node's count of any sender's mined transactions.
pub(super) const COUNTED: u64 = 5;

/// The selectors of ERC-20's `approve(address,uint256)` and `allowance(address,address)`, as calldata's hex.
const APPROVE: &str = "0x095ea7b3";
const ALLOWANCE: &str = "0xdd62ed3e";

struct Inner {
    held: Mutex<BTreeMap<String, Arc<Semaphore>>>,
    pooled: AtomicU64,
    refusing: AtomicBool,
    arrived: watch::Sender<BTreeMap<String, usize>>,
    /// Every token's allowance from every sender to every spender.
    allowance: AtomicU64,
}

/// The node, served until the test's runtime ends.
pub(super) struct Node {
    pub(super) url: url::Url,
    inner: Arc<Inner>,
}

fn rpc_error(id: &Value, message: &str) -> Json<Value> {
    Json(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32000, "message": message } }))
}

async fn answer(State(node): State<Arc<Inner>>, Json(body): Json<Value>) -> Json<Value> {
    let id = &body["id"];
    let method = body["method"].as_str().unwrap_or_default().to_owned();
    node.arrived
        .send_modify(|counts| *counts.entry(method.clone()).or_default() += 1);
    let gate = node.held.lock().unwrap().get(&method).cloned();
    if let Some(gate) = gate {
        gate.acquire().await.unwrap().forget();
    }
    let data = body["params"][0]["data"].as_str().unwrap_or_default();
    let allowance = node.allowance.load(Ordering::SeqCst);
    let result = match method.as_str() {
        "eth_call" if data.starts_with(ALLOWANCE) => {
            json!(format!("0x{allowance:064x}"))
        }
        "eth_call" => json!("0x"),
        "eth_estimateGas"
            if data.starts_with(APPROVE) && !data.ends_with(&"0".repeat(64)) && allowance != 0 =>
        {
            return rpc_error(id, "execution reverted");
        }
        "eth_estimateGas" => json!("0x5208"),
        "eth_gasPrice" | "eth_maxPriorityFeePerGas" => json!("0x1"),
        "eth_getTransactionCount" => {
            let pooled = match body["params"][1].as_str() {
                Some("pending") => node.pooled.load(Ordering::SeqCst),
                _ => 0,
            };
            json!(format!("{:#x}", COUNTED + pooled))
        }
        "eth_sendRawTransaction" if node.refusing.load(Ordering::SeqCst) => {
            return rpc_error(id, "insufficient funds for gas * price + value");
        }
        "eth_sendRawTransaction" => {
            let raw = hex::decode(body["params"][0].as_str().unwrap_or_default()).unwrap();
            json!(format!("{:#x}", keccak256(raw)))
        }
        _ => return rpc_error(id, "not served"),
    };
    Json(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

impl Node {
    pub(super) async fn start() -> Self {
        let inner = Arc::new(Inner {
            held: Mutex::new(BTreeMap::new()),
            pooled: AtomicU64::new(0),
            refusing: AtomicBool::new(false),
            arrived: watch::Sender::new(BTreeMap::new()),
            allowance: AtomicU64::new(1),
        });
        let app = Router::new()
            .route("/", post(answer))
            .with_state(Arc::clone(&inner));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = url::Url::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.ok() });
        Self { url, inner }
    }

    /// Lets the next `passing` requests of `method` through and holds every later one until [`Node::release`].
    pub(super) fn hold(&self, method: &str, passing: usize) {
        self.inner
            .held
            .lock()
            .unwrap()
            .insert(method.to_owned(), Arc::new(Semaphore::new(passing)));
    }

    /// Lets every request of `method` through, those held included.
    pub(super) fn release(&self, method: &str) {
        if let Some(gate) = self.inner.held.lock().unwrap().remove(method) {
            gate.add_permits(Semaphore::MAX_PERMITS / 2);
        }
    }

    /// `n` transactions of every sender in its pool, another wallet's: counted at `pending`, not at `latest`.
    pub(super) fn pool(&self, n: u64) {
        self.inner.pooled.store(n, Ordering::SeqCst);
    }

    /// Whether it answers a signed transaction with an error, as a node that does not take it does.
    pub(super) fn refuse_transactions(&self, refusing: bool) {
        self.inner.refusing.store(refusing, Ordering::SeqCst);
    }

    /// A block that holds the reset: every allowance is 0 from now on.
    pub(super) fn mine(&self) {
        self.allow(0);
    }

    /// Every allowance `amount` from now on.
    pub(super) fn allow(&self, amount: u64) {
        self.inner.allowance.store(amount, Ordering::SeqCst);
    }

    /// How many requests of `method` have arrived.
    pub(super) fn count(&self, method: &str) -> usize {
        self.inner
            .arrived
            .borrow()
            .get(method)
            .copied()
            .unwrap_or(0)
    }

    /// Once `n` requests of `method` have arrived, within [`WAIT`].
    pub(super) async fn arrived(&self, method: &str, n: usize) {
        let mut counts = self.inner.arrived.subscribe();
        let reached = counts.wait_for(|c| c.get(method).copied().unwrap_or(0) >= n);
        tokio::time::timeout(WAIT, reached).await.unwrap().unwrap();
    }
}
