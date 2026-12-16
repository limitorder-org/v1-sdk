//! The devnet stream of v1-core 8ae05c4 and an earlier periphery of the pair model
//! (testdata/README.md, "devnet-cf530eb"): every log applies with no anomaly, the multicall TAKE ops, the orders kept
//! below minQuote and the Flip to Make pairs' logs among them (EVENTS.md 3.1.3, 4.6, 4.9, 4.10, 4.12, 5.6), each
//! `Flipped` a flips row and each `PairSet` and `PairCancelled` a `flip_pair_events` row (SCHEMA.md 4.9); after every
//! block, every word the core keeps equals what the book returned for `eth_call` at that block (STATE.md 9.2's reads;
//! OLO_INDEXING 5.2); and its reorg, applied and rolled back as STATE.md 6 describes, the chain's words at both
//! branches.

#![cfg(test)]

mod chain_words;
#[path = "replay/pair_events.rs"]
mod pair_events;

use alloy_primitives::{Address, B256, b256};
use chain_words::{compare, int};
use olobook_conformance::{blocks, initial_state, meta, read_text, stream_dir};
use olobook_core::state::BlockInput;
use serde_json::Value;
use std::collections::BTreeSet;
use std::str::FromStr;

const NAME: &str = "devnet-cf530eb";

/// The pair strategy's events (OLO_INDEXING 4.5): `PolicySet((bool,uint112))`, `PairSet(uint32,uint256)`,
/// `PairCancelled(uint32,uint256)` and `Flipped(address,uint32,uint256)` with its leg's fills' version in bits 224-239.
const PAIR_MODEL: [B256; 4] = [
    b256!("0x93fc2589905b129a20b6fbe7511e20c5e14436885e56ffe7c9d5093b63fae0a5"),
    b256!("0x809a2afd0dd16c83fed1408d710e835175f9ce9df58e16776bce74b78bc171b2"),
    b256!("0xde1e1325b6b53d85fff35c805511080fbe803a603595f834cf4cf945bf8a9bfe"),
    b256!("0x0ec7138e88e68ca5b520eee64b1a9486e8ba2e0fd025abdb339d15070783429a"),
];

/// Spec: EVENTS 1.5 (a book log that does not decode or apply stops the chain; a log that does not decode or fails a
/// check is an anomaly), 3.1.3, 4.10 (the TAKE ops leading a stream, a stream of TAKE ops alone logging no Ops), 4.9,
/// 4.10, 4.12 (an order kept below minQuote by `modify`, a MODIFY op and a batch modify), 5.6 (the pairs' logs as the
/// pair model's FlipStrategy logs them pass every check: each `Flipped` is one flips row, a move's checked
/// against the pair in `fromVersion`; a `PairSet` upserts a pair, a `PairCancelled` removes it)
#[test]
fn every_log_applies_with_no_anomaly() {
    let meta = meta(NAME).unwrap();
    let mut state = initial_state(&meta);
    let (mut anomalies, mut flips) = (Vec::new(), Vec::new());
    let (mut flipped, mut kinds) = (0usize, [0usize; 4]);
    // The pairs the strategies' logs leave live: set by a PairSet, removed by a PairCancelled.
    let mut live = BTreeSet::new();
    for block in blocks(NAME, "blocks.jsonl").unwrap() {
        for log in &block.logs {
            let Some(kind) =
                (log.topics.first()).and_then(|t| PAIR_MODEL.iter().position(|m| m == t))
            else {
                continue;
            };
            kinds[kind] += 1;
            let pair = (
                log.address,
                log.topics
                    .get(1)
                    .map(|t| u32::from_be_bytes(t[28..].try_into().unwrap())),
            );
            match kind {
                1 => {
                    live.insert((pair.0, pair.1.unwrap()));
                }
                2 => {
                    live.remove(&(pair.0, pair.1.unwrap()));
                }
                3 => flipped += 1,
                _ => {}
            }
        }
        let input = BlockInput {
            number: block.number,
            hash: block.hash,
            time: block.time,
            logs: &block.logs,
            senders: &block.senders,
        };
        let out = state
            .apply_block(&input)
            .unwrap_or_else(|error| panic!("block {}: {error}", block.number));
        anomalies.extend(out.rows.anomalies);
        flips.extend(out.rows.flips);
    }
    assert!(kinds.iter().all(|n| *n > 0), "{kinds:?}");
    assert_eq!(anomalies, vec![]);
    assert_eq!(flips.len(), flipped);
    assert!(
        flips.iter().any(|f| f.from_version < f.version),
        "a move's flip"
    );
    assert!(flips.iter().all(|f| !f.grown_by.is_zero()));
    let pairs: BTreeSet<(Address, u32)> = state.book().flip_pairs().map(|(key, _)| *key).collect();
    assert_eq!(pairs, live);
}

/// Spec: EVENTS 5.6; SCHEMA 4.9 (each pair log one `flip_pair_events` row held to the logs, as `replay/pair_events.rs`
/// says: of the twelve, eight pairs hosted, two amended, one moved out of an older version and one cancelled; the
/// legs of the pairs a Stream hosted have no amount in the logs, seven have)
#[test]
fn pair_events_are_the_logs() {
    assert_eq!(pair_events::pair_events(NAME), ([8, 2, 1, 1], 7));
}

/// Spec: STATE 9.2; OI 5.2 (the transitions rebuild every word the chain holds, block by block: the TAKE ops' fills
/// and rests, the uncross of two TAKE ops, the orders kept below minQuote, a clone's Stream operations)
#[test]
fn chain_words_after_every_block() {
    let meta = meta(NAME).unwrap();
    let blocks = blocks(NAME, "blocks.jsonl").unwrap();
    let words: Vec<Value> = read_text(&stream_dir(NAME).join("chain-words.jsonl"))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(words.len(), blocks.len());
    let mut state = initial_state(&meta);
    for (block, line) in blocks.iter().zip(&words) {
        assert_eq!(block.number, int(&line["block"]));
        let input = BlockInput {
            number: block.number,
            hash: block.hash,
            time: block.time,
            logs: &block.logs,
            senders: &block.senders,
        };
        state
            .apply_block(&input)
            .unwrap_or_else(|error| panic!("block {}: {error}", block.number));
        compare(&state, line);
    }
}

/// One stream file of JSON lines.
fn lines(file: &str) -> Vec<Value> {
    read_text(&stream_dir(NAME).join(file))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

/// Spec: STATE 6.1, 6.3; ACCEPTANCE 3 (block X, a place and a multicall of a TAKE of it and a PLACE, applied, rolled
/// back to its parent, X' applied: the core's words equal the chain's at X as first mined and at X', and the rollback
/// restores the parent's state exactly)
#[test]
fn reorg_of_the_last_block() {
    let meta = meta(NAME).unwrap();
    let canonical = blocks(NAME, "blocks.jsonl").unwrap();
    let orphan = blocks(NAME, "orphan.jsonl").unwrap();
    let words = lines("chain-words.jsonl");
    let orphan_words = lines("chain-words-orphan.jsonl");
    let reorg: Value =
        serde_json::from_str(&read_text(&stream_dir(NAME).join("reorg.json")).unwrap()).unwrap();
    let (parent, x) = (int(&reorg["forkParent"]), int(&reorg["block"]));
    let (Some((x_prime, before)), [x_orphan], [orphan_line]) = (
        canonical.split_last(),
        orphan.as_slice(),
        orphan_words.as_slice(),
    ) else {
        panic!("the stream ends at X' and the orphan branch is X alone");
    };
    assert_eq!((x_prime.number, x_orphan.number), (x, x));
    assert_eq!(int(&orphan_line["block"]), x);
    assert_eq!(
        x_orphan.hash,
        B256::from_str(reorg["orphanHash"].as_str().unwrap()).unwrap()
    );
    assert_ne!(x_orphan.hash, x_prime.hash);
    let apply = |state: &mut olobook_core::state::DeploymentState,
                 block: &olobook_conformance::Block| {
        let input = BlockInput {
            number: block.number,
            hash: block.hash,
            time: block.time,
            logs: &block.logs,
            senders: &block.senders,
        };
        state.apply_block(&input).unwrap();
    };

    let mut state = initial_state(&meta);
    for block in before {
        apply(&mut state, block);
    }
    // The parent's words: the line of the last block before X with a log, nothing changing after it.
    let parent_line = words.iter().rev().find(|l| int(&l["block"]) < x).unwrap();
    compare(&state, parent_line);
    let at_parent = state.hashes();

    apply(&mut state, x_orphan);
    compare(&state, orphan_line);
    assert_ne!(state.hashes(), at_parent);

    state.rollback_to(parent).unwrap();
    assert_eq!(
        state.hashes(),
        at_parent,
        "the rollback restores the parent's hashes, full hash included"
    );
    assert_eq!(state.recompute_hashes().unwrap(), at_parent);
    assert_eq!(state.book().cursor().block, parent);
    assert_eq!(state.book().cursor().hash, x_prime.parent_hash);

    apply(&mut state, x_prime);
    compare(&state, words.last().unwrap());
    assert_eq!(state.recompute_hashes().unwrap(), state.hashes());
}

/// Spec: OLO_INDEXING 4.5 (the pair strategy's `PolicySet`, `PairSet`, `PairCancelled` and
/// `Flipped`, their words' reserved bits zero, a leg's fills' version at most the version it rests in); EVENTS 1.5
#[test]
fn the_pair_models_logs_decode() {
    use olobook_core::protocol::events::{StrategyEvent, decode_strategy};
    for block in blocks(NAME, "blocks.jsonl").unwrap() {
        for log in &block.logs {
            if !(log.topics.first()).is_some_and(|t| PAIR_MODEL.contains(t)) {
                continue;
            }
            let at = (block.number, log.log_index);
            match decode_strategy(log) {
                Ok(StrategyEvent::Flipped { leg, .. }) => assert!(
                    leg.from_version.0 >= 1 && leg.from_version <= leg.version,
                    "{at:?}"
                ),
                Ok(_) => {}
                Err(error) => panic!("{at:?}: {error}"),
            }
        }
    }
}
