//! The wait between two tries of a reload (BACKEND_API 1.7: a reload past its grace makes the chain
//! `reload_too_long`).

use super::*;

/// Spec: BACKEND_API 1.7 (a reload keeps its chain ready for at most its grace, a configured time; past it the chain
/// is `reload_too_long`); `IndexerSource`'s own rule, which no document sets
/// (`indexer/source.rs`, `reload_backoff`: a reload that fails stays `Reloading` and is tried again with a backoff):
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
