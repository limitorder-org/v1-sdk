//! The waits between two tries of a reload and between two reloads (BACKEND_API 1.7: a reload past its grace makes the
//! chain `reload_too_long`), what each error of the service's messages asks for (IS API 4.2, 4.3), and a source whose
//! state is lost.

use super::*;

/// Spec: BACKEND_API 1.7 (a reload keeps its chain ready for at most its grace, a configured time; past it the chain
/// is `reload_too_long`); `IndexerSource`'s own rule, which no document sets
/// (`indexer/source/follow.rs`, `reload_backoff`: a reload that fails stays `Reloading` and is tried again with a backoff):
/// `reconnect × 2^n`, at most 30 s
#[test]
fn a_failed_reloads_wait_doubles_from_the_reconnect_up_to_thirty_seconds() {
    let second = Duration::from_secs(1);
    let waits: Vec<u64> = (0..7)
        .map(|n| reload_backoff(second, n).as_secs())
        .collect();
    assert_eq!(waits, vec![1, 2, 4, 8, 16, 30, 30]);
    assert_eq!(
        reload_backoff(Duration::from_millis(50), 2),
        Duration::from_millis(200)
    );
    assert_eq!(reload_backoff(second, u32::MAX), Duration::from_secs(30));
}

/// Spec: `IndexerSource`'s own rule, which no document sets (`indexer/source/follow.rs`: a reload asked for less than
/// 30 s after the one before was swapped in waits as if that one had failed; one asked for later begins at once, and the
/// waits start again)
#[tokio::test(start_paused = true)]
async fn a_reload_soon_after_another_waits_and_a_later_one_does_not() {
    let second = Duration::from_secs(1);
    let mut tries = Tries::default();
    assert_eq!(tries.first(second), Duration::ZERO);
    assert_eq!(tries.swapped_in(), Duration::ZERO);
    for wait in [1, 2, 4] {
        assert_eq!(tries.first(second), second * wait);
        tries.swapped_in();
        tokio::time::advance(second * 29).await;
    }
    tokio::time::advance(second).await;
    assert_eq!(tries.first(second), Duration::ZERO);
    // A try that fails then waits from the start again, and a reload soon after it goes on from there.
    assert_eq!(tries.again(second), second);
    tries.swapped_in();
    assert_eq!(tries.first(second), second * 2);
}

/// Spec: IS API 4.3, SYNC 7.5 step 4 (the second break in a row after the same block): a block is its number and its
/// hash, and a reload forgets the break before it
#[tokio::test]
async fn a_break_counts_with_the_one_before_it_after_the_same_block() {
    let (block, other) = ((7, B256::repeat_byte(1)), (7, B256::repeat_byte(2)));
    let mut tries = Tries::default();
    let broken: Vec<bool> = [block, other, block, block]
        .map(|at| tries.broken_again(at))
        .into();
    assert_eq!(broken, vec![false, false, false, true]);
    tries.swapped_in();
    assert!(!tries.broken_again(block));
}

/// Spec: IS API 4.2, 4.3; STATE.md 9.1: every error of what the service sent for the state asks for the snapshot, and
/// none that says only that the service was not reached, or not in time, or is not one this SDK follows
#[test]
fn only_an_error_of_what_was_sent_asks_for_the_snapshot() {
    use olobook_core::state::{AmendError, UndoError};
    let asks = [
        IndexerError::ReloadSnapshot,
        IndexerError::HashMismatch { block: 7 },
        IndexerError::Undo(UndoError::NotInJournal { block: 7 }),
        IndexerError::Amend(AmendError::NotInJournal { block: 7 }),
        IndexerError::TokenAddress {
            token_id: 1,
            address: alloy_primitives::Address::repeat_byte(1),
            held: alloy_primitives::Address::repeat_byte(2),
        },
        IndexerError::Json(String::new()),
    ];
    assert!(asks.iter().all(|e| ReloadReason::of(e).is_some()));
    let what = TimedOut::Request;
    let after = Duration::ZERO;
    let does_not = [
        IndexerError::Http(String::new()),
        IndexerError::Timeout { what, after },
        IndexerError::Protocol(""),
        IndexerError::Decompress(String::new()),
        IndexerError::Closed,
    ];
    assert!(does_not.iter().all(|e| ReloadReason::of(e).is_none()));
}

/// Spec: `IndexerSource`'s own rule, which no document sets (`indexer/source/follow.rs`, "Gives up"): once a write of the
/// state panicked, the follower ends instead of trying again, and a read says so
#[tokio::test]
async fn a_source_whose_state_is_lost_stops_following() {
    let config = olobook_core::state::DeploymentConfig {
        chain_id: 31_337,
        book: alloy_primitives::Address::repeat_byte(1),
        router: None,
        broker_factory: None,
        flip_factory: None,
    };
    let cursor = olobook_core::state::types::Cursor {
        block: 1,
        hash: B256::ZERO,
        time: 0,
        finalized_block: 1,
        finalized_hash: B256::ZERO,
    };
    let state = olobook_core::state::DeploymentState::new(config, config.book, cursor);
    let source = crate::indexer::IndexerSource::of_state_for_test(state, 1);
    let shared = Arc::clone(&source.shared);
    let panicked = std::thread::spawn(move || {
        let _held = shared.followed.write().unwrap();
        panic!("a write of the state");
    });
    assert!(panicked.join().is_err());
    let (_stop, receiver) = watch::channel(false);
    let ended = Arc::clone(&source.shared).run(receiver);
    let limit = Duration::from_secs(10);
    tokio::time::timeout(limit, ended)
        .await
        .expect("followed on");
    assert!(matches!(source.view(), Err(IndexerError::Closed)));
}
