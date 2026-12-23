//! A mock indexing service (IS API 2.1, 4.1-4.3, and an empty 5.2) over devnet-full's frozen stream
//! (testdata/README.md): a snapshot the core exports after block `S` (an input, as the writer's would be), every later
//! block as a BlockMessage whose `bookHash` is the oracle's (`ts-book-hashes.jsonl`), served by `/events` up to a block
//! and by the stream after it, with scripted faults: a wrong hash, a close code, a reorg through `orphan.jsonl`, an
//! `/events` page refused 410. Another book can be listed first on the same chain, both then at `{chainId}:{book}` paths (IS API 1.7, 2.1), the
//! other's never served. And it can leave a request unanswered: a snapshot after the first, a stream's handshake, or a
//! stream after some blocks, its connection held open. A test can close every stream open with a code of its choice
//! (`Mock::closing`), give a block's message its tokens (`Mock::tokens`), each at its own address in the registry unless
//! the test names another, its size in bytes (`Mock::padded`) and a message after it (`Mock::after`), each said again
//! every time the block is, and have every snapshot but the first taken after a later block, as a service that goes on
//! serves it (`Mock::devnet_then`).

use alloy_primitives::{Address, B256, U256};
use axum::Router;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use olobook_conformance::{Block, OracleHash, blocks, initial_state, meta, oracle_hashes};
use olobook_core::state::snapshot::Carries;
use olobook_core::state::{BlockInput, DeploymentState};
use olobook_sdk::indexer::{IndexerClient, IndexerOptions, IndexerSource};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A fault the stream plays once, on its first connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Fault {
    /// None.
    None,
    /// The first streamed block carries a wrong book hash.
    WrongHash,
    /// Close with this code after this many streamed blocks.
    Close(u16, usize),
    /// Stream the orphan of the last block, roll back, then the canonical last block.
    Reorg,
    /// On the first stream: wait a moment, move to the next generation, and close with 4410; from then on every
    /// snapshot and `/events` answer is 300 ms slow, so a reload takes a while, and the next snapshot fails once.
    NewGeneration,
}

/// A snapshot as the service serves it: its file, the block it is taken after, and its book and full hashes.
struct Snapshot {
    file: Vec<u8>,
    block: (u64, B256),
    hashes: (U256, U256),
}

impl Snapshot {
    /// The snapshot of `state` after `block`, compressed as the service's is.
    fn of(state: &DeploymentState, block: &Block) -> Self {
        let file = state.export_snapshot(&Carries::default()).unwrap();
        let hashes = state.hashes();
        Self {
            file: zstd::stream::encode_all(file.as_slice(), 3).unwrap(),
            block: (block.number, block.hash),
            hashes: (hashes.book, hashes.full),
        }
    }
}

/// The mock's data and counters.
pub(crate) struct Mock {
    pub(crate) chain_id: u64,
    pub(crate) book: String,
    /// Another book `/v1/info` lists first on the same chain, set before the mock is served.
    pub(crate) other: Mutex<Option<String>>,
    generation: AtomicU64,
    /// Milliseconds every snapshot and `/events` answer waits.
    slow_ms: AtomicU64,
    /// Snapshot requests still to fail with 503.
    pub(crate) failing: AtomicU64,
    /// `/events` requests still to be answered `410 reload_snapshot`.
    pub(crate) events_gone: AtomicU64,
    /// Snapshot requests after the first served still to go unanswered.
    pub(crate) hanging: AtomicU64,
    /// The next snapshot request after the first served waits for this to be notified.
    pub(crate) held: Mutex<Option<Arc<tokio::sync::Notify>>>,
    /// When each snapshot request arrived, before anything delays or answers it.
    pub(crate) snapshot_arrivals: Mutex<Vec<Instant>>,
    /// Stream handshakes still to go unanswered.
    pub(crate) hung_handshakes: AtomicU64,
    /// The first stream sends this many blocks, then nothing, not even a heartbeat, its connection held open.
    pub(crate) silent_after: Mutex<Option<usize>>,
    snapshot: Snapshot,
    /// Every snapshot served after the first; the first again if none.
    later: Option<Snapshot>,
    /// The served chain after the first snapshot: (number, hash, BlockMessage).
    chain: Vec<(u64, B256, Value)>,
    /// `/events` serves blocks up to this index of `chain` (exclusive); the stream the rest.
    events_until: usize,
    orphan: Option<Value>,
    /// The registry's addresses after the last block, by token id.
    registry: BTreeMap<u32, Address>,
    /// The `tokens` of a block's message, on the stream and in `/events`: empty for a block not named here. One without
    /// an `address` gets the registry's for its `tokenId`, zero where it has none.
    pub(crate) tokens: Mutex<BTreeMap<u64, Value>>,
    /// The orphan's `tokens`: empty unless set, their addresses as in `tokens`.
    pub(crate) orphan_tokens: Mutex<Value>,
    /// The size in bytes the stream gives a block's message, by a field of no meaning.
    pub(crate) padded: Mutex<Option<(u64, usize)>>,
    /// A text frame the stream sends right after a block's message.
    pub(crate) after: Mutex<BTreeMap<u64, String>>,
    /// Whether `/events` writes `"rollback": null`, as service v0.13.0 does; a later one has no such field.
    pub(crate) writes_rollback: Mutex<bool>,
    /// `/events` requests still to be answered with no block and a `next`.
    pub(crate) empty_pages: AtomicU64,
    fault: Mutex<Option<Fault>>,
    pub(crate) snapshots: AtomicU64,
    pub(crate) streams: AtomicU64,
    /// The `after` of each stream handshake, in order.
    pub(crate) stream_afters: Mutex<Vec<u64>>,
    /// A code sent here closes every stream open with it, each once it has sent its blocks; a stream opened later stays
    /// open: its handshake subscribes before it is counted in `streams`.
    pub(crate) closing: tokio::sync::watch::Sender<Option<u16>>,
    /// The `syncedBlock` of `/events` pages: the last block unless set.
    pub(crate) meta_synced: Mutex<Option<u64>>,
    /// The `syncedBlock` of the stream's heartbeats, sent once the stream has sent every block; none, no heartbeat.
    pub(crate) beat_synced: Mutex<Option<u64>>,
    /// The heartbeats' `chainHead`: one above their `syncedBlock` unless set.
    pub(crate) beat_head: Mutex<Option<u64>>,
    /// The heartbeats' `status`.
    pub(crate) beat_status: Mutex<&'static str>,
    /// The `chainHead` of `/events` pages: their `syncedBlock` unless set.
    pub(crate) meta_head: Mutex<Option<u64>>,
    /// The `status` of `/events` pages.
    pub(crate) meta_status: Mutex<&'static str>,
    /// The path and the `User-Agent` of every request, the stream's handshakes included, in order.
    pub(crate) agents: Mutex<Vec<(String, Option<String>)>>,
}

fn hex_word(v: U256) -> String {
    format!("0x{v:064x}")
}

/// The address of each token `state` holds, by its id.
fn registry(state: &DeploymentState) -> BTreeMap<u32, Address> {
    let tokens = state.book().tokens();
    tokens.map(|(id, token)| (id.0, token.address)).collect()
}

fn message(block: &Block, book_hash: U256, full_hash: U256) -> Value {
    let logs: Vec<Value> = block
        .logs
        .iter()
        .map(|l| {
            json!({
                "address": format!("{:#x}", l.address),
                "topics": l.topics.iter().map(|t| format!("{t:#x}")).collect::<Vec<_>>(),
                "data": format!("0x{}", alloy_primitives::hex::encode(&l.data)),
                "logIndex": l.log_index,
                "txHash": format!("{:#x}", l.tx_hash),
                "txIndex": l.tx_index,
            })
        })
        .collect();
    let senders: serde_json::Map<String, Value> = block
        .senders
        .iter()
        .map(|(tx, from)| (format!("{tx:#x}"), json!(format!("{from:#x}"))))
        .collect();
    json!({
        "type": "block",
        "number": block.number,
        "hash": format!("{:#x}", block.hash),
        "time": block.time,
        "parentHash": format!("{:#x}", block.parent_hash),
        "finalized": false,
        "logs": logs,
        "senders": senders,
        "tokens": [],
        "bookHash": hex_word(book_hash),
        "fullHash": hex_word(full_hash),
    })
}

impl Mock {
    /// devnet-full: the snapshot after line `snapshot_line` of `blocks.jsonl`, `/events` up to line `events_line`
    /// (exclusive), the stream after it; the orphan of the last block kept for a reorg.
    pub(crate) fn devnet(snapshot_line: usize, events_line: usize, fault: Fault) -> Arc<Self> {
        Self::devnet_then(snapshot_line, None, events_line, fault)
    }

    /// [`Mock::devnet`], every snapshot but the first taken after line `later_line`.
    pub(crate) fn devnet_then(
        snapshot_line: usize,
        later_line: Option<usize>,
        events_line: usize,
        fault: Fault,
    ) -> Arc<Self> {
        let meta = meta("devnet-full").unwrap();
        let all = blocks("devnet-full", "blocks.jsonl").unwrap();
        let oracle = oracle_hashes("devnet-full", "ts-book-hashes.jsonl").unwrap();
        let mut state = initial_state(&meta);
        let mut chain = Vec::new();
        let (mut snapshot, mut later) = (None, None);
        for (i, (block, expected)) in all.iter().zip(&oracle).enumerate() {
            let input = BlockInput {
                number: block.number,
                hash: block.hash,
                time: block.time,
                logs: &block.logs,
                senders: &block.senders,
            };
            let out = state.apply_block(&input).unwrap();
            assert_eq!(
                (expected.block, out.hashes.book),
                (block.number, expected.book_hash)
            );
            if i == snapshot_line {
                snapshot = Some(Snapshot::of(&state, block));
            }
            if Some(i) == later_line {
                later = Some(Snapshot::of(&state, block));
            }
            if i > snapshot_line {
                chain.push((
                    block.number,
                    block.hash,
                    message(block, expected.book_hash, out.hashes.full),
                ));
            }
        }
        let orphan = blocks("devnet-full", "orphan.jsonl").unwrap();
        let orphan_hash: Vec<OracleHash> =
            oracle_hashes("devnet-full", "ts-book-hashes-orphan.jsonl").unwrap();
        let orphan = orphan
            .first()
            .zip(orphan_hash.first())
            .map(|(b, h)| message(b, h.book_hash, U256::ZERO));
        let snapshot = snapshot.unwrap();
        let last = chain.last().map_or(snapshot.block.0, |(n, _, _)| *n);
        Arc::new(Self {
            chain_id: meta.chain_id,
            book: format!("{:#x}", meta.book),
            other: Mutex::new(None),
            generation: AtomicU64::new(7),
            slow_ms: AtomicU64::new(0),
            failing: AtomicU64::new(0),
            events_gone: AtomicU64::new(0),
            hanging: AtomicU64::new(0),
            held: Mutex::new(None),
            snapshot_arrivals: Mutex::new(Vec::new()),
            hung_handshakes: AtomicU64::new(0),
            silent_after: Mutex::new(None),
            snapshot,
            later,
            events_until: events_line.saturating_sub(snapshot_line + 1),
            chain,
            orphan,
            registry: registry(&state),
            tokens: Mutex::new(BTreeMap::new()),
            orphan_tokens: Mutex::new(json!([])),
            padded: Mutex::new(None),
            after: Mutex::new(BTreeMap::new()),
            writes_rollback: Mutex::new(true),
            empty_pages: AtomicU64::new(0),
            fault: Mutex::new(Some(fault)),
            snapshots: AtomicU64::new(0),
            streams: AtomicU64::new(0),
            stream_afters: Mutex::new(Vec::new()),
            closing: tokio::sync::watch::Sender::new(None),
            meta_synced: Mutex::new(None),
            beat_synced: Mutex::new(Some(last)),
            beat_head: Mutex::new(None),
            beat_status: Mutex::new("live"),
            meta_head: Mutex::new(None),
            meta_status: Mutex::new("live"),
            agents: Mutex::new(Vec::new()),
        })
    }

    /// The path of `book` on the chain: `{chainId}:{book}` when the chain has another book, else the chain id.
    fn path_of(&self, book: &str) -> String {
        if self.other.lock().unwrap().is_some() {
            format!("{}:{book}", self.chain_id)
        } else {
            self.chain_id.to_string()
        }
    }

    /// The path the mock serves its deployment at (IS API 1.7).
    pub(crate) fn path(&self) -> String {
        self.path_of(&self.book)
    }

    /// The generation served now.
    pub(crate) fn generation(&self) -> u64 {
        self.generation.load(Ordering::Relaxed)
    }

    /// The oracle's book hash after served block `number`.
    pub(crate) fn oracle(&self, number: u64) -> Option<U256> {
        self.chain
            .iter()
            .find(|(n, _, _)| *n == number)
            .map(|(_, _, msg)| {
                U256::from_str_radix(&msg["bookHash"].as_str().unwrap()[2..], 16).unwrap()
            })
    }

    async fn slow(&self) {
        let ms = self.slow_ms.load(Ordering::Relaxed);
        if ms > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
        }
    }

    /// The last block and its oracle book hash.
    pub(crate) fn last(&self) -> (u64, B256, U256) {
        let (number, hash, _) = self.chain.last().unwrap();
        (*number, *hash, self.oracle(*number).unwrap())
    }

    fn meta(&self) -> Value {
        let (block, hash) = self
            .chain
            .last()
            .map_or(self.snapshot.block, |(n, h, _)| (*n, *h));
        let block = self.meta_synced.lock().unwrap().unwrap_or(block);
        let head = self.meta_head.lock().unwrap().unwrap_or(block);
        let status = *self.meta_status.lock().unwrap();
        json!({
            "chainId": self.chain_id, "generation": self.generation(), "book": self.book,
            "syncedBlock": block, "syncedHash": format!("{hash:#x}"), "syncedTime": 0, "finalizedBlock": 0,
            "chainHead": head, "status": status, "protocolVersion": 1,
            "reducerVersion": olobook_core::REDUCER_VERSION, "historyFrom": { "block": 1, "time": 0 },
            "historyComplete": true,
        })
    }

    /// Where `(after, hash)` stands in the served chain: the index of the next block, or none (`reload_snapshot`).
    fn position(&self, after: u64, hash: B256) -> Option<usize> {
        if (after, hash) == self.snapshot.block {
            return Some(0);
        }
        self.chain
            .iter()
            .position(|(n, h, _)| (*n, *h) == (after, hash))
            .map(|i| i + 1)
    }

    /// The address of token `id` in the registry, zero where it has none.
    pub(crate) fn address(&self, id: u32) -> Address {
        self.registry.get(&id).copied().unwrap_or_default()
    }

    /// `tokens` as a test gave them, each without an address given its own.
    fn addressed(&self, tokens: &Value) -> Value {
        let mut tokens = tokens.clone();
        for token in tokens.as_array_mut().unwrap() {
            let id = u32::try_from(token["tokenId"].as_u64().unwrap()).unwrap();
            if token.get("address").is_none() {
                token["address"] = json!(self.address(id));
            }
        }
        tokens
    }

    /// The message of the chain's block at index `i`, its tokens as the test gave them.
    fn said(&self, i: usize) -> Value {
        let (number, _, message) = &self.chain[i];
        let mut message = message.clone();
        if let Some(tokens) = self.tokens.lock().unwrap().get(number) {
            message["tokens"] = self.addressed(tokens);
        }
        message
    }

    /// The text frame of a block's message, of the size the test gave it.
    fn framed(&self, message: &Value) -> String {
        let size = match *self.padded.lock().unwrap() {
            Some((number, size)) if message["number"] == json!(number) => size,
            _ => return message.to_string(),
        };
        let mut message = message.clone();
        message["pad"] = json!("");
        let pad = size - message.to_string().len();
        message["pad"] = json!("x".repeat(pad));
        message.to_string()
    }
}

fn gone() -> Response {
    let body = json!({ "meta": null, "error": { "code": "reload_snapshot", "message": "reload", "details": null } });
    (StatusCode::GONE, axum::Json(body)).into_response()
}

async fn info(State(mock): State<Arc<Mock>>) -> axum::Json<Value> {
    let deployment = |book: &str| {
        json!({
            "chainId": mock.chain_id, "book": book, "path": mock.path_of(book),
            "sources": {
                "router": "0x610178da211fef7d417bc0e6fed39f05609ad788",
                "brokerFactory": "0xa513e6e4b8f2a923d98304ec87f64353c4d5c853",
                "flipFactory": "0x2279b7a0a67db372996a5fab50d91eaa73d2ebe6",
            },
            "startBlock": 1, "status": "live", "syncedBlock": 0, "finalizedBlock": 0, "chainHead": 0,
            "pausedReason": null, "progress": null, "command": null, "providers": [], "rpcThreshold": 1,
        })
    };
    let other = mock.other.lock().unwrap().clone();
    let chains: Vec<Value> = other
        .iter()
        .map(|b| deployment(b))
        .chain([deployment(&mock.book)])
        .collect();
    axum::Json(json!({
        "meta": null,
        "service": { "version": "0.1.0", "protocolVersion": 1, "reducerVersion": olobook_core::REDUCER_VERSION, "rebuildEpoch": 1, "snapshotFormat": 1, "role": "writer" },
        "chains": chains,
    }))
}

/// Takes one from `counter` if it is above 0.
fn take_one(counter: &AtomicU64) -> bool {
    counter
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1))
        .is_ok()
}

async fn snapshot(State(mock): State<Arc<Mock>>) -> Response {
    mock.snapshot_arrivals.lock().unwrap().push(Instant::now());
    mock.slow().await;
    if mock.snapshots.load(Ordering::Relaxed) > 0 && take_one(&mock.hanging) {
        return std::future::pending().await;
    }
    let held = (mock.snapshots.load(Ordering::Relaxed) > 0)
        .then(|| mock.held.lock().unwrap().take())
        .flatten();
    if let Some(gate) = held {
        gate.notified().await;
    }
    if mock.failing.load(Ordering::Relaxed) > 0 {
        mock.failing.fetch_sub(1, Ordering::Relaxed);
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let again = mock.snapshots.fetch_add(1, Ordering::Relaxed) > 0;
    let served = (mock.later.as_ref())
        .filter(|_| again)
        .unwrap_or(&mock.snapshot);
    let mut headers = HeaderMap::new();
    let mut put = |name: &'static str, value: String| {
        headers.insert(name, HeaderValue::from_str(&value).unwrap());
    };
    put("x-olobook-generation", mock.generation().to_string());
    put("x-olobook-block", served.block.0.to_string());
    put("x-olobook-block-hash", format!("{:#x}", served.block.1));
    put("x-olobook-book-hash", hex_word(served.hashes.0));
    put("x-olobook-full-hash", hex_word(served.hashes.1));
    put("x-olobook-format", "1".into());
    put(
        "x-olobook-reducer",
        olobook_core::REDUCER_VERSION.to_string(),
    );
    (headers, served.file.clone()).into_response()
}

async fn events(
    State(mock): State<Arc<Mock>>,
    Query(q): Query<BTreeMap<String, String>>,
) -> Response {
    let generation: u64 = q["generation"].parse().unwrap();
    let after: u64 = q["after"].parse().unwrap();
    let hash: B256 = q["hash"].parse().unwrap();
    let limit: usize = q["limit"].parse().unwrap();
    mock.slow().await;
    if generation != mock.generation() || take_one(&mock.events_gone) {
        return gone();
    }
    let Some(from) = mock.position(after, hash) else {
        return gone();
    };
    let to = (from + limit).min(mock.events_until.max(from));
    let blocks: Vec<Value> = (from..to).map(|i| mock.said(i)).collect();
    let next = (to < mock.events_until).then(|| mock.chain[to - 1].0);
    let mut page = json!({ "meta": mock.meta(), "blocks": blocks, "next": next });
    if take_one(&mock.empty_pages) {
        (page["blocks"], page["next"]) = (json!([]), json!(after));
    }
    if *mock.writes_rollback.lock().unwrap() {
        page["rollback"] = Value::Null;
    }
    axum::Json(page).into_response()
}

async fn stream(
    State(mock): State<Arc<Mock>>,
    Query(q): Query<BTreeMap<String, String>>,
    ws: WebSocketUpgrade,
) -> Response {
    let after: u64 = q["after"].parse().unwrap();
    let hash: B256 = q["hash"].parse().unwrap();
    let generation: u64 = q["generation"].parse().unwrap();
    let closing = mock.closing.subscribe();
    mock.stream_afters.lock().unwrap().push(after);
    mock.streams.fetch_add(1, Ordering::Relaxed);
    if take_one(&mock.hung_handshakes) {
        return std::future::pending().await;
    }
    ws.on_upgrade(move |socket| play(mock, socket, after, hash, generation, closing))
}

async fn close(socket: &mut WebSocket, code: u16) {
    socket
        .send(Message::Close(Some(CloseFrame {
            code,
            reason: "".into(),
        })))
        .await
        .ok();
}

async fn play(
    mock: Arc<Mock>,
    mut socket: WebSocket,
    after: u64,
    hash: B256,
    generation: u64,
    mut closing: tokio::sync::watch::Receiver<Option<u16>>,
) {
    if generation != mock.generation() {
        return close(&mut socket, 4410).await;
    }
    if *mock.fault.lock().unwrap() == Some(Fault::NewGeneration) {
        mock.fault.lock().unwrap().take();
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        mock.generation.fetch_add(1, Ordering::Relaxed);
        mock.slow_ms.store(300, Ordering::Relaxed);
        mock.failing.store(1, Ordering::Relaxed);
        return close(&mut socket, 4410).await;
    }
    let Some(from) = mock.position(after, hash) else {
        return close(&mut socket, 4410).await;
    };
    let fault = mock.fault.lock().unwrap().take().unwrap_or(Fault::None);
    let silent_after = mock.silent_after.lock().unwrap().take();
    for i in 0..mock.chain.len() - from {
        if silent_after == Some(i) {
            // Silent until the client goes: its frames read, none sent.
            while let Some(Ok(_)) = socket.recv().await {}
            return;
        }
        let mut msg = mock.said(from + i);
        let last = from + i + 1 == mock.chain.len();
        match fault {
            Fault::WrongHash if i == 0 => msg["bookHash"] = json!(hex_word(U256::from(1u8))),
            Fault::Close(code, n) if i == n => return close(&mut socket, code).await,
            Fault::Reorg if last => {
                let mut orphan = mock.orphan.clone().unwrap();
                orphan["tokens"] = mock.addressed(&mock.orphan_tokens.lock().unwrap());
                socket
                    .send(Message::Text(orphan.to_string().into()))
                    .await
                    .ok();
                let (n, h, _) = &mock.chain[mock.chain.len() - 2];
                let rollback =
                    json!({ "type": "rollback", "toBlock": n, "toHash": format!("{h:#x}") });
                socket
                    .send(Message::Text(rollback.to_string().into()))
                    .await
                    .ok();
            }
            _ => {}
        }
        let number = mock.chain[from + i].0;
        let after = mock.after.lock().unwrap().get(&number).cloned();
        for text in [Some(mock.framed(&msg)), after].into_iter().flatten() {
            if socket.send(Message::Text(text.into())).await.is_err() {
                return;
            }
        }
    }
    // Live: a heartbeat now and then until the client goes, or the test closes the stream.
    loop {
        let synced = *mock.beat_synced.lock().unwrap();
        if let Some(synced) = synced {
            let head = mock.beat_head.lock().unwrap().unwrap_or(synced + 1);
            let status = *mock.beat_status.lock().unwrap();
            // The service's own heartbeat (v1-indexing-service src/api/stream.rs): these four fields, no other.
            let beat = json!({ "type": "heartbeat", "chainHead": head, "syncedBlock": synced, "status": status });
            if socket
                .send(Message::Text(beat.to_string().into()))
                .await
                .is_err()
            {
                return;
            }
        }
        tokio::select! {
            () = tokio::time::sleep(std::time::Duration::from_millis(200)) => {}
            Ok(()) = closing.changed() => {
                let code = *closing.borrow_and_update();
                if let Some(code) = code {
                    return close(&mut socket, code).await;
                }
            }
        }
    }
}

/// Records a request's path and `User-Agent`.
async fn agent(
    State(mock): State<Arc<Mock>>,
    request: axum::extract::Request,
) -> axum::extract::Request {
    let agent = request
        .headers()
        .get("user-agent")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let path = request.uri().path().to_owned();
    mock.agents.lock().unwrap().push((path, agent));
    request
}

/// `GET /fills` (IS API 5.2): the mock keeps no history, so a page of fills is empty.
async fn fills(State(mock): State<Arc<Mock>>) -> axum::Json<Value> {
    axum::Json(json!({ "meta": mock.meta(), "fills": [], "next": null }))
}

/// Serves the mock on 127.0.0.1 at a free port, its deployment at its path; the base URL.
pub(crate) async fn serve(mock: Arc<Mock>) -> url::Url {
    let chain = mock.path();
    let app = Router::new()
        .route("/v1/info", get(info))
        .route(&format!("/v1/{chain}/snapshot"), get(snapshot))
        .route(&format!("/v1/{chain}/events"), get(events))
        .route(&format!("/v1/{chain}/stream"), get(stream))
        .route(&format!("/v1/{chain}/fills"), get(fills))
        .layer(axum::middleware::map_request_with_state(
            Arc::clone(&mock),
            agent,
        ))
        .with_state(mock);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.ok() });
    url::Url::parse(&format!("http://{addr}")).unwrap()
}

/// A source of the mock's book with pages of 40 and reconnects after 50 ms, its other options as `set` makes them. The
/// client starts at the chain id's path; `connect` reads the one `/v1/info` lists.
pub(crate) async fn connect_with(
    mock: std::sync::Arc<Mock>,
    set: impl FnOnce(&mut IndexerOptions),
) -> IndexerSource {
    let base = serve(mock.clone()).await;
    let client = IndexerClient::new(base, mock.chain_id.to_string(), None).unwrap();
    let mut options = IndexerOptions::new(mock.chain_id, mock.book.parse().unwrap());
    options.page = 40;
    options.reconnect = Duration::from_millis(50);
    set(&mut options);
    IndexerSource::connect(client, options).await.unwrap()
}

/// Connects, waits until the source has applied the mock's last block, and checks its hash against the oracle's.
pub(crate) async fn follow(mock: std::sync::Arc<Mock>) -> IndexerSource {
    follow_with(mock, |_| {}).await
}

/// [`follow`] with the options `set` makes.
pub(crate) async fn follow_with(
    mock: std::sync::Arc<Mock>,
    set: impl FnOnce(&mut IndexerOptions),
) -> IndexerSource {
    let source = connect_with(mock.clone(), set).await;
    let mut events = source.subscribe();
    let (last, last_hash, oracle) = mock.last();
    let reached =
        |s: &IndexerSource| s.view().unwrap().block == last && s.view().unwrap().hash == last_hash;
    tokio::time::timeout(Duration::from_secs(30), async {
        while !reached(&source) {
            match events.recv().await {
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(e) => panic!("{e}"),
            }
        }
    })
    .await
    .unwrap();
    let book = source.read(|s| s.hashes().book).unwrap();
    assert_eq!(book, oracle, "the oracle's book hash after block {last}");
    let recomputed = source
        .read(|s| s.recompute_hashes().unwrap() == s.hashes())
        .unwrap();
    assert!(recomputed);
    source
}
