//! The journal over every kind the book's events write (STATE.md 6.1 to 6.3): what a block records, a position reused
//! within one block, and a rollback across many blocks and kinds back to the exact state and hashes (STATE.md 9.1).

use alloy_primitives::U256;

use super::logs::*;
use super::market::listed;
use super::pool::{P1, buy};
use crate::protocol::ids::{MarketId, Pos, VersionNo};
use crate::state::test_support::last_block_kinds_for_test;
use crate::state::types::PoolStatus;

/// Spec: STATE 6.1, 6.2 (each entity's first change in the block is recorded once, in order: the settings (kind 1),
/// the two tokens (3), the market (4), its version (5))
#[test]
fn a_listing_block_records_each_entity_once() {
    let chain = listed();
    assert_eq!(last_block_kinds_for_test(&chain.state), vec![1, 3, 3, 4, 5]);
}

/// Spec: STATE 6.1 (a position reused within a block records one change: its record before the block); 6.3
#[test]
fn a_position_reused_in_a_block_records_one_change() {
    let mut chain = listed();
    let ask = |amount| Word::new(P1, false, amount, 1).word();
    chain.ok(&[vec![placed(alice(), ask(2_000_000))]]);
    chain.ok(&[vec![cancelled(alice(), ask(2_000_000))]]);
    let before = chain
        .state
        .book()
        .position((MarketId(1), VersionNo(1), Pos(1)))
        .cloned();
    chain.ok(&[vec![
        placed(alice(), ask(2_000_000)),
        cancelled(alice(), ask(2_000_000)),
        placed(alice(), ask(3_000_000)),
    ]]);
    let record = chain
        .state
        .book()
        .position((MarketId(1), VersionNo(1), Pos(1)))
        .unwrap();
    assert_eq!((record.incarnation, record.status), (3, PoolStatus::Open));
    // The position (kind 7) once, then the maker's two accounts (kind 13).
    assert_eq!(last_block_kinds_for_test(&chain.state), vec![7, 13, 13]);
    chain.state.rollback_to(102).unwrap();
    let restored = chain
        .state
        .book()
        .position((MarketId(1), VersionNo(1), Pos(1)))
        .cloned();
    assert_eq!(restored, before);
    assert_eq!(
        restored.map(|r| (r.incarnation, r.status)),
        Some((1, PoolStatus::Cancelled))
    );
}

/// Spec: STATE 6.3 (a rollback restores every entity, window and the cursor, newest block first); 9.1 (and the
/// hashes, kept and recomputed)
#[test]
fn a_rollback_across_kinds_restores_the_state() {
    let mut chain = listed();
    let at_listing = (
        chain.state.book().clone(),
        chain.state.hashes(),
        chain
            .state
            .accounts()
            .map(|(k, a)| (*k, *a))
            .collect::<Vec<_>>(),
    );
    chain.ok(&[vec![
        placed(alice(), Word::new(P1, false, 2_000_000, 1).word()),
        pool_warmed(market_key(1, 1), 9, 4),
    ]]);
    chain.ok(&[vec![buy(1, 500_000)]]);
    chain.ok(&[vec![claimed(
        alice(),
        Word::new(P1, false, 500_000, 1).word(),
        U256::from(500_000u32),
    )]]);
    chain.ok(&[vec![batch_updated(
        bob(),
        batch_packed(0, 0b0001, 2, 1, 1),
        main_word(&[(0, P1, 0, 1_000_000, true)]),
        settlement_word(&[(0, 1_000_000)]),
    )]]);
    chain.ok(&[vec![
        pair_fee_floor_set(base_token(), quote_token(), 60),
        fees_collected(quote_token(), deployer(), 75),
        deposit(bob(), base_token(), 1),
        owner_proposed(bob()),
    ]]);
    assert_eq!(chain.state.recompute_hashes(), Ok(chain.state.hashes()));
    chain.state.rollback_to(100).unwrap();
    let now = (
        chain.state.book().clone(),
        chain.state.hashes(),
        chain
            .state
            .accounts()
            .map(|(k, a)| (*k, *a))
            .collect::<Vec<_>>(),
    );
    assert_eq!(now, at_listing);
    assert_eq!(chain.state.recompute_hashes(), Ok(at_listing.1));
    assert!(chain.state.levels(MarketId(1), false).next().is_none());
    assert_eq!(chain.state.owned(alice()).count(), 0);
}
