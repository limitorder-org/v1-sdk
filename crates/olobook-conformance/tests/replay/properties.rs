//! Properties of the state over a stream, block by block (STATE.md 6, 7, 8, 9.1; SYNC.md 6.1):
//!
//! - each block applied then rolled back leaves the hashes as they were, and applied again reaches the same; at about
//!   400 sampled blocks a stream, the snapshot bytes are as they were too, and the incremental hashes are the
//!   recomputed ones;
//! - at some of those, the state through its snapshot and through its rows comes back with the same hashes;
//! - empty blocks inserted anywhere between the stream's blocks change nothing the stream ends with (SYNC.md 6.1: a
//!   final block with no log is skipped, since what time alone drives comes out the same at the next applied block).
//!
//! Sampling and insertions come from a fixed seed, the same for every stream, so a failure replays as it failed.

use alloy_primitives::B256;
use olobook_conformance::{Block, blocks, initial_state, meta};
use olobook_core::state::snapshot::Carries;
use olobook_core::state::{BlockInput, DeploymentState};

/// SplitMix64: a fixed, reproducible sequence.
struct Seed(u64);

impl Seed {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// A number in `0..n`.
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

fn input(block: &Block) -> BlockInput<'_> {
    BlockInput {
        number: block.number,
        hash: block.hash,
        time: block.time,
        logs: &block.logs,
        senders: &block.senders,
    }
}

fn snapshot(state: &DeploymentState) -> Vec<u8> {
    state.export_snapshot(&Carries::default()).unwrap()
}

/// The state through its snapshot and through its rows (STATE.md 7, 8.3) has its hashes.
fn round_trips(name: &str, state: &DeploymentState, bytes: &[u8]) {
    let (imported, _) = DeploymentState::import_snapshot(*state.config(), bytes).unwrap();
    assert_eq!(imported.hashes(), state.hashes(), "{name}: snapshot");
    assert_eq!(snapshot(&imported), bytes, "{name}: snapshot bytes");
    let windows = state
        .book()
        .windows()
        .map(|(m, w)| (*m, w.clone()))
        .collect();
    let loaded = DeploymentState::from_rows(
        *state.config(),
        *state.book().cursor(),
        &state.to_rows(),
        windows,
    )
    .unwrap();
    assert_eq!(loaded.hashes(), state.hashes(), "{name}: rows");
}

/// Every block of stream `name` rolls back: STATE 6.3 (each block rolled back leaves the hashes as they were, and
/// applied again reaches the same; at about 400 sampled blocks a stream, the snapshot bytes too, 8.4), 9.1 (the
/// incremental hashes are the recomputed ones, sampled), 7 and 8.3 (the state through its rows and its snapshot,
/// sampled).
pub(crate) fn every_block_rolls_back(name: &str) {
    let mut seed = Seed(0x01ab_0c0e);
    let meta = meta(name).unwrap();
    let stream = blocks(name, "blocks.jsonl").unwrap();
    let every = u64::try_from(stream.len() / 400).unwrap().max(1);
    let mut state = initial_state(&meta);
    for block in &stream {
        let sampled = seed.below(every) == 0;
        let previous = state.book().cursor().block;
        let hashes = state.hashes();
        let bytes = sampled.then(|| snapshot(&state));
        let first = state.apply_block(&input(block)).unwrap().hashes;
        if sampled {
            let recomputed = state.recompute_hashes().unwrap();
            assert_eq!(recomputed, first, "{name}: block {}", block.number);
        }
        state.rollback_to(previous).unwrap();
        assert_eq!(state.hashes(), hashes, "{name}: block {}", block.number);
        if let Some(bytes) = bytes {
            assert_eq!(snapshot(&state), bytes, "{name}: block {}", block.number);
        }
        let again = state.apply_block(&input(block)).unwrap().hashes;
        assert_eq!(again, first, "{name}: block {} applied again", block.number);
        if sampled && seed.below(10) == 0 {
            round_trips(name, &state, &snapshot(&state));
        }
    }
    round_trips(name, &state, &snapshot(&state));
}

/// The stream with empty blocks inserted: before each block whose number leaves room, up to three blocks between
/// it and the one before, at times between theirs.
fn with_empty_blocks(stream: &[Block], first: u64, seed: &mut Seed) -> Vec<Block> {
    let mut out = Vec::new();
    let (mut number, mut time) = (first, stream.first().map_or(0, |b| b.time));
    for block in stream {
        let mut room = block.number.saturating_sub(number).saturating_sub(1);
        for _ in 0..seed.below(4) {
            if room == 0 {
                break;
            }
            number += 1 + seed.below(room);
            room = block.number - number - 1;
            time += seed.below(block.time.saturating_sub(time) + 1);
            out.push(Block {
                number,
                hash: B256::from(alloy_primitives::U256::from(number)),
                parent_hash: B256::ZERO,
                time,
                logs: Vec::new(),
                senders: Default::default(),
            });
        }
        out.push(block.clone());
        (number, time) = (block.number, block.time);
    }
    out
}

/// Empty blocks inserted into stream `name` change nothing: SYNC 6.1 (a final block with no log is skipped: the
/// hourly values and the take windows' trims come out the same at the next applied block), EVENTS 8, STATE 4.1 (the
/// empty blocks change neither the end's bytes nor its hashes).
pub(crate) fn empty_blocks_change_nothing(name: &str) {
    let mut seed = Seed(0x5eed_b10c);
    let meta = meta(name).unwrap();
    let stream = blocks(name, "blocks.jsonl").unwrap();
    let mut straight = initial_state(&meta);
    for block in &stream {
        straight.apply_block(&input(block)).unwrap();
    }
    let start = initial_state(&meta).book().cursor().block;
    let padded = with_empty_blocks(&stream, start, &mut seed);
    assert!(
        padded.len() > stream.len(),
        "{name}: no room for an empty block"
    );
    let mut state = initial_state(&meta);
    for block in &padded {
        state.apply_block(&input(block)).unwrap();
    }
    assert_eq!(state.hashes(), straight.hashes(), "{name}");
    assert_eq!(snapshot(&state), snapshot(&straight), "{name}");
    assert_eq!(state.to_rows(), straight.to_rows(), "{name}");
}
