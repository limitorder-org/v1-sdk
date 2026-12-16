//! `IndexerSource::wait_for_block` against a mock indexing service over devnet-full (BACKEND_API 1.4, 4.1; IS API
//! 4.3): the thick client's `minBlock`, a wait for the followed state to reach a block, woken by the source's events.

#![cfg(test)]

#[expect(
    dead_code,
    reason = "these tests follow the mock's stream; its other faults are the indexer tests'"
)]
mod support;

use std::time::Duration;
use support::mock_indexer::{Fault, Mock, connect_with, follow};

/// The blocks.jsonl line the snapshot is taken after, and the line `/events` serves up to (exclusive).
const SNAPSHOT: usize = 300;
const EVENTS_UNTIL: usize = 400;

/// Spec: BACKEND_API 1.4 (`minBlock`: a view at or above it is answered at once): a state already at or past the block
/// gives its view without waiting
#[tokio::test]
async fn a_state_at_the_block_gives_its_view_at_once() {
    let mock = Mock::devnet(SNAPSHOT, EVENTS_UNTIL, Fault::None);
    let source = follow(mock.clone()).await;
    let (last, last_hash, _) = mock.last();
    let view = source
        .wait_for_block(last, Duration::ZERO)
        .await
        .unwrap()
        .unwrap();
    assert_eq!((view.block, view.hash), (last, last_hash));
    let earlier = source
        .wait_for_block(last - 10, Duration::ZERO)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(earlier.block, last);
    source.shutdown().await;
}

/// Spec: BACKEND_API 1.4 (`minBlock`), 4.1 (a client reads at or above the block its transaction landed in); IS API 4.3
/// (a stream silent past its idle limit is opened again and resumes after the last applied block): a state below the
/// block is waited for until a later stream brings it there
#[tokio::test]
async fn a_state_below_the_block_is_waited_for_until_it_gets_there() {
    let mock = Mock::devnet(SNAPSHOT, EVENTS_UNTIL, Fault::None);
    // The first stream sends five blocks, then nothing: the source opens it again once it has been idle 300 ms.
    *mock.silent_after.lock().unwrap() = Some(5);
    let source = connect_with(mock.clone(), |o| {
        o.timeouts.idle = Duration::from_millis(300)
    })
    .await;
    let (last, last_hash, _) = mock.last();
    assert!(source.view().unwrap().block < last);
    let view = source
        .wait_for_block(last, Duration::from_secs(20))
        .await
        .unwrap()
        .unwrap();
    assert_eq!((view.block, view.hash), (last, last_hash));
    source.shutdown().await;
}

/// Spec: BACKEND_API 1.4 (`minBlock`: a view below it is not an answer): a state that does not reach the block within
/// the limit gives none, its view unchanged
#[tokio::test]
async fn a_state_that_does_not_reach_the_block_within_the_limit_gives_none() {
    let mock = Mock::devnet(SNAPSHOT, EVENTS_UNTIL, Fault::None);
    let source = follow(mock.clone()).await;
    let (last, _, _) = mock.last();
    let waited = source
        .wait_for_block(last + 1, Duration::from_millis(300))
        .await
        .unwrap();
    assert_eq!(waited, None);
    assert_eq!(source.view().unwrap().block, last);
    source.shutdown().await;
}
