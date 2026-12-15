//! devnet-cf530eb against a live anvil loaded with its dump (testdata/README.md, "The anvil dump"; the checks of
//! `at_head`): the node serves exactly the frozen blocks, the logs EVENTS.md 2's filters F1 to F9 fetch and the
//! senders; and after the core replays the stream, every word it keeps equals what the book returns at the head
//! (STATE.md 9.2's reads; OLO_INDEXING 5.2). The node listens on 127.0.0.1 only. Without anvil the test fails under
//! `OLOBOOK_REQUIRE_ANVIL=1` (CONTRIBUTING.md R28) and is skipped otherwise. One ignored test records a stream's
//! `chain-words.jsonl` from the live node that made it, when the stream is made.

#![cfg(test)]

mod at_head;
mod chain_words;
mod reconcile;

use at_head::{Keys, Node};
use olobook_conformance::{blocks, initial_state, meta};
use olobook_core::state::BlockInput;

/// Spec: STATE 9.2 (the core's words equal the chain's at the head of devnet-cf530eb; the verification list's reads
/// give the answers the state expects); OLO_INDEXING 1.7 (`pairDefaultsOf`); EVENTS 2 (the stream is exactly what F1 to
/// F9 fetch), 3.1.3, 4.10 (the TAKE ops), 4.9, 4.12 (orders kept below minQuote), 7.3, 7.4 (a multicall's Take and
/// Placed settle after the stream: a clone's Streams with TAKE ops add up); OLO_INDEXING 5.2; SYNC 5.4
#[test]
fn the_cf530eb_devnet_chain_at_its_head() {
    at_head::chain_at_its_head("devnet-cf530eb", true);
}

/// The port of `OLOBOOK_RPC_URL`, an anvil on 127.0.0.1.
fn connect() -> Node {
    let url = std::env::var("OLOBOOK_RPC_URL").expect("OLOBOOK_RPC_URL names the live node");
    let port = url
        .strip_prefix("http://127.0.0.1:")
        .and_then(|p| p.trim_end_matches('/').parse().ok())
        .expect("OLOBOOK_RPC_URL is http://127.0.0.1:<port>");
    Node {
        child: None,
        port,
        dump: None,
    }
}

/// Records a stream's chain words from the live node that made it (for the tool that makes the stream): after each
/// block of `OLOBOOK_RECORD_BLOCKS` (in the stream's directory) the core applies, every word its state holds, read with
/// `eth_call` at that block, one line each into `OLOBOOK_RECORD_OUT`, or only the last block's with
/// `OLOBOOK_RECORD_LAST=1` (the orphaned block, before the reorg replaces it). The core only chooses which keys to
/// read: every value is the chain's.
///
/// Spec: STATE 9.2 (the reads it records: positions, slots, configs, fee pots, settings, pair defaults, the native
/// balance, at each block)
#[test]
#[ignore = "records a stream's chain words from the live node that made it, when the stream is made"]
fn record_chain_words() {
    let name =
        std::env::var("OLOBOOK_RECORD_STREAM").expect("OLOBOOK_RECORD_STREAM names the stream");
    let file = std::env::var("OLOBOOK_RECORD_BLOCKS").unwrap_or_else(|_| "blocks.jsonl".to_owned());
    let out =
        std::env::var("OLOBOOK_RECORD_OUT").unwrap_or_else(|_| "chain-words.jsonl".to_owned());
    let last_only = std::env::var("OLOBOOK_RECORD_LAST").as_deref() == Ok("1");
    let node = connect();
    let meta = meta(&name).unwrap();
    let frozen = blocks(&name, &file).unwrap();
    let mut state = initial_state(&meta);
    let mut lines = Vec::new();
    for (i, block) in frozen.iter().enumerate() {
        let input = BlockInput {
            number: block.number,
            hash: block.hash,
            time: block.time,
            logs: &block.logs,
            senders: &block.senders,
        };
        state.apply_block(&input).unwrap();
        if last_only && i + 1 < frozen.len() {
            continue;
        }
        let keys = Keys::of(&state);
        let tag = format!("{:#x}", block.number);
        let line = keys.line(&node.batch(&keys.calls(&state, &tag)), block.number);
        lines.push(line.to_string());
    }
    let path = olobook_conformance::stream_dir(&name).join(out);
    std::fs::write(&path, lines.join("\n") + "\n").unwrap();
    eprintln!("{} lines of chain words: {}", lines.len(), path.display());
}
