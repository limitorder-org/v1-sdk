//! `IndexerSource` against a mock indexing service over devnet-full (IS API 1.7, 2.1, 4.1-4.3, 7; STATE.md 6, 9.1;
//! testdata/README.md): after every scenario that follows, the client's state is at the stream's last block, and its
//! book hash is the oracle's; a book the service does not list is refused; a service that does not answer
//! fails a request as a timeout within its limit, and the source tries again. A rollback is told with its block and
//! hash, and each block with its Transfers to and from the book (BACKEND_API 5.2, 6).

#![cfg(test)]

mod support;

use alloy_primitives::{Address, B256, address};
use olobook_sdk::error::{IndexerError, TimedOut};
use olobook_sdk::indexer::{
    IndexerClient, IndexerHead, IndexerOptions, IndexerSource, ServiceStatus, SourceEvent,
    SourceStatus, Timeouts, View,
};
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};
use support::mock_indexer::{Fault, Mock, connect_with, follow, follow_with, serve};

/// The blocks.jsonl line the snapshot is taken after, and the line `/events` serves up to (exclusive).
const SNAPSHOT: usize = 300;
const EVENTS_UNTIL: usize = 400;

/// Spec: IS API 2.1 (versions checked), 4.1 (the snapshot and its hashes), 4.2 (events pages until `next` is null), 4.3
/// (blocks applied, bookHash compared); STATE.md 9.1 (the oracle's book hash after every block)
#[tokio::test]
async fn a_source_follows_to_the_last_block() {
    let mock = Mock::devnet(SNAPSHOT, EVENTS_UNTIL, Fault::None);
    let source = follow(mock.clone()).await;
    assert_eq!(
        (
            source.reloads(),
            mock.snapshots.load(std::sync::atomic::Ordering::Relaxed)
        ),
        (0, 1)
    );
    source.shutdown().await;
}

/// Spec: IS API 4.3 ("compare bookHash"); STATE.md 9.1 (a state whose hash differs is reloaded from the snapshot)
#[tokio::test]
async fn a_wrong_hash_loads_the_snapshot_again() {
    let mock = Mock::devnet(SNAPSHOT, EVENTS_UNTIL, Fault::WrongHash);
    let source = follow(mock.clone()).await;
    assert_eq!(source.reloads(), 1);
    assert_eq!(mock.snapshots.load(std::sync::atomic::Ordering::Relaxed), 2);
    source.shutdown().await;
}

/// Spec: IS API 4.3 ("compare bookHash"); STATE.md 9.1 (a state whose hash differs is reloaded from the snapshot), 6
/// (the journal undoes a block); BACKEND_API 1.4 (during a reload, reads keep the old view); a block that fails
/// its hash is undone first (the state, and so every read, stays at the last block that passed its check); the
/// oracle's book hashes
#[tokio::test]
async fn a_block_whose_hash_fails_is_undone_and_reads_keep_the_last_good_block_through_the_reload()
{
    let mock = Mock::devnet(SNAPSHOT, EVENTS_UNTIL, Fault::WrongHash);
    let gate = std::sync::Arc::new(tokio::sync::Notify::new());
    *mock.held.lock().unwrap() = Some(gate.clone());
    let source = connect_with(mock.clone(), |_| {}).await;
    // The last block `/events` serves, blocks.jsonl's line before EVENTS_UNTIL: the client is there before the stream.
    let kept =
        &olobook_conformance::blocks("devnet-full", "blocks.jsonl").unwrap()[EVENTS_UNTIL - 1];
    let (good, good_hash) = (kept.number, kept.hash);
    let good_oracle = mock.oracle(good).unwrap();
    // The stream's first block carries a wrong book hash: the reload begins, and its snapshot is held.
    tokio::time::timeout(Duration::from_secs(30), async {
        while source.status() == SourceStatus::Following {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    // From the error on and through the reload, reads are the last block that passed, its state the oracle's.
    for _ in 0..20 {
        assert!(matches!(source.status(), SourceStatus::Reloading { .. }));
        let read = source.read_view(|s, v| (v.block, v.hash, s.hashes().book));
        assert_eq!(read.unwrap(), (good, good_hash, good_oracle));
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    // Released, the reload swaps in and the source follows to the last block, its hash the oracle's.
    gate.notify_one();
    let (last, last_hash, last_oracle) = mock.last();
    tokio::time::timeout(Duration::from_secs(30), async {
        while source.view().unwrap().block != last || source.view().unwrap().hash != last_hash {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(source.read(|s| s.hashes().book).unwrap(), last_oracle);
    assert_eq!(
        (source.reloads(), source.status()),
        (1, SourceStatus::Following)
    );
    source.shutdown().await;
}

/// Spec: STATE.md 9.1 (a state whose hash differs is reloaded); BACKEND_API 1.4, 1.5, 1.7 (during a reload builds
/// answer 503 and reads keep the old view; one past its grace makes the chain `reload_too_long`); `IndexerSource`'s own
/// rule, which no document sets (`indexer/source.rs`: a reload that fails stays `Reloading` and is tried again with a
/// backoff, the old state applying no block meanwhile); IS API 4.1 (a snapshot answered 503); the oracle's book hashes
#[tokio::test]
async fn a_failed_reload_is_tried_again_with_a_growing_wait_and_the_old_state_follows_nothing() {
    let mock = Mock::devnet(SNAPSHOT, EVENTS_UNTIL, Fault::WrongHash);
    let gate = std::sync::Arc::new(tokio::sync::Notify::new());
    *mock.held.lock().unwrap() = Some(gate.clone());
    let reconnect = Duration::from_millis(300);
    let source = connect_with(mock.clone(), |o| o.reconnect = reconnect).await;
    let kept =
        &olobook_conformance::blocks("devnet-full", "blocks.jsonl").unwrap()[EVENTS_UNTIL - 1];
    let good = (kept.number, kept.hash, mock.oracle(kept.number).unwrap());
    tokio::time::timeout(Duration::from_secs(30), async {
        while source.status() == SourceStatus::Following {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    // The held try and the next two answer 503: three failures, then waits of 300, 600 and 1,200 ms.
    mock.failing.store(3, Relaxed);
    gate.notify_one();
    tokio::time::timeout(Duration::from_secs(30), async {
        while source.status() != SourceStatus::Following {
            // The stream would serve the next blocks; the old state applies none of them.
            let read = source.read_view(|s, v| (v.block, v.hash, s.hashes().book));
            assert_eq!(read.unwrap(), good);
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!((mock.failing.load(Relaxed), source.reloads()), (0, 1));
    // The snapshot's requests: the connect's, the held try's, then tries 2, 3 and 4. A try's gap to the next is its own
    // answer's time and the wait after it, 2 × reconnect after try 2 and 4 × reconnect after try 3: the gaps differ by
    // the waits' difference, 2 × reconnect, the answers' times cancelling. A wait that did not grow would leave them
    // equal but for those times' noise.
    let at = mock.snapshot_arrivals.lock().unwrap().clone();
    let [_, _, second, third, fourth] = at[..] else {
        panic!("five snapshot requests: {}", at.len())
    };
    let (gap2, gap3) = (third - second, fourth - third);
    assert!(
        gap2 >= reconnect * 2 && gap3 >= reconnect * 4,
        "{gap2:?} {gap3:?}"
    );
    assert!(gap3 >= gap2 + reconnect, "{gap2:?} {gap3:?}");
    // Swapped in, it follows to the last block, its hash the oracle's.
    let (last, last_hash, last_oracle) = mock.last();
    tokio::time::timeout(Duration::from_secs(30), async {
        while source.view().unwrap().block != last || source.view().unwrap().hash != last_hash {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(source.read(|s| s.hashes().book).unwrap(), last_oracle);
    source.shutdown().await;
}

/// Spec: IS API 4.3 (flow control: a close with 1013, the client reconnects with after/hash and resumes)
#[tokio::test]
async fn a_backlog_close_resumes_after_the_last_block() {
    let mock = Mock::devnet(SNAPSHOT, EVENTS_UNTIL, Fault::Close(1013, 5));
    let source = follow(mock.clone()).await;
    assert_eq!(source.reloads(), 0);
    assert!(mock.streams.load(std::sync::atomic::Ordering::Relaxed) >= 2);
    source.shutdown().await;
}

/// Spec: IS API 4.3 (a 410 reload_snapshot is sent as a close with code 4410: load the snapshot again)
#[tokio::test]
async fn a_close_4410_loads_the_snapshot_again() {
    let mock = Mock::devnet(SNAPSHOT, EVENTS_UNTIL, Fault::Close(4410, 2));
    let source = follow(mock.clone()).await;
    assert_eq!(source.reloads(), 1);
    source.shutdown().await;
}

/// Spec: IS API 4.3 (rollback: undo every block above toBlock with the journal, then expect block messages); STATE.md 6
/// (the journal); testdata/README.md (devnet-full's reorg of block 587: X as first mined, a rollback to 586, then X')
#[tokio::test]
async fn a_reorg_rolls_back_and_applies_the_new_block() {
    let mock = Mock::devnet(SNAPSHOT, EVENTS_UNTIL, Fault::Reorg);
    let source = follow(mock.clone()).await;
    assert_eq!(source.reloads(), 0);
    source.shutdown().await;
}

/// Spec: BACKEND_API 6 (a `rollback` message is `{ toBlock, toHash }`); IS API 4.3 (`rollback` `{ toBlock, toHash }`:
/// undo every block above toBlock); testdata/README.md and reorg.json (devnet-full's reorg of block 587, fork parent 586,
/// whose hash is blocks.jsonl's)
#[tokio::test]
async fn a_rollback_is_told_with_the_block_and_the_hash_it_went_back_to() {
    let mock = Mock::devnet(SNAPSHOT, EVENTS_UNTIL, Fault::Reorg);
    let source = connect_with(mock.clone(), |_| {}).await;
    let mut events = source.subscribe();
    let told = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            match events.recv().await {
                Ok(SourceEvent::Rollback { to_block, to_hash }) => return (to_block, to_hash),
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(e) => panic!("{e}"),
            }
        }
    })
    .await
    .unwrap();
    let dir = olobook_conformance::stream_dir("devnet-full");
    let reorg: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("reorg.json")).unwrap()).unwrap();
    let parent = reorg["forkParent"].as_u64().unwrap();
    let kept = olobook_conformance::blocks("devnet-full", "blocks.jsonl")
        .unwrap()
        .into_iter()
        .find(|b| b.number == parent)
        .unwrap();
    assert_eq!(told, (586, kept.hash));
    source.shutdown().await;
}

/// Spec: BACKEND_API 5.2 (the book's Transfers of an address, from the stream's logs, drop its cached wallet balance and
/// allowance at once); EVENTS 3.6 (`Transfer(from, to, value)`, topic0 0xddf252ad…, fetched by F8 `[Transfer, null,
/// book]` and F9 `[Transfer, book]`), 6 (a transaction's Transfers travel in its block message); IS API 4.3
#[tokio::test]
async fn each_streamed_blocks_transfers_to_and_from_the_book_are_given_out() {
    let mock = Mock::devnet(SNAPSHOT, EVENTS_UNTIL, Fault::None);
    let source = connect_with(mock.clone(), |_| {}).await;
    let mut events = source.subscribe();
    let (last, _, _) = mock.last();
    let mut told = Vec::new();
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            match events.recv().await {
                Ok(SourceEvent::Block { number, output, .. }) => {
                    told.extend(
                        output
                            .transfers
                            .iter()
                            .map(|t| (number, t.token, t.from, t.to)),
                    );
                    if number == last {
                        return;
                    }
                }
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(e) => panic!("{e}"),
            }
        }
    })
    .await
    .unwrap();
    // The frozen chain's Transfers into or out of the book after the lines `/events` served, read from their raw
    // topics: three topics, a word of data, the book in topic 1 or 2.
    let transfer =
        alloy_primitives::b256!("ddf252ad1be2c89b69c2b068fc378daa952ba7f163c4a11628f55a4df523b3ef");
    let book = olobook_conformance::meta("devnet-full").unwrap().book;
    let expected: Vec<(u64, Address, Address, Address)> =
        olobook_conformance::blocks("devnet-full", "blocks.jsonl")
            .unwrap()
            .into_iter()
            .skip(EVENTS_UNTIL)
            .flat_map(|b| {
                b.logs
                    .into_iter()
                    .filter(|l| {
                        l.topics.len() == 3 && l.topics[0] == transfer && l.data.len() == 32
                    })
                    .map(move |l| {
                        let (from, to) = (
                            Address::from_word(l.topics[1]),
                            Address::from_word(l.topics[2]),
                        );
                        (b.number, l.address, from, to)
                    })
                    .filter(move |(_, _, from, to)| *from == book || *to == book)
                    .collect::<Vec<_>>()
            })
            .collect();
    assert_eq!(expected.len(), 18);
    assert_eq!(told, expected);
    source.shutdown().await;
}

/// Connects to `mock` and waits until the source's head is `want`, or 10 s pass; the head then.
async fn head_reaches(
    mock: std::sync::Arc<Mock>,
    want: u64,
) -> (IndexerSource, Option<IndexerHead>) {
    let source = follow(mock).await;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while source.indexer_head().map(|h| h.synced_block) != Some(want)
        && std::time::Instant::now() < deadline
    {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let head = source.indexer_head();
    (source, head)
}

/// Spec: IS API 4.3 (a `heartbeat` carries the service's `chainHead`, `syncedBlock` and `status`); BACKEND_API 1.7
/// (readiness reads the service's head): the head is the heartbeat's values, just told and heard
#[tokio::test]
async fn a_heartbeat_gives_the_services_head_synced_block_and_status() {
    let mock = Mock::devnet(SNAPSHOT, EVENTS_UNTIL, Fault::None);
    let (last, _, _) = mock.last();
    *mock.beat_synced.lock().unwrap() = Some(last + 7);
    *mock.beat_head.lock().unwrap() = Some(last + 9);
    let (source, head) = head_reaches(mock, last + 7).await;
    let head = head.unwrap();
    assert_eq!(
        (head.status.clone(), head.chain_head, head.synced_block),
        (ServiceStatus::Live, last + 9, last + 7)
    );
    assert!(head.told_at.elapsed() < Duration::from_secs(10));
    assert_eq!(head.told_at, head.heard_at);
    source.shutdown().await;
}

/// Spec: SYNC.md 6.4 (a paused deployment's stream sends heartbeats only), IS API 4.3 (a heartbeat every 10 s without
/// another message, with `status`): a paused service's heartbeats keep the head current, its status `paused`, its head
/// and synced block as told, and each one heard anew
#[tokio::test]
async fn a_paused_services_heartbeats_keep_its_head_current() {
    let mock = Mock::devnet(SNAPSHOT, EVENTS_UNTIL, Fault::None);
    let (last, _, _) = mock.last();
    *mock.beat_status.lock().unwrap() = "paused";
    *mock.beat_head.lock().unwrap() = Some(last + 50);
    let source = follow(mock).await;
    let paused = |source: &IndexerSource| {
        source
            .indexer_head()
            .filter(|h| h.status == ServiceStatus::Paused)
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    while paused(&source).is_none() && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let first = paused(&source).unwrap();
    assert_eq!((first.chain_head, first.synced_block), (last + 50, last));
    // The mock beats every 200 ms: a later heartbeat is told again.
    tokio::time::sleep(Duration::from_millis(600)).await;
    let later = paused(&source).unwrap();
    assert!(later.told_at > first.told_at);
    assert_eq!((later.chain_head, later.synced_block), (last + 50, last));
    source.shutdown().await;
}

/// Spec: IS API 1.3 (`meta.syncedBlock`, the block every value is read at, `chainHead`, `status`), 4.2 (an `/events`
/// page's meta): with no heartbeat, the head is the pages' values, past every block the stream sends
#[tokio::test]
async fn an_events_page_gives_the_services_head_synced_block_and_status() {
    let mock = Mock::devnet(SNAPSHOT, EVENTS_UNTIL, Fault::None);
    let (last, _, _) = mock.last();
    *mock.meta_synced.lock().unwrap() = Some(last + 3);
    *mock.meta_head.lock().unwrap() = Some(last + 4);
    *mock.meta_status.lock().unwrap() = "backfill";
    *mock.beat_synced.lock().unwrap() = None;
    let (source, head) = head_reaches(mock, last + 3).await;
    let head = head.unwrap();
    assert_eq!(
        (head.status, head.chain_head, head.synced_block),
        (ServiceStatus::Backfill, last + 4, last + 3)
    );
    source.shutdown().await;
}

/// Spec: IS API 4.3 (a `block` message is an applied block the service published: it has synced at least that far;
/// it carries no head and no status), 4.2: with pages that tell an older synced block and no heartbeat, the synced
/// block is the last block streamed, and the head and status are still the page's, told before the blocks were heard
#[tokio::test]
async fn a_streamed_block_raises_the_synced_block() {
    let mock = Mock::devnet(SNAPSHOT, EVENTS_UNTIL, Fault::None);
    let (last, _, _) = mock.last();
    *mock.meta_synced.lock().unwrap() = Some(1);
    *mock.meta_head.lock().unwrap() = Some(2);
    *mock.beat_synced.lock().unwrap() = None;
    let (source, head) = head_reaches(mock, last).await;
    let head = head.unwrap();
    assert_eq!(
        (head.status.clone(), head.chain_head, head.synced_block),
        (ServiceStatus::Live, 2, last)
    );
    assert!(head.told_at < head.heard_at);
    source.shutdown().await;
}

/// Spec: BACKEND_API 1.4 (a response's view is the one its data was read at): the state and the view one read gives
/// are the same block, hash and generation
#[tokio::test]
async fn a_read_gives_the_state_with_its_own_view() {
    let mock = Mock::devnet(SNAPSHOT, EVENTS_UNTIL, Fault::None);
    let source = follow(mock.clone()).await;
    let (last, last_hash, _) = mock.last();
    let (view, cursor) = source
        .read_view(|state, view| (view, *state.book().cursor()))
        .unwrap();
    assert_eq!(
        (view.generation, view.block, view.hash, view.time),
        (mock.generation(), last, last_hash, cursor.time)
    );
    assert_eq!((cursor.block, cursor.hash), (last, last_hash));
    source.shutdown().await;
}

/// devnet-full's blocks after the snapshot's, their numbers in order (the mock serves them all).
fn served() -> Vec<u64> {
    olobook_conformance::blocks("devnet-full", "blocks.jsonl")
        .unwrap()
        .iter()
        .skip(SNAPSHOT + 1)
        .map(|b| b.number)
        .collect()
}

/// What a source does while the mock moves to generation 8 and reloads: each event but `Finalized`, until
/// `Reloaded`, and the view and status sampled every 20 ms between `Reloading` and `Reloaded`.
async fn reload_of(source: &IndexerSource) -> (Vec<SourceEvent>, Vec<(View, SourceStatus)>) {
    let mut events = source.subscribe();
    let (mut seen, mut samples) = (Vec::new(), Vec::new());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while std::time::Instant::now() < deadline {
        match tokio::time::timeout(std::time::Duration::from_millis(20), events.recv()).await {
            Ok(Ok(SourceEvent::Finalized { .. })) => {}
            Ok(Ok(event)) => {
                let done = matches!(event, SourceEvent::Reloaded { .. });
                seen.push(event);
                if done {
                    break;
                }
            }
            Ok(Err(e)) => panic!("{e}"),
            Err(_) if !seen.is_empty() => samples.push((source.view().unwrap(), source.status())),
            Err(_) => {}
        }
    }
    (seen, samples)
}

/// Spec: BACKEND_API 1.4, 1.7 (during a reload reads are answered from the old view, and the new state is switched in
/// in one step once it is within the chain's configured lag of the service), 1.5 (builds answer 503 meanwhile, so the
/// status says the reload since it began); IS API 4.3 (a new generation closes the stream with 4410: load the snapshot
/// again), 4.2 (catch up with /events pages)
#[tokio::test]
async fn a_new_generation_is_caught_up_aside_and_swapped_in_at_once() {
    let lines = SNAPSHOT + 1 + served().len();
    let mock = Mock::devnet(SNAPSHOT, lines, Fault::NewGeneration);
    let (last, last_hash, oracle) = mock.last();
    let source = connect_with(mock.clone(), |_| {}).await;
    let (seen, samples) = reload_of(&source).await;
    let reloaded = SourceEvent::Reloaded {
        generation: 8,
        block: last,
    };
    assert_eq!(
        seen,
        vec![SourceEvent::Reloading { generation: 7 }, reloaded]
    );
    assert!(!samples.is_empty(), "the reload takes a while");
    let since = match samples[0].1 {
        SourceStatus::Reloading { since } => since,
        SourceStatus::Following => panic!("reloading"),
    };
    for (view, status) in &samples {
        assert_eq!(
            (view.generation, view.block, view.hash),
            (7, last, last_hash)
        );
        assert_eq!(*status, SourceStatus::Reloading { since });
    }
    let view = source.view().unwrap();
    assert_eq!(
        (view.generation, view.block, view.hash),
        (8, last, last_hash)
    );
    assert_eq!(
        (source.status(), source.reloads()),
        (SourceStatus::Following, 1)
    );
    // The first reload's snapshot failed: the retry kept the reload's start and sent no second `Reloading`.
    assert_eq!(mock.failing.load(std::sync::atomic::Ordering::Relaxed), 0);
    assert_eq!(source.read(|s| s.hashes().book).unwrap(), oracle);
    source.shutdown().await;
}

/// Spec: BACKEND_API 1.4, 1.7 (the new state is switched in once within the chain's configured lag: pages of
/// 40 blocks, swapped in after the first page that ends within the lag, the stream after it); IS API 4.2
#[tokio::test]
async fn a_reload_is_swapped_in_once_within_the_lag() {
    let numbers = served();
    let lines = SNAPSHOT + 1 + numbers.len();
    let mock = Mock::devnet(SNAPSHOT, lines, Fault::NewGeneration);
    let (last, _, oracle) = mock.last();
    // The second page ends at numbers[79]: within the lag; the first, at numbers[39], is not.
    let lag = last - numbers[79];
    assert!(last - numbers[39] > lag);
    let source = connect_with(mock.clone(), |o| o.swap_lag = lag).await;
    let (seen, _) = reload_of(&source).await;
    let reloaded = SourceEvent::Reloaded {
        generation: 8,
        block: numbers[79],
    };
    assert_eq!(seen.last(), Some(&reloaded));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while source.view().unwrap().block != last && std::time::Instant::now() < deadline {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(source.read(|s| s.hashes().book).unwrap(), oracle);
    source.shutdown().await;
}

/// Spec: backend API 6 (`@trade` each applied block's fills, `@user` the owners it changed), 5.2 (caches cleared by the
/// book's Transfers); STATE 9.1: each `Block` event carries what applying the block produced, its book hash the
/// oracle's after that block
#[tokio::test]
async fn each_block_event_carries_what_applying_it_produced() {
    let mock = Mock::devnet(SNAPSHOT, EVENTS_UNTIL, Fault::None);
    let (last, _, _) = mock.last();
    let source = connect_with(mock.clone(), |_| {}).await;
    let mut events = source.subscribe();
    let mut outputs = Vec::new();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while outputs.last().map(|(n, _)| *n) != Some(last) && std::time::Instant::now() < deadline {
        match tokio::time::timeout(std::time::Duration::from_millis(200), events.recv()).await {
            Ok(Ok(SourceEvent::Block { number, output, .. })) => outputs.push((number, output)),
            Ok(Ok(_)) | Err(_) => {}
            Ok(Err(e)) => panic!("{e}"),
        }
    }
    assert!(!outputs.is_empty());
    assert_eq!(outputs.last().map(|(n, _)| *n), Some(last));
    for (number, output) in &outputs {
        assert_eq!(
            Some(output.hashes.book),
            mock.oracle(*number),
            "block {number}"
        );
    }
    assert!(outputs.iter().any(|(_, o)| !o.touched.is_empty()));
    source.shutdown().await;
}

/// Another book on devnet-full's chain, none of its contracts.
const OTHER_BOOK: &str = "0x00000000000000000000000000000000000000b0";

/// Spec: IS API 1.7 (`{chain}` is `{chainId}:{book}` when the service has more than one deployment on the chain), 2.1
/// (`/v1/info` lists each deployment with its chain id, book and path); BACKEND_API 1.1 (a chain may have more than one
/// book): of two books on a chain, the source follows the one asked for, listed second, at that one's path
#[tokio::test]
async fn a_source_follows_its_own_book_of_two_on_a_chain() {
    let mock = Mock::devnet(SNAPSHOT, EVENTS_UNTIL, Fault::None);
    *mock.other.lock().unwrap() = Some(OTHER_BOOK.into());
    let source = follow(mock.clone()).await;
    assert_eq!(
        source.api().path(),
        format!("{}:{}", mock.chain_id, mock.book)
    );
    assert_eq!(source.view().unwrap().generation, mock.generation());
    let book: Address = mock.book.parse().unwrap();
    assert_eq!(source.read(|s| s.config().book).unwrap(), book);
    source.shutdown().await;
}

/// Spec: IS API 1.7, 2.1 (a deployment is a chain id and a book): a book `/v1/info` does not list on the chain, or a
/// listed book asked for on another chain, is refused, no other deployment of the chain taken for it and no snapshot
/// read
#[tokio::test]
async fn a_book_the_service_does_not_list_is_refused() {
    let mock = Mock::devnet(SNAPSHOT, EVENTS_UNTIL, Fault::None);
    let base = serve(mock.clone()).await;
    let listed: Address = mock.book.parse().unwrap();
    let unlisted = address!("00000000000000000000000000000000000000c0");
    for (chain_id, book) in [(mock.chain_id, unlisted), (mock.chain_id + 1, listed)] {
        let client = IndexerClient::new(base.clone(), chain_id.to_string(), None).unwrap();
        let refused = IndexerSource::connect(client, IndexerOptions::new(chain_id, book))
            .await
            .err();
        assert!(
            matches!(
                refused,
                Some(IndexerError::NoDeployment { chain_id: c, book: b }) if (c, b) == (chain_id, book)
            ),
            "{refused:?}"
        );
    }
    assert_eq!(mock.snapshots.load(std::sync::atomic::Ordering::Relaxed), 0);
}

/// The limit the timeout tests give, and the most past it a timeout may come under load.
const LIMIT: Duration = Duration::from_millis(500);
const SLACK: Duration = Duration::from_secs(2);
/// Longer than any test waits.
const LONG: Duration = Duration::from_secs(20);

/// A listener on 127.0.0.1 that takes every connection and never answers; its base URL.
async fn unanswering() -> url::Url {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((socket, _)) = listener.accept().await {
            held.push(socket);
        }
    });
    url::Url::parse(&format!("http://{addr}")).unwrap()
}

/// A listener on 127.0.0.1 that takes no connection, its backlog filled, so that a connect to it waits: its base URL,
/// with the listener and the connections that fill it, to be kept.
async fn full_backlog() -> (url::Url, tokio::net::TcpListener, Vec<std::net::TcpStream>) {
    let socket = tokio::net::TcpSocket::new_v4().unwrap();
    socket.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let listener = socket.listen(1).unwrap();
    let addr = listener.local_addr().unwrap();
    let mut held = Vec::new();
    for _ in 0..64 {
        match std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(200)) {
            Ok(stream) => held.push(stream),
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {
                let base = url::Url::parse(&format!("http://{addr}")).unwrap();
                return (base, listener, held);
            }
            Err(e) => panic!("filling the backlog: {e}"),
        }
    }
    panic!("the backlog never filled");
}

/// `call`'s error and how long it took, `call` bounded so a test never hangs.
async fn timed<T>(
    call: impl std::future::Future<Output = Result<T, IndexerError>>,
) -> (Option<IndexerError>, Duration) {
    let started = Instant::now();
    let result = tokio::time::timeout(LONG + LONG, call)
        .await
        .expect("no answer, not even a timeout");
    (result.err(), started.elapsed())
}

/// Whether `got` is a timeout of `what` with limit `limit`, come at least `limit` and at most `SLACK` after it.
fn timed_out(got: &(Option<IndexerError>, Duration), what: TimedOut, limit: Duration) -> bool {
    let (error, elapsed) = got;
    let is = matches!(error, Some(IndexerError::Timeout { what: w, after }) if (*w, *after) == (what, limit));
    is && *elapsed >= limit && *elapsed < limit + SLACK
}

/// Spec: IS API 7 (the service ends every request at 30 s, so a request a client's own limit passes has failed), 2.1,
/// 4.1, 4.2, 5 (`/v1/info`, the snapshot, an events page, a read): each request to a service that never answers fails
/// as a request's timeout within its limit, the snapshot within its own; so does a source's connect
#[tokio::test]
async fn an_unanswered_request_fails_as_a_timeout_within_its_limit() {
    let base = unanswering().await;
    let reads = IndexerClient::new(base.clone(), "31337", None)
        .unwrap()
        .with_timeouts(Timeouts {
            request: LIMIT,
            snapshot: LONG,
            ..Timeouts::default()
        })
        .unwrap();
    let request = TimedOut::Request;
    assert!(timed_out(&timed(reads.info()).await, request, LIMIT));
    let page = reads.events(1, B256::ZERO, 7, 40);
    assert!(timed_out(&timed(page).await, request, LIMIT));
    let read = reads.read(
        "accounts/0x00000000000000000000000000000000000000aa/orders",
        &[],
        None,
    );
    assert!(timed_out(&timed(read).await, request, LIMIT));
    let snapshot = reads.with_timeouts(Timeouts {
        request: LONG,
        snapshot: LIMIT,
        ..Timeouts::default()
    });
    let got = timed(snapshot.unwrap().snapshot()).await;
    assert!(timed_out(&got, request, LIMIT), "{got:?}");
    let book = address!("00000000000000000000000000000000000000b0");
    let mut options = IndexerOptions::new(31_337, book);
    options.timeouts.request = LIMIT;
    let client = IndexerClient::new(base, "31337", None).unwrap();
    let connect = timed(IndexerSource::connect(client, options)).await;
    assert!(timed_out(&connect, request, LIMIT), "{connect:?}");
}

/// Spec: IS API 7 (every network call has a limit): a connect the service does not take fails as a connect's timeout
/// within `Timeouts::connect`, not the request's
#[tokio::test]
async fn a_connect_not_taken_fails_as_a_timeout_within_its_limit() {
    let (base, _listener, _held) = full_backlog().await;
    let client = IndexerClient::new(base, "31337", None)
        .unwrap()
        .with_timeouts(Timeouts {
            connect: LIMIT,
            request: LONG,
            ..Timeouts::default()
        })
        .unwrap();
    let got = timed(client.info()).await;
    assert!(timed_out(&got, TimedOut::Connect, LIMIT), "{got:?}");
}

/// Waits until `source` is at the mock's last block of its current generation, as the oracle's hash says.
async fn reached(source: &IndexerSource, mock: &Mock) {
    let (last, last_hash, oracle) = mock.last();
    let deadline = Instant::now() + LONG;
    loop {
        let view = source.view().unwrap();
        if (view.generation, view.block, view.hash) == (mock.generation(), last, last_hash) {
            break;
        }
        assert!(Instant::now() < deadline, "not at block {last}: {view:?}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(source.read(|s| s.hashes().book).unwrap(), oracle);
}

/// Spec: IS API 4.1 (the snapshot), 4.3 (close 4410 and a new generation: load the snapshot again), 7 (a request has a
/// limit); `IndexerSource`'s own rule (a reload is tried until it is swapped in): a reload's snapshot left unanswered
/// fails within `Timeouts::snapshot`, the reload is tried again, and the new generation is followed to its last block
#[tokio::test]
async fn an_unanswered_snapshot_times_out_and_the_reload_is_tried_again() {
    let mock = Mock::devnet(SNAPSHOT, EVENTS_UNTIL, Fault::NewGeneration);
    mock.hanging.store(1, Relaxed);
    let source = connect_with(mock.clone(), |o| o.timeouts.snapshot = SLACK).await;
    reached(&source, &mock).await;
    assert_eq!(mock.hanging.load(Relaxed), 0);
    assert_eq!(
        (
            source.reloads(),
            mock.snapshots.load(Relaxed),
            mock.failing.load(Relaxed)
        ),
        (1, 2, 0)
    );
    source.shutdown().await;
}

/// Spec: IS API 4.3 (the stream; resuming with after/hash), 7 (a call has a limit): a stream handshake left unanswered
/// fails within `Timeouts::connect`, and the stream is opened again after the last applied block, no snapshot read
/// again
#[tokio::test]
async fn an_unanswered_handshake_times_out_and_the_stream_is_opened_again() {
    let mock = Mock::devnet(SNAPSHOT, EVENTS_UNTIL, Fault::None);
    mock.hung_handshakes.store(1, Relaxed);
    let source = follow_with(mock.clone(), |o| o.timeouts.connect = SLACK).await;
    assert_eq!(mock.hung_handshakes.load(Relaxed), 0);
    assert_eq!(
        (
            mock.streams.load(Relaxed),
            source.reloads(),
            mock.snapshots.load(Relaxed)
        ),
        (2, 0, 1)
    );
    source.shutdown().await;
}

/// Spec: IS API 4.3 (a heartbeat every 10 s without another message, so a stream silent for `Timeouts::idle`, a few of
/// those, is a lost connection; the client reconnects with after/hash and resumes): a stream silent after 5 blocks,
/// its connection open, is left, and the next one resumes after the fifth, no snapshot read again
#[tokio::test]
async fn a_silent_stream_is_left_and_resumed_after_the_last_applied_block() {
    let mock = Mock::devnet(SNAPSHOT, EVENTS_UNTIL, Fault::None);
    *mock.silent_after.lock().unwrap() = Some(5);
    let source = follow_with(mock.clone(), |o| o.timeouts.idle = SLACK).await;
    assert_eq!(
        (
            mock.streams.load(Relaxed),
            source.reloads(),
            mock.snapshots.load(Relaxed)
        ),
        (2, 0, 1)
    );
    source.shutdown().await;
}

/// Spec: IS API 4.3 (a heartbeat every 10 s without another message), 7 (the service ends every request at 30 s);
/// BACKEND_API 1.7 (a reload past its grace makes the chain `reload_too_long`; the defaults take the grace as 120 s):
/// the default limits, as `Timeouts` derives them, are a source's and a client's
#[test]
fn the_default_timeouts_follow_from_the_services_limits() {
    let heartbeat = Duration::from_secs(10);
    let service = Duration::from_secs(30);
    let reload_grace = Duration::from_secs(120);
    let derived = Timeouts {
        connect: heartbeat,
        request: service + Duration::from_secs(5),
        snapshot: reload_grace / 2,
        idle: heartbeat * 3,
    };
    assert_eq!(Timeouts::default(), derived);
    let book = address!("00000000000000000000000000000000000000b0");
    assert_eq!(IndexerOptions::new(31_337, book).timeouts, derived);
    let base = url::Url::parse("http://127.0.0.1:1").unwrap();
    let client = IndexerClient::new(base, "31337", None).unwrap();
    assert_eq!(client.timeouts(), derived);
}
