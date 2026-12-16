//! A stream's snapshot (STATE.md 8.2 to 8.4): a state exported mid-stream and imported goes on to the same hashes
//! after every later block as the replayed one, and at the end both export the same bytes.

use olobook_conformance::{Block, blocks, initial_state, meta};
use olobook_core::state::snapshot::Carries;
use olobook_core::state::{BlockInput, DeploymentState};

fn apply(state: &mut DeploymentState, block: &Block) {
    let input = BlockInput {
        number: block.number,
        hash: block.hash,
        time: block.time,
        logs: &block.logs,
        senders: &block.senders,
    };
    state.apply_block(&input).unwrap();
}

/// Replays a stream, snapshots it after its middle block and replays the rest on both states; returns the size of
/// the last snapshot.
pub(crate) fn snapshots(name: &str) -> usize {
    let meta = meta(name).unwrap();
    let blocks = blocks(name, "blocks.jsonl").unwrap();
    let (first, rest) = blocks.split_at(blocks.len() / 2);
    let mut state = initial_state(&meta);
    first.iter().for_each(|block| apply(&mut state, block));
    let carries = Carries::default();
    let bytes = state.export_snapshot(&carries).unwrap();
    let (mut imported, read) = DeploymentState::import_snapshot(*state.config(), &bytes).unwrap();
    assert_eq!(read, carries);
    assert_eq!(imported.hashes(), state.hashes(), "{name}: imported");
    assert_eq!(imported.export_snapshot(&carries).unwrap(), bytes);
    for block in rest {
        apply(&mut state, block);
        apply(&mut imported, block);
        assert_eq!(
            imported.hashes(),
            state.hashes(),
            "{name}: block {}",
            block.number
        );
    }
    let end = state.export_snapshot(&carries).unwrap();
    assert_eq!(imported.export_snapshot(&carries).unwrap(), end);
    assert_eq!(imported.to_rows(), state.to_rows());
    end.len()
}
