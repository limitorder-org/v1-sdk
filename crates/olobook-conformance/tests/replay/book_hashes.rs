//! A stream's book hash after every block against the oracle's (testdata/README.md; STATE.md 9.1), the
//! book's logs applied as the oracle applied them.

use olobook_conformance::{blocks, initial_state, meta, oracle_hashes};
use olobook_core::state::BlockInput;

/// Replays a stream, every source's logs, and compares every block's book hash; returns the number of blocks
/// compared. No periphery log of a frozen stream writes an anomaly.
pub(crate) fn book_hashes(name: &str) -> usize {
    let meta = meta(name).unwrap();
    let blocks = blocks(name, "blocks.jsonl").unwrap();
    let oracle = oracle_hashes(name, "ts-book-hashes.jsonl").unwrap();
    assert_eq!(
        blocks.len(),
        oracle.len(),
        "{name}: one oracle hash per block"
    );
    let mut state = initial_state(&meta);
    for (block, expected) in blocks.iter().zip(&oracle) {
        assert_eq!((block.number, block.hash), (expected.block, expected.hash));
        let input = BlockInput {
            number: block.number,
            hash: block.hash,
            time: block.time,
            logs: &block.logs,
            senders: &block.senders,
        };
        let out = state
            .apply_block(&input)
            .unwrap_or_else(|error| panic!("{name}: block {}: {error}", block.number));
        assert_eq!(
            out.hashes.book, expected.book_hash,
            "{name}: the book hash after block {}",
            block.number
        );
        assert_eq!(out.rows.anomalies, vec![], "{name}: block {}", block.number);
    }
    assert_eq!(
        state.recompute_hashes().unwrap(),
        state.hashes(),
        "{name}: the incremental hashes are the recomputed ones"
    );
    blocks.len()
}
