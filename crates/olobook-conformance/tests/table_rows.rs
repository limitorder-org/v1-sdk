//! The state's second form on the devnet streams (STATE.md 1, 6, 7; `replay/table_rows.rs`): a database kept by each
//! block's row writes holds, before every block, exactly the rows the block's undo record names as their previous
//! images; the record survives its encoding; and the state loaded back from that database at the end is the
//! replayed one.

#![cfg(test)]

#[path = "replay/table_rows.rs"]
mod replay;

/// Spec: STATE 6.1, 6.2, 7; SCHEMA 6 (the devnet: every kind, positions reused, batch replaces)
#[test]
fn devnet_full() {
    assert!(replay::table_rows("devnet-full") > 0);
}

/// Spec: STATE 6.1, 6.2, 7; SCHEMA 6 (devnet-cf530eb: TAKE ops leading streams, orders kept below minQuote)
#[test]
fn devnet_cf530eb() {
    assert!(replay::table_rows("devnet-cf530eb") > 0);
}

/// Spec: STATE 6.1, 6.2, 7; SCHEMA 6 (devnet-c82f40b)
#[test]
fn devnet_c82f40b() {
    assert!(replay::table_rows("devnet-c82f40b") > 0);
}
