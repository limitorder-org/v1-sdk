//! The core's book hash after every block of devnet-full equals the oracle's (testdata/README.md;
//! STATE.md 9.1), the book's logs applied as the oracle applied them (`replay/book_hashes.rs`).

#![cfg(test)]

#[path = "replay/book_hashes.rs"]
mod replay;

/// Spec: STATE 9.1; EVENTS 4 (the devnet: every book event, a reorg's canonical branch)
#[test]
fn devnet_full() {
    assert_eq!(replay::book_hashes("devnet-full"), 445);
}
