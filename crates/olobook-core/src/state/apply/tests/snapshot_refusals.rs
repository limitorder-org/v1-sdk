//! Snapshot bytes that are no state, refused by an import (STATE.md 8.1, 8.3 step 4): `snapshot_golden`'s file with
//! one thing changed by hand.

use super::bytes::Bytes;
use super::goldens::{market_bytes, take_bytes};
use super::row_goldens::a;
use super::snapshot_golden::{BOOK, HOUR, expected};
use crate::state::error::{CanonicalError, SnapshotError};
use crate::state::{DeploymentConfig, DeploymentState};

/// `bytes` with the first `old` replaced by `new`.
fn splice(bytes: &[u8], old: &[u8], new: &[u8]) -> Vec<u8> {
    let at = bytes.windows(old.len()).position(|w| w == old).unwrap();
    [&bytes[..at], new, &bytes[at + old.len()..]].concat()
}

fn refused(bytes: &[u8]) -> SnapshotError {
    let config = DeploymentConfig::book_only(56, a(BOOK));
    DeploymentState::import_snapshot(config, bytes).unwrap_err()
}

fn stands_for_nothing(what: &'static str) -> impl Fn(&SnapshotError) -> bool {
    move |e| matches!(e, SnapshotError::Encoding(CanonicalError::NotCanonical { what: w, .. }) if *w == what)
}

fn not_ascending(e: &SnapshotError) -> bool {
    matches!(
        e,
        SnapshotError::Encoding(CanonicalError::KeysNotAscending { .. })
    )
}

/// Spec: STATE 8.3 (step 4: a market under another id, two tokens of one address, a window's takes or a version's
/// warm ranges out of order are no state), 8.1 (an hourly value of 0, a pair default with neither part set or with
/// token0 ≥ token1 stand for nothing)
#[test]
fn an_import_refuses_bytes_that_are_no_state() {
    let bytes = expected();
    let market = Bytes::new().count(1).u32(1).raw(&market_bytes()).done();
    let moved = Bytes::new().count(1).u32(2).raw(&market_bytes()).done();
    let e = refused(&splice(&bytes, &market, &moved));
    assert!(
        stands_for_nothing("a market under another market's id")(&e),
        "{e}"
    );

    let token = Bytes::new().u32(2).addr(a(0xb2)).done();
    let twin = Bytes::new().u32(2).addr(a(0xa1)).done();
    let e = refused(&splice(&bytes, &token, &twin));
    assert!(stands_for_nothing("two tokens of one address")(&e), "{e}");

    let takes = Bytes::new().count(1).raw(&take_bytes(105)).done();
    let back = Bytes::new()
        .count(2)
        .raw(&take_bytes(105))
        .raw(&take_bytes(103))
        .done();
    assert!(not_ascending(&refused(&splice(&bytes, &takes, &back))));

    let range = Bytes::new()
        .count(1)
        .u32(5)
        .u64(10)
        .ordinal(100, 4, 0)
        .done();
    let earlier = Bytes::new()
        .count(2)
        .u32(5)
        .u64(10)
        .ordinal(100, 4, 0)
        .u32(1)
        .u64(2)
        .ordinal(100, 3, 0)
        .done();
    assert!(not_ascending(&refused(&splice(&bytes, &range, &earlier))));

    let hourly = Bytes::new().u32(1).u64(HOUR).word(1_500_000).done();
    let zero = Bytes::new().u32(1).u64(HOUR).word(0).done();
    let e = refused(&splice(&bytes, &hourly, &zero));
    assert!(stands_for_nothing("an hourly value of 0")(&e), "{e}");

    let no_pairs = Bytes::new()
        .word(30_000_000_000_000_000)
        .count(0)
        .count(2)
        .done();
    let pair = |token0: u8, token1: u8, floor: u32| {
        Bytes::new()
            .word(30_000_000_000_000_000)
            .count(1)
            .addr(a(token0))
            .addr(a(token1))
            .u32(floor)
            .bool(floor > 0)
            .u32(0)
            .bool(false)
            .count(2)
            .done()
    };
    let e = refused(&splice(&bytes, &no_pairs, &pair(0xa1, 0xb2, 0)));
    assert!(
        stands_for_nothing("a pair default with neither part set")(&e),
        "{e}"
    );
    let e = refused(&splice(&bytes, &no_pairs, &pair(0xb2, 0xa1, 100)));
    assert!(
        stands_for_nothing("a pair default with token0 ≥ token1")(&e),
        "{e}"
    );
    assert!(
        DeploymentState::import_snapshot(
            DeploymentConfig::book_only(56, a(BOOK)),
            &splice(&bytes, &no_pairs, &pair(0xa1, 0xb2, 100))
        )
        .is_ok()
    );
}

/// Spec: STATE 2 (every market's base and quote are registered tokens), 8.3 (step 4: bytes whose state breaks it are
/// no state, refused in every build)
#[test]
fn an_import_refuses_a_state_that_breaks_an_invariant() {
    let bytes = expected();
    // STATE.md 2: market 1's quote a token no listing registered (id 9).
    let quote_2 = Bytes::new().word(0xabc).u32(1).u32(2).done();
    let quote_9 = Bytes::new().word(0xabc).u32(1).u32(9).done();
    let unregistered = splice(&market_bytes(), &quote_2, &quote_9);
    assert_eq!(
        refused(&splice(&bytes, &market_bytes(), &unregistered)),
        SnapshotError::Invariant {
            what: "a market's base or quote is not a registered token"
        }
    );
}
