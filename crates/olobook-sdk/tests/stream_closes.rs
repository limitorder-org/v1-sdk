//! How `IndexerSource` opens its stream again after each close (IS API 4.3; SYNC.md 1, 7.6), against a mock indexing
//! service over devnet-full on a paused clock, so a wait is told from none by what happens while the clock stands
//! still: a close 1012 resumes at once after the last applied block, once per close; a resume that then fails, a 1012
//! on a connection begun less than `reconnect` before, and a close 1013 wait `reconnect`; a close 4410 loads the
//! snapshot again. And a source stopped during such a wait ends at once.

#![cfg(test)]

#[expect(
    dead_code,
    reason = "these tests close the mock's streams themselves; its scripted faults are the indexer tests'"
)]
mod support;

use olobook_sdk::indexer::{IndexerSource, Timeouts, View};
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};
use support::mock_indexer::{Fault, Mock, follow_with};

/// The blocks.jsonl line the snapshot is taken after, and the line `/events` serves up to (exclusive).
const SNAPSHOT: usize = 300;
const EVENTS_UNTIL: usize = 400;

/// The source's wait before it opens the stream again, `IndexerOptions::new`'s.
const RECONNECT: Duration = Duration::from_secs(1);

/// The clock's step that tells a wait passed from one not yet: timers fire on whole milliseconds.
const TICK: Duration = Duration::from_millis(1);

/// A source that has followed the mock to its last block, and its view there; then the clock is paused.
async fn following(mock: &Arc<Mock>) -> (IndexerSource, View) {
    let source = follow_with(mock.clone(), |o| o.reconnect = RECONNECT).await;
    tokio::time::pause();
    let view = source.view().unwrap();
    (source, view)
}

/// The longest real time a test waits for the source and the mock: well past what a loaded machine needs.
const PATIENCE: Duration = Duration::from_secs(30);

// These tests pause tokio's clock while the source and the mock talk over real sockets. A runtime with nothing to run
// parks, and a paused clock then jumps to the next timer even though a socket's bytes are still on their way: the
// source's waits and limits would pass at once. So with the clock paused a test never awaits the source: it yields in a
// loop, which keeps the runtime from parking and still lets every task and socket go on, and only advances the clock
// itself.

/// Runs every task, the clock standing still, until `done`; fails after `PATIENCE` of real time.
async fn until(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + PATIENCE;
    while !done() {
        assert!(
            Instant::now() < deadline,
            "{what}: not within {PATIENCE:?} of real time"
        );
        tokio::task::yield_now().await;
    }
}

/// Shuts `source` down, the clock standing still; fails after `PATIENCE` of real time.
async fn shut_down(source: IndexerSource) {
    let task = tokio::spawn(source.shutdown());
    until("the source's shutdown", || task.is_finished()).await;
    task.await.unwrap();
}

/// Runs every task for 300 ms of real time, the clock standing still: what a task does before its next timer, it has
/// done.
async fn settle() {
    let end = Instant::now() + Duration::from_millis(300);
    while Instant::now() < end {
        tokio::task::yield_now().await;
    }
}

/// The stream handshakes the mock has had.
fn streams(mock: &Mock) -> u64 {
    mock.streams.load(Relaxed)
}

/// Closes every stream the mock has open with `code`.
fn close(mock: &Mock, code: u16) {
    mock.closing.send_replace(Some(code));
}

/// The stream, opened `opened` times, is opened again only once `RECONNECT` has passed: not while the clock stands
/// still, nor a tick before, but a tick after.
async fn waits_reconnect(mock: &Mock, opened: u64) {
    settle().await;
    assert_eq!(
        streams(mock),
        opened,
        "opened again, the clock standing still"
    );
    tokio::time::advance(RECONNECT - TICK).await;
    settle().await;
    assert_eq!(streams(mock), opened, "opened again before the wait passed");
    tokio::time::advance(TICK * 2).await;
    until("opened again once the wait passed", || {
        streams(mock) == opened + 1
    })
    .await;
}

/// The source still follows `at`: no snapshot read again, every stream opened after that block.
async fn still_at(source: &IndexerSource, mock: &Mock, at: View) {
    settle().await;
    assert_eq!((source.reloads(), mock.snapshots.load(Relaxed)), (0, 1));
    assert_eq!(source.view().unwrap(), at);
    let afters = mock.stream_afters.lock().unwrap().clone();
    assert!(afters[1..].iter().all(|a| *a == at.block), "{afters:?}");
}

/// Spec: IS API 4.3 (on shutdown the service closes with 1012; the client resumes with after/hash, by 4.2's rules);
/// SYNC.md 1 (writer and followers serve the same API), 7.6 (a process that stops publishes, then closes its streams
/// with 1012): the stream is opened again, the clock standing still, after the last applied block
#[tokio::test]
async fn a_close_1012_resumes_at_once_after_the_last_applied_block() {
    let mock = Mock::devnet(SNAPSHOT, EVENTS_UNTIL, Fault::None);
    let (source, at) = following(&mock).await;
    // The connection has been followed for `reconnect`.
    tokio::time::advance(RECONNECT).await;
    close(&mock, 1012);
    until("opened again, the clock standing still", || {
        streams(&mock) == 2
    })
    .await;
    still_at(&source, &mock, at).await;
    assert_eq!(streams(&mock), 2);
    shut_down(source).await;
}

/// Spec: IS API 4.3 (1012; the client resumes with after/hash), 7 (every call has a limit); SYNC.md 1, 7.6;
/// `IndexerSource`'s own rule, which no document sets (one immediate resume per close; a resume that fails falls back
/// to the wait): the resume's handshake, left unanswered, fails at `Timeouts::connect`, and the next waits `reconnect`
#[tokio::test]
async fn a_resume_after_1012_that_fails_waits_the_reconnect() {
    let mock = Mock::devnet(SNAPSHOT, EVENTS_UNTIL, Fault::None);
    let (source, at) = following(&mock).await;
    tokio::time::advance(RECONNECT).await;
    mock.hung_handshakes.store(1, Relaxed);
    close(&mock, 1012);
    until("the resume's handshake, at once", || streams(&mock) == 2).await;
    tokio::time::advance(Timeouts::default().connect + TICK).await;
    waits_reconnect(&mock, 2).await;
    still_at(&source, &mock, at).await;
    assert_eq!(streams(&mock), 3);
    shut_down(source).await;
}

/// Spec: IS API 4.3 (1012); SYNC.md 1, 7.6; `IndexerSource`'s own rule, which no document sets (one immediate resume
/// per close; a service that keeps closing with 1012 right after each resume still meets the wait): a 1012 on a
/// connection begun less than `reconnect` before waits `reconnect`, each time, and one on a connection followed for
/// `reconnect` resumes at once again
#[tokio::test]
async fn a_close_1012_right_after_each_resume_meets_the_wait() {
    let mock = Mock::devnet(SNAPSHOT, EVENTS_UNTIL, Fault::None);
    let (source, at) = following(&mock).await;
    tokio::time::advance(RECONNECT).await;
    close(&mock, 1012);
    until("the first resume, at once", || streams(&mock) == 2).await;
    for opened in [2, 3] {
        close(&mock, 1012);
        waits_reconnect(&mock, opened).await;
    }
    tokio::time::advance(RECONNECT).await;
    close(&mock, 1012);
    until(
        "a resume at once after a connection followed for reconnect",
        || streams(&mock) == 5,
    )
    .await;
    still_at(&source, &mock, at).await;
    assert_eq!(streams(&mock), 5);
    shut_down(source).await;
}

/// Spec: IS API 4.3 (flow control: a close with 1013, the client reconnects with after/hash): the wait before the
/// stream is opened again is kept, however long the connection was followed
#[tokio::test]
async fn a_close_1013_waits_the_reconnect() {
    let mock = Mock::devnet(SNAPSHOT, EVENTS_UNTIL, Fault::None);
    let (source, at) = following(&mock).await;
    tokio::time::advance(RECONNECT).await;
    close(&mock, 1013);
    waits_reconnect(&mock, 1).await;
    still_at(&source, &mock, at).await;
    assert_eq!(streams(&mock), 2);
    shut_down(source).await;
}

/// Spec: IS API 4.3 (a 410 reload_snapshot is sent as a close with code 4410: load the snapshot again), 4.1, 4.2; the
/// oracle's book hashes: a 4410 on a connection followed for `reconnect` loads the snapshot again, and the
/// source follows to the last block
#[tokio::test]
async fn a_close_4410_still_loads_the_snapshot_again() {
    let mock = Mock::devnet(SNAPSHOT, EVENTS_UNTIL, Fault::None);
    let (source, _) = following(&mock).await;
    tokio::time::advance(RECONNECT).await;
    close(&mock, 4410);
    let (last, last_hash, oracle) = mock.last();
    until("reloaded and at the last block again", || {
        let view = source.view().unwrap();
        source.reloads() == 1 && (view.block, view.hash) == (last, last_hash)
    })
    .await;
    assert_eq!(mock.snapshots.load(Relaxed), 2);
    assert_eq!(source.read(|s| s.hashes().book).unwrap(), oracle);
    shut_down(source).await;
}

/// Spec: `IndexerSource`'s own rule, which no document sets (`indexer/source/follow.rs`, "Ends"): a source shut down, or
/// dropped, while it waits, for its next stream or for the next try of a reload that failed, ends with the clock
/// standing still, before the wait is over
#[tokio::test]
async fn a_source_stopped_during_a_wait_ends_at_once() {
    for (code, dropped) in [(1013, false), (1013, true), (4410, false), (4410, true)] {
        let mock = Mock::devnet(SNAPSHOT, EVENTS_UNTIL, Fault::None);
        let (source, _) = following(&mock).await;
        // The reload's first try, which begins at once, fails.
        mock.failing.store(1, Relaxed);
        close(&mock, code);
        let tries = if code == 4410 { 2 } else { 1 };
        until("the reload's first try", || {
            mock.snapshot_arrivals.lock().unwrap().len() == tries
        })
        .await;
        settle().await;
        let events = source.subscribe();
        if dropped {
            drop(source);
        } else {
            shut_down(source).await;
        }
        // Its follower holds the last sender of its events.
        until("the follower's end", || events.is_closed()).await;
        let served = mock.snapshots.load(Relaxed);
        assert_eq!((streams(&mock), served), (1, 1), "{code}");
        tokio::time::resume();
    }
}
