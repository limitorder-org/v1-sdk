//! A local anvil loaded with a stream's dump (testdata/README.md, "The anvil dump"), on 127.0.0.1 only, and the stream
//! checked against it at its head: the node serves exactly the frozen blocks, the logs EVENTS.md 2's filters F1 to F9
//! fetch and the senders; and after the core replays the stream, every word it keeps equals what the book returns at
//! the head (STATE.md 9.2's reads; OLO_INDEXING 5.2). Without anvil a test fails under `OLOBOOK_REQUIRE_ANVIL=1`
//! (CONTRIBUTING.md R28) and is skipped otherwise.

use crate::{chain_words, reconcile};
use alloy_primitives::{Address, B256, U256, hex, keccak256};
use olobook_conformance::{Block, blocks, initial_state, meta, testdata, unreadable};
use olobook_core::protocol::events::RawLog;
use olobook_core::protocol::ids::{MarketId, Pos, Slot, TokenId, VersionNo};
use olobook_core::protocol::topics::{BROKER_CREATED, STRATEGY_CREATED, SWEPT, TRANSFER};
use olobook_core::state::{BlockInput, DeploymentConfig, DeploymentState, Flows, chain_reads};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::str::FromStr;
use std::time::Duration;

/// An anvil on 127.0.0.1: one this test started with a dump, both gone when dropped, or one already running.
pub(crate) struct Node {
    pub(crate) child: Option<Child>,
    pub(crate) port: u16,
    pub(crate) dump: Option<PathBuf>,
}

impl Drop for Node {
    fn drop(&mut self) {
        if let Some(child) = &mut self.child {
            if let Err(error) = child.kill() {
                eprintln!("stopping anvil: {error}");
            }
            if let Err(error) = child.wait() {
                eprintln!("waiting for anvil: {error}");
            }
        }
        if let Some(dump) = &self.dump
            && let Err(error) = std::fs::remove_file(dump)
        {
            eprintln!("removing {}: {error}", dump.display());
        }
    }
}

/// Whether anvil runs here; a missing one fails the test when `OLOBOOK_REQUIRE_ANVIL=1`.
fn anvil_found() -> bool {
    let found = Command::new("anvil")
        .arg("--version")
        .output()
        .is_ok_and(|out| out.status.success());
    if !found {
        assert_ne!(
            std::env::var("OLOBOOK_REQUIRE_ANVIL").as_deref(),
            Ok("1"),
            "anvil is missing and OLOBOOK_REQUIRE_ANVIL=1"
        );
        eprintln!("anvil is missing: the test is skipped");
    }
    found
}

/// Starts anvil on a free local port with the gunzipped dump of stream `name`, and waits until it answers.
fn start(name: &str) -> Node {
    let dump = std::env::temp_dir().join(format!("olobook-{name}-{}.json", std::process::id()));
    let path = testdata().join(format!("anvil/{name}.state.json.gz"));
    let packed = std::fs::File::open(&path).unwrap_or_else(|e| panic!("{}", unreadable(&path, &e)));
    let mut out = std::fs::File::create(&dump).unwrap();
    std::io::copy(&mut flate2::read::GzDecoder::new(packed), &mut out).unwrap();
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let child = Command::new("anvil")
        .arg("--load-state")
        .arg(&dump)
        .args([
            "--host",
            "127.0.0.1",
            "--port",
            &port.to_string(),
            "--silent",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let node = Node {
        child: Some(child),
        port,
        dump: Some(dump),
    };
    for _ in 0..600 {
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            return node;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    panic!("anvil did not answer on port {port}");
}

/// The body of a chunked HTTP/1.1 response.
fn dechunk(mut body: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let line = body.windows(2).position(|w| w == b"\r\n").unwrap();
        let size =
            usize::from_str_radix(std::str::from_utf8(&body[..line]).unwrap().trim(), 16).unwrap();
        if size == 0 {
            return out;
        }
        out.extend_from_slice(&body[line + 2..line + 2 + size]);
        body = &body[line + 2 + size + 2..];
    }
}

impl Node {
    /// One JSON-RPC request (or batch) over a plain HTTP/1.1 POST.
    fn rpc(&self, request: &Value) -> Value {
        let text = request.to_string();
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        write!(
            stream,
            "POST / HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
            self.port,
            text.len()
        )
        .unwrap();
        let mut response = Vec::new();
        stream.read_to_end(&mut response).unwrap();
        let split = response.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let head = String::from_utf8_lossy(&response[..split]).to_lowercase();
        assert!(head.starts_with("http/1.1 200"), "{head}");
        let body = &response[split + 4..];
        let body = if head.contains("transfer-encoding: chunked") {
            dechunk(body)
        } else {
            body.to_vec()
        };
        serde_json::from_slice(&body).unwrap()
    }

    /// The results of a batch of `(method, params)` calls, in order.
    pub(crate) fn batch(&self, calls: &[(&str, Value)]) -> Vec<Value> {
        self.answers(calls)
            .into_iter()
            .map(|answer| answer.unwrap_or_else(|error| panic!("{error}")))
            .collect()
    }

    /// The answers of a batch of `(method, params)` calls, in order: each its result, or its error.
    fn answers(&self, calls: &[(&str, Value)]) -> Vec<Result<Value, Value>> {
        let request: Vec<Value> = calls
            .iter()
            .enumerate()
            .map(|(id, (method, params))| {
                json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
            })
            .collect();
        let mut by_id: BTreeMap<u64, Result<Value, Value>> = BTreeMap::new();
        for answer in self.rpc(&Value::Array(request)).as_array().unwrap() {
            let result = match answer.get("error") {
                Some(error) => Err(error.clone()),
                None => Ok(answer["result"].clone()),
            };
            by_id.insert(answer["id"].as_u64().unwrap(), result);
        }
        (0..calls.len() as u64)
            .map(|id| by_id.remove(&id).unwrap())
            .collect()
    }
}

fn quantity(value: &Value) -> u64 {
    u64::from_str_radix(value.as_str().unwrap().trim_start_matches("0x"), 16).unwrap()
}

fn chain_log(value: &Value) -> (u64, RawLog) {
    let log = RawLog {
        address: Address::from_str(value["address"].as_str().unwrap()).unwrap(),
        topics: value["topics"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| B256::from_str(t.as_str().unwrap()).unwrap())
            .collect(),
        data: hex::decode(value["data"].as_str().unwrap()).unwrap(),
        log_index: u32::try_from(quantity(&value["logIndex"])).unwrap(),
        tx_hash: B256::from_str(value["transactionHash"].as_str().unwrap()).unwrap(),
        tx_index: u32::try_from(quantity(&value["transactionIndex"])).unwrap(),
    };
    (quantity(&value["blockNumber"]), log)
}

/// Whether EVENTS.md 2's filters F1 to F9 fetch a log of the deployment `config`, its registered clones and
/// strategies known (F3: Uncross is not a source, EVENTS.md 2, 3.3, so none of its logs).
fn fetched(
    config: &DeploymentConfig,
    clones: &BTreeSet<Address>,
    strategies: &BTreeSet<Address>,
    log: &RawLog,
) -> bool {
    let topic0 = log.topics.first().copied();
    let by = |source: Option<Address>, topics: &[B256]| {
        source == Some(log.address) && topic0.is_some_and(|t| topics.contains(&t))
    };
    let book = config.book.into_word();
    let transfer = topic0 == Some(TRANSFER)
        && (log.topics.get(1) == Some(&book) || log.topics.get(2) == Some(&book));
    log.address == config.book
        || by(config.router, &[SWEPT])
        || by(config.broker_factory, &[BROKER_CREATED])
        || (config.broker_factory.is_some() && clones.contains(&log.address))
        || by(config.flip_factory, &[STRATEGY_CREATED])
        || (config.flip_factory.is_some() && strategies.contains(&log.address))
        || ((config.broker_factory.is_some() || config.router.is_some()) && transfer)
}

/// The frozen blocks are the node's: number, hash, parent and time; the logs it holds that F1 to F9 fetch, exactly;
/// each recorded sender.
fn check_stream(node: &Node, config: &DeploymentConfig, state: &DeploymentState, frozen: &[Block]) {
    let headers: Vec<(&str, Value)> = frozen
        .iter()
        .map(|b| {
            (
                "eth_getBlockByNumber",
                json!([format!("{:#x}", b.number), false]),
            )
        })
        .collect();
    for (block, header) in frozen.iter().zip(node.batch(&headers)) {
        assert_eq!(
            header["hash"].as_str().unwrap(),
            format!("{:#x}", block.hash)
        );
        assert_eq!(
            header["parentHash"].as_str().unwrap(),
            format!("{:#x}", block.parent_hash)
        );
        assert_eq!(quantity(&header["timestamp"]), block.time);
    }
    let last = frozen.last().unwrap().number;
    let logs = node.batch(&[(
        "eth_getLogs",
        json!([{"fromBlock": "0x0", "toBlock": format!("{last:#x}")}]),
    )]);
    let clones: BTreeSet<Address> = state.book().brokers().map(|(a, _)| *a).collect();
    let strategies: BTreeSet<Address> = state.book().strategies().map(|(a, _)| *a).collect();
    let chain: BTreeMap<(u64, u32), RawLog> = logs[0]
        .as_array()
        .unwrap()
        .iter()
        .map(chain_log)
        .filter(|(_, log)| fetched(config, &clones, &strategies, log))
        .map(|(block, log)| ((block, log.log_index), log))
        .collect();
    let ours: BTreeMap<(u64, u32), RawLog> = frozen
        .iter()
        .flat_map(|b| {
            b.logs
                .iter()
                .map(|log| ((b.number, log.log_index), log.clone()))
        })
        .collect();
    assert_eq!(chain.len(), ours.len(), "the logs F1 to F9 fetch");
    assert_eq!(chain, ours);
    eprintln!(
        "{} headers, {} logs, {} senders checked against the node",
        frozen.len(),
        ours.len(),
        frozen.iter().map(|b| b.senders.len()).sum::<usize>()
    );
    let senders: Vec<(&B256, &Address)> = frozen.iter().flat_map(|b| &b.senders).collect();
    let calls: Vec<(&str, Value)> = senders
        .iter()
        .map(|(tx, _)| ("eth_getTransactionByHash", json!([format!("{tx:#x}")])))
        .collect();
    for ((tx, sender), answer) in senders.iter().zip(node.batch(&calls)) {
        let from = Address::from_str(answer["from"].as_str().unwrap()).unwrap();
        assert_eq!(from, **sender, "the sender of {tx}");
    }
}

/// An `eth_call` of the book at the head: the selector of `signature`, then `args` as words.
pub(crate) fn call(book: Address, signature: &str, args: &[U256]) -> (&'static str, Value) {
    call_at(book, signature, args, "latest")
}

/// An `eth_call` of the book at block `tag`.
fn call_at(book: Address, signature: &str, args: &[U256], tag: &str) -> (&'static str, Value) {
    let mut data = keccak256(signature.as_bytes())[..4].to_vec();
    for arg in args {
        data.extend_from_slice(&arg.to_be_bytes::<32>());
    }
    let tx = json!({"to": format!("{book:#x}"), "data": hex::encode_prefixed(data)});
    ("eth_call", json!([tx, tag]))
}

/// A call's result as its words.
pub(crate) fn words(result: &Value) -> Vec<U256> {
    hex::decode(result.as_str().unwrap())
        .unwrap()
        .chunks(32)
        .map(U256::from_be_slice)
        .collect()
}

pub(crate) fn as_word(address: Address) -> U256 {
    U256::from_be_slice(address.as_slice())
}

/// A version's C: K with the version's share, fee and number in its tag (OLO_INDEXING 1.1, 2).
fn version_c(state: &DeploymentState, (market, version): (MarketId, VersionNo)) -> U256 {
    let k = state.book().market(market).unwrap().key;
    let v = state.book().version((market, version)).unwrap();
    k | (U256::from(v.maker_bps) << 174)
        | (U256::from(v.fee_ppm) << 188)
        | (U256::from(version.0) << 208)
}

/// Every position, slot, market, token and pair the state knows.
pub(crate) struct Keys {
    positions: Vec<(MarketId, VersionNo, Pos)>,
    slots: Vec<(MarketId, VersionNo, Address, Slot)>,
    markets: Vec<MarketId>,
    tokens: Vec<TokenId>,
    pairs: Vec<(Address, Address)>,
}

impl Keys {
    pub(crate) fn of(state: &DeploymentState) -> Self {
        let b = state.book();
        Self {
            positions: b.positions().map(|(k, _)| *k).collect(),
            slots: b.slots().map(|(k, _)| *k).collect(),
            markets: b.markets().map(|(m, _)| *m).collect(),
            tokens: b.tokens().map(|(t, _)| *t).collect(),
            pairs: b.pair_defaults().map(|(k, _)| *k).collect(),
        }
    }

    /// The calls that read the book's words of these keys at block `tag`, in the order `line` reads their results.
    pub(crate) fn calls(&self, state: &DeploymentState, tag: &str) -> Vec<(&'static str, Value)> {
        let book = state.config().book;
        let call = |book, signature, args: &[U256]| call_at(book, signature, args, tag);
        let mut calls = Vec::new();
        for (m, v, pos) in &self.positions {
            let c = version_c(state, (*m, *v));
            calls.push(call(
                book,
                "orderWord(uint256,uint32)",
                &[c, U256::from(pos.0)],
            ));
        }
        for (m, v, maker, slot) in &self.slots {
            let args = [
                version_c(state, (*m, *v)),
                as_word(*maker),
                U256::from(slot.0),
            ];
            calls.push(call(book, "batchOf(uint256,address,uint16)", &args));
        }
        for m in &self.markets {
            calls.push(call(book, "configOf(uint32)", &[U256::from(m.0)]));
        }
        for t in &self.tokens {
            let args = [U256::from(t.0), U256::ZERO];
            calls.push(call(book, "balanceOf(uint256,address)", &args));
        }
        for signature in [
            "owner()",
            "pendingOwner()",
            "feeRecipient()",
            "listingFeeCurrent()",
        ] {
            calls.push(call(book, signature, &[]));
        }
        let pair_of = "pairDefaultsOf(address,address)";
        calls.push(call(book, pair_of, &[U256::ZERO, U256::from(1u8)]));
        for (a, c) in &self.pairs {
            calls.push(call(book, pair_of, &[as_word(*a), as_word(*c)]));
        }
        calls.push(("eth_getBalance", json!([format!("{book:#x}"), tag])));
        calls
    }

    /// The results of `calls` as a line of `chain-words.jsonl` at `block`.
    pub(crate) fn line(&self, results: &[Value], block: u64) -> Value {
        let mut next = results.iter();
        let mut take = || words(next.next().unwrap());
        let hex_word = |w: U256| format!("{w:#x}");
        let address = |w: U256| format!("{:#x}", Address::from_word(w.into()));
        let positions: Vec<Value> = (self.positions.iter())
            .map(|(m, v, p)| json!([m.0, v.0, p.0, hex_word(take()[0])]))
            .collect();
        let slots: Vec<Value> = (self.slots.iter())
            .map(|(m, v, maker, s)| {
                let w = take();
                json!([
                    m.0,
                    v.0,
                    format!("{maker:#x}"),
                    s.0,
                    hex_word(w[0]),
                    hex_word(w[1])
                ])
            })
            .collect();
        let configs: Vec<Value> = (self.markets.iter())
            .map(|m| json!([m.0, hex_word(take()[0])]))
            .collect();
        let pots: Vec<Value> = (self.tokens.iter())
            .map(|t| json!([t.0, hex_word(take()[0])]))
            .collect();
        let (owner, pending) = (address(take()[0]), address(take()[0]));
        let (recipient, listing) = (address(take()[0]), hex_word(take()[0]));
        let global = take();
        let pairs: Vec<Value> = (self.pairs.iter())
            .map(|(a, c)| {
                let p = take();
                let (floor, share) = (p[0].to::<u64>(), p[3].to::<u64>());
                json!([
                    format!("{a:#x}"),
                    format!("{c:#x}"),
                    floor,
                    !p[2].is_zero(),
                    share,
                    !p[5].is_zero()
                ])
            })
            .collect();
        // eth_getBalance answers a quantity, not a word.
        let native = U256::from_str(results.last().unwrap().as_str().unwrap()).unwrap();
        let native = hex_word(native);
        json!({
            "block": block, "positions": positions, "slots": slots, "configs": configs, "pots": pots,
            "owner": owner, "pendingOwner": pending, "feeRecipient": recipient, "listingFee": listing,
            "globalFloorPpm": global[1].to::<u64>(), "globalMakerBps": global[4].to::<u64>(),
            "pairs": pairs, "native": native,
        })
    }
}

/// The core's verification list (STATE.md 9.2: `olobook_core::state::chain_reads`) read by `eth_call` at the head, as a
/// verifier reads it: the state answers every read, and every answer is exactly the bytes the state expects. The list
/// holds every kind of read, `pairDefaultsOf(address(0), address(1))` and a live position of a version older than its
/// market's current one among them, so that each rule of the list meets the chain. The number of reads.
fn chain_reads_at_the_head(node: &Node, state: &DeploymentState) -> usize {
    let reads = chain_reads(state);
    assert_eq!(reads.unanswered, Vec::<String>::new(), "unanswered");
    let book = state.config().book;
    let calls: Vec<(&str, Value)> = (reads.reads.iter())
        .map(|read| {
            let tx =
                json!({"to": format!("{book:#x}"), "data": hex::encode_prefixed(&read.calldata)});
            ("eth_call", json!([tx, "latest"]))
        })
        .collect();
    let differences: Vec<String> = (reads.reads.iter().zip(node.answers(&calls)))
        .filter_map(|(read, answer)| {
            let chain = answer.ok().and_then(|v| hex::decode(v.as_str()?).ok());
            (chain.as_deref() != Some(read.expected.as_slice())).then(|| {
                let ours = hex::encode(&read.expected);
                format!(
                    "{}: ours {ours}, chain {:?}",
                    read.what,
                    chain.map(hex::encode)
                )
            })
        })
        .collect();
    assert_eq!(differences, Vec::<String>::new());
    for kind in [
        "owner",
        "pendingOwner",
        "feeRecipient",
        "listingFeeCurrent",
        "pairDefaultsOf(",
        "balanceOf(",
        "configOf(",
        "orderWord(",
        "batchOf(",
    ] {
        let read = |r: &&olobook_core::state::ChainRead| r.what.starts_with(kind);
        assert!(reads.reads.iter().any(|r| read(&r)), "no {kind} read");
    }
    let global = chain_words::global_pair_read();
    assert!(
        reads.reads.iter().any(|r| r.what == global),
        "no {global} read"
    );
    let b = state.book();
    let older = (b.positions())
        .filter(|(k, r)| r.is_live() && b.market(k.0).is_some_and(|m| m.current_version != k.1));
    assert!(older.count() > 0, "no live position of an older version");
    reads.reads.len()
}

/// The stream `name` replayed by the core, and the anvil of its dump: the node holds exactly its blocks and fetched
/// logs, the core's words equal the book's at the head, its verification list reads the book's own answers, and, with
/// `reconciled`, every checked account's flows add up.
pub(crate) fn chain_at_its_head(name: &str, reconciled: bool) {
    if !anvil_found() {
        return;
    }
    let meta = meta(name).unwrap();
    let frozen = blocks(name, "blocks.jsonl").unwrap();
    let mut state = initial_state(&meta);
    let mut flows = Flows::new();
    for block in &frozen {
        let input = BlockInput {
            number: block.number,
            hash: block.hash,
            time: block.time,
            logs: &block.logs,
            senders: &block.senders,
        };
        for (key, flow) in state.apply_block(&input).unwrap().flows {
            flows.entry(key).or_default().add(&flow).unwrap();
        }
    }
    let node = start(name);
    let head = quantity(&node.batch(&[("eth_blockNumber", json!([]))])[0]);
    assert_eq!(head, meta.to_block, "the dump's head");
    check_stream(&node, &meta.config, &state, &frozen);
    let keys = Keys::of(&state);
    let line = keys.line(&node.batch(&keys.calls(&state, "latest")), head);
    assert!(!line["positions"].as_array().unwrap().is_empty());
    chain_words::compare(&state, &line);
    let verified = chain_reads_at_the_head(&node, &state);
    eprintln!(
        "at block {head}: {verified} verification reads, {} positions, {} slots, {} markets, {} pots, {} pairs equal the \
         book's words",
        keys.positions.len(),
        keys.slots.len(),
        keys.markets.len(),
        keys.tokens.len(),
        keys.pairs.len()
    );
    if reconciled {
        reconcile::reconcile(&node, &state, &flows, &frozen);
    }
}
