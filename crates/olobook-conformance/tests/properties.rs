//! Properties of the state over the devnet streams, block by block (STATE.md 6, 7, 8, 9.1; SYNC.md 6.1), one test a
//! stream and a property (`replay/properties.rs`): every block rolls back, and empty blocks inserted between a
//! stream's blocks change nothing it ends with.

#![cfg(test)]

#[path = "replay/properties.rs"]
mod replay;

/// Spec: STATE 6.3, 8.4, 9.1, 7, 8.3 (as `every_block_rolls_back` says, on devnet-full)
#[test]
fn rolls_back_devnet_full() {
    replay::every_block_rolls_back("devnet-full");
}

/// Spec: STATE 6.3, 8.4, 9.1, 7, 8.3 (as `every_block_rolls_back` says, on devnet-cf530eb)
#[test]
fn rolls_back_devnet_cf530eb() {
    replay::every_block_rolls_back("devnet-cf530eb");
}

/// Spec: STATE 6.3, 8.4, 9.1, 7, 8.3 (as `every_block_rolls_back` says, on devnet-c82f40b)
#[test]
fn rolls_back_devnet_c82f40b() {
    replay::every_block_rolls_back("devnet-c82f40b");
}

/// Spec: SYNC 6.1, EVENTS 8, STATE 4.1 (as `empty_blocks_change_nothing` says, on devnet-full)
#[test]
fn empty_blocks_devnet_full() {
    replay::empty_blocks_change_nothing("devnet-full");
}

/// Spec: SYNC 6.1, EVENTS 8, STATE 4.1 (as `empty_blocks_change_nothing` says, on devnet-cf530eb)
#[test]
fn empty_blocks_devnet_cf530eb() {
    replay::empty_blocks_change_nothing("devnet-cf530eb");
}

/// Spec: SYNC 6.1, EVENTS 8, STATE 4.1 (as `empty_blocks_change_nothing` says, on devnet-c82f40b)
#[test]
fn empty_blocks_devnet_c82f40b() {
    replay::empty_blocks_change_nothing("devnet-c82f40b");
}
