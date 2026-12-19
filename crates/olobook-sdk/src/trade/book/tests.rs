//! A depth and the view it was read at (BACKEND_API 1.4: a response's view is the state its data was read from), while
//! a reload swaps another state in.

use olobook_conformance::{Block, blocks, initial_state, meta};
use olobook_core::state::{BlockInput, DeploymentState};

use super::*;

fn applied(state: &mut DeploymentState, block: &Block) {
    let input = BlockInput {
        number: block.number,
        hash: block.hash,
        time: block.time,
        logs: &block.logs,
        senders: &block.senders,
    };
    state.apply_block(&input).unwrap();
}

/// The view of a state followed at `generation`.
fn view_of(state: &DeploymentState, generation: u64) -> View {
    let c = state.book().cursor();
    View {
        generation,
        block: c.block,
        hash: c.hash,
        time: c.time,
    }
}

/// Spec: BACKEND_API 1.4 (a response's view, its generation included, is the state its data was read from; a reload
/// swaps a state in in one step); IS API 4.3 (a rollback, then another block at the same height); testdata devnet-full,
/// its last block 587 and that block's orphan, two states at one height told apart by their hashes. Each round starts
/// the read and the swap together at a barrier, and the swap waits for the read to hold the state's lock; every depth
/// read names the generation, block and hash of one state.
#[tokio::test(flavor = "multi_thread")]
async fn a_depth_names_the_view_of_the_state_it_was_read_from() {
    const ROUNDS: usize = 200;
    const LIMIT: std::time::Duration = std::time::Duration::from_secs(1);
    let meta = meta("devnet-full").unwrap();
    let chain = blocks("devnet-full", "blocks.jsonl").unwrap();
    let orphan = blocks("devnet-full", "orphan.jsonl").unwrap();
    let (last, before) = chain.split_last().unwrap();
    let mut parent = initial_state(&meta);
    for block in before {
        applied(&mut parent, block);
    }
    let mut canonical = parent.clone();
    applied(&mut canonical, last);
    let mut forked = parent;
    applied(&mut forked, &orphan[0]);
    let states = [(canonical, 1), (forked, 2)];
    let views = states.each_ref().map(|(state, g)| view_of(state, *g));
    assert_eq!(
        (views[0].block, views[1].block, views[0].hash, views[1].hash),
        (587, 587, last.hash, orphan[0].hash)
    );
    let markets: Vec<MarketId> = states[0].0.book().markets().map(|(id, _)| *id).collect();
    let [(first, _), mut other] = states;
    let source = IndexerSource::of_state_for_test(first, 1);
    let book = OrderBook::subscribe(Arc::new(source), markets, 1);
    let barrier = std::sync::Barrier::new(2);
    let mixed: Vec<(usize, View)> = std::thread::scope(|s| {
        s.spawn(|| {
            for _ in 0..ROUNDS {
                barrier.wait();
                book.source.swap_during_a_read_for_test(&mut other, LIMIT);
            }
        });
        let reader = s.spawn(|| {
            (0..ROUNDS)
                .filter_map(|round| {
                    barrier.wait();
                    let view = book.current().unwrap().view;
                    (!views.contains(&view)).then_some((round, view))
                })
                .collect()
        });
        reader.join().unwrap()
    });
    assert!(
        mixed.is_empty(),
        "{} of {ROUNDS} mixed: {mixed:?}",
        mixed.len()
    );
}
