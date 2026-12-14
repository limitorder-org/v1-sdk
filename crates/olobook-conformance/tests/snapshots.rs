//! Snapshots of the devnet streams (STATE.md 8.2 to 8.4; `replay/snapshots.rs`): a state exported mid-stream and
//! imported goes on to the same hashes after every later block as the replayed one, and at the end both export the
//! same bytes.

#![cfg(test)]

#[path = "replay/snapshots.rs"]
mod replay;

/// Spec: STATE 8.2, 8.3, 8.4 (the devnet)
#[test]
fn devnet_full() {
    assert!(replay::snapshots("devnet-full") > 0);
}

/// Spec: STATE 8.2, 8.3, 8.4 (devnet-cf530eb)
#[test]
fn devnet_cf530eb() {
    assert!(replay::snapshots("devnet-cf530eb") > 0);
}

/// Spec: STATE 8.2, 8.3, 8.4 (devnet-c82f40b: CREATE2 clones, a bulk's Flip operations)
#[test]
fn devnet_c82f40b() {
    assert!(replay::snapshots("devnet-c82f40b") > 0);
}
