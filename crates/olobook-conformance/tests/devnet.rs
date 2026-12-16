//! The devnet stream against its chain (testdata/README.md): after every block, every word the core keeps equals
//! what the book returned for `eth_call` at that block (OLO_INDEXING 5.2, "These transitions rebuild every position
//! word exactly"; STATE.md 9.2's reads); and its reorg, applied and rolled back as STATE.md 6 describes.

#![cfg(test)]

mod chain_words;

use alloy_primitives::B256;
use chain_words::{compare, int};
use olobook_conformance::{
    Block, Meta, blocks, initial_state, meta, oracle_hashes, read_text, stream_dir,
};
use olobook_core::state::{BlockInput, DeploymentState};
use serde_json::Value;
use std::str::FromStr;

const NAME: &str = "devnet-full";

fn apply(_meta: &Meta, state: &mut DeploymentState, block: &Block) {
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
    assert_eq!(out.rows.anomalies, vec![], "block {}", block.number);
}

/// Spec: STATE 9.2; OI 5.2 (the transitions rebuild every word the chain holds, block by block)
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
        apply(&meta, &mut state, block);
        compare(&state, line);
    }
}

/// Spec: STATE 6.1, 6.3; ACCEPTANCE 3 (block X applied, rolled back to its parent, X' applied: the book hash is the
/// oracle's at each step, and the rollback restores the parent's state exactly)
#[test]
fn reorg_of_the_last_block() {
    let meta = meta(NAME).unwrap();
    let canonical = blocks(NAME, "blocks.jsonl").unwrap();
    let orphan = blocks(NAME, "orphan.jsonl").unwrap();
    let hashes = oracle_hashes(NAME, "ts-book-hashes.jsonl").unwrap();
    let orphan_hashes = oracle_hashes(NAME, "ts-book-hashes-orphan.jsonl").unwrap();
    let reorg: Value =
        serde_json::from_str(&read_text(&stream_dir(NAME).join("reorg.json")).unwrap()).unwrap();
    let (parent, x) = (int(&reorg["forkParent"]), int(&reorg["block"]));
    let (Some((x_prime, before)), [x_orphan]) = (canonical.split_last(), orphan.as_slice()) else {
        panic!("the stream ends at X' and the orphan branch is X alone");
    };
    assert_eq!((x_prime.number, x_orphan.number), (x, x));
    assert_eq!(
        x_orphan.hash,
        B256::from_str(reorg["orphanHash"].as_str().unwrap()).unwrap()
    );
    assert_ne!(x_orphan.hash, x_prime.hash);

    let mut state = initial_state(&meta);
    for block in before {
        apply(&meta, &mut state, block);
    }
    assert_eq!(state.book().cursor().block, parent);
    let at_parent = state.hashes();
    let parent_hash = hashes.iter().find(|h| h.block == parent).unwrap();
    assert_eq!(at_parent.book, parent_hash.book_hash);

    apply(&meta, &mut state, x_orphan);
    assert_eq!(
        state.hashes().book,
        orphan_hashes[0].book_hash,
        "X as first mined"
    );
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

    apply(&meta, &mut state, x_prime);
    assert_eq!(
        state.hashes().book,
        hashes.last().unwrap().book_hash,
        "X' on the canonical branch"
    );
    assert_eq!(state.recompute_hashes().unwrap(), state.hashes());
}
