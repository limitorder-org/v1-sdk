//! Position picks (OLO_INDEXING 6, "Picking a position") on books built through the reducer.

use alloy_primitives::U256;

use super::*;
use crate::derived::fixtures::{clone, owner, with_clone};
use crate::engine::fixtures::*;
use crate::state::test_support::logs::*;

mod pairs;

fn u(v: u64) -> U256 {
    U256::from(v)
}

/// Spec: OLO_INDEXING 6 ("Pick one at random among the free used positions (the current version's warmed ranges from
/// PoolWarmed, or dead ones)"); 4.2 (PoolWarmed)
#[test]
fn a_pick_is_a_free_warmed_position() {
    let mut chain = market(50);
    chain.ok(&[vec![pool_warmed(market_key(1, 1), 100, 4)]]);
    rest(&mut chain, bob(), ASK, false, u(10), 100);
    rest(&mut chain, bob(), ASK, false, u(10), 101);
    rest(&mut chain, bob(), ASK, false, u(10), 102);
    let view = Overlay::new(&chain.state);
    let picker = Picker::new(&view, MarketId(1), alice()).unwrap();
    for seed in 0..20 {
        let at = picker.pick(seed, DEFAULT_PROBES, PLACE_PROBES).unwrap();
        assert_eq!(
            (at.pos, at.used, at.version),
            (Pos(103), true, (MarketId(1), crate::protocol::VersionNo(1)))
        );
    }
    // The draw is a function of the seed.
    let mut both = chain;
    both.ok(&[vec![pool_warmed(market_key(1, 1), 200, 50)]]);
    let view = Overlay::new(&both.state);
    let picker = Picker::new(&view, MarketId(1), alice()).unwrap();
    assert_eq!(picker.pick(7, 8, 15), picker.pick(7, 8, 15));
}

/// Spec: OLO_INDEXING 6 ("dead ones" are used positions; "a new version starts with none"; a place's probes at most 15)
#[test]
fn a_dead_position_is_used_and_a_fresh_one_otherwise() {
    let mut chain = market(50);
    rest(&mut chain, bob(), ASK, false, u(10), 7);
    let word = maker_word(ASK, false, u(10), 7, 1);
    chain.ok(&[vec![cancelled(bob(), word)]]);
    let view = Overlay::new(&chain.state);
    let picker = Picker::new(&view, MarketId(1), alice()).unwrap();
    let at = picker.pick(1, 20, PLACE_PROBES).unwrap();
    assert_eq!((at.pos, at.used, at.probes), (Pos(7), true, 15));
    let mut excluded = picker.clone();
    excluded.exclude.insert(Pos(7));
    let fresh = excluded.pick(1, 8, PLACE_PROBES).unwrap();
    assert!(!fresh.used);
    assert!(
        view.state()
            .book()
            .position((MarketId(1), crate::protocol::VersionNo(1), fresh.pos))
            .is_none()
    );
}

/// Spec: OLO_INDEXING 6 ("A maker that holds a live order at a position number in an older version can avoid that
/// number in the current one"); 1.4 (positions are per version)
#[test]
fn a_number_the_maker_holds_in_an_older_version_is_avoided() {
    let mut chain = market(50);
    rest(&mut chain, alice(), ASK, false, u(10), 103);
    let v2 = crate::state::test_support::logs::Config {
        version: 2,
        ..crate::derived::fixtures::market_config(1, 1, 2, 100)
    };
    chain.ok(&[vec![market_config_set(1, 2, v2.word())]]);
    chain.ok(&[vec![pool_warmed(market_key(1, 2), 100, 4)]]);
    let view = Overlay::new(&chain.state);
    let alice_picks = Picker::new(&view, MarketId(1), alice()).unwrap();
    for seed in 0..20 {
        let at = alice_picks.pick(seed, 8, 15).unwrap();
        assert_ne!(at.pos, Pos(103));
        // Probes stop before 103.
        assert!(at.pos.0 >= 103 || at.pos.0.saturating_add(u32::from(at.probes)) < 103);
    }
    let bob_picks = Picker::new(&view, MarketId(1), bob()).unwrap();
    assert!((0..40).any(|seed| bob_picks.pick(seed, 8, 15).unwrap().pos == Pos(103)));
}

/// Spec: OLO_INDEXING 6 ("A maker that holds a live order at a position number in an older version can avoid that
/// number in the current one"), 2 (a pool word's owner field: the maker's whole address, the clone's for its order),
/// 1.4 (positions are per version); EVENTS 1.4 (the clone's owner is its attribution, not its maker); the reference
/// implementation's convention (the position's owner as its Placed logged it)
#[test]
fn a_number_a_clone_holds_in_an_older_version_is_avoided_for_the_clone() {
    let mut chain = market(50);
    with_clone(&mut chain);
    rest(&mut chain, clone(), ASK, false, u(10), 103);
    let v2 = crate::state::test_support::logs::Config {
        version: 2,
        ..crate::derived::fixtures::market_config(1, 1, 2, 100)
    };
    chain.ok(&[vec![market_config_set(1, 2, v2.word())]]);
    chain.ok(&[vec![pool_warmed(market_key(1, 2), 100, 4)]]);
    let view = Overlay::new(&chain.state);
    let clone_picks = Picker::new(&view, MarketId(1), clone()).unwrap();
    for seed in 0..20 {
        let at = clone_picks.pick(seed, 8, 15).unwrap();
        assert_ne!(at.pos, Pos(103));
        assert!(at.pos.0 >= 103 || at.pos.0.saturating_add(u32::from(at.probes)) < 103);
    }
    // The owner's wallet is another maker: the clone's number is free for it.
    let owner_picks = Picker::new(&view, MarketId(1), owner()).unwrap();
    assert!((0..40).any(|seed| owner_picks.pick(seed, 8, 15).unwrap().pos == Pos(103)));
}
