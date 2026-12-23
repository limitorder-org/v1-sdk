//! The positions a clone's Flip to Make pairs keep clear of its other orders (TRANSACTIONS 3, "Position").

use proptest::collection::vec;
use proptest::prelude::*;

use super::*;
use crate::derived::fixtures::{factory, market_config, strategy};
use crate::state::test_support::periphery_logs::*;

/// Two ticks no order here crosses: an ask's and a bid's.
const HIGH: u32 = ASK + 1_000;
const LOW: u32 = BID - 1_000;

/// Version 2 of market 1 made current.
fn second_version(chain: &mut Chain) {
    let v2 = Config {
        version: 2,
        ..market_config(1, 1, 2, 100)
    };
    chain.ok(&[vec![market_config_set(1, 2, v2.word())]]);
}

/// A pair with nothing in either leg, at `bid_pos` and `ask_pos` of `(market, version)`.
fn empty_pair((market, version): (u32, u16), bid_pos: u32, ask_pos: u32) -> Pair {
    Pair {
        bid_pos,
        ask_pos,
        bid_tick: LOW,
        ask_tick: HIGH,
        market,
        version,
    }
}

/// Where a place of `maker` would go, for each of the first `seeds` seeds.
fn picks(chain: &Chain, maker: Address, seeds: u64) -> Vec<Placement> {
    let view = Overlay::new(&chain.state);
    let picker = Picker::new(&view, MarketId(1), maker).unwrap();
    (0..seeds)
        .map(|seed| picker.pick(seed, DEFAULT_PROBES, PLACE_PROBES).unwrap())
        .collect()
}

/// Asserts that the clone's picks among the warmed positions 100-103 are the ones a pair's empty leg at 102 leaves,
/// each with the probes before it: 100 with one, 101 with none, 103 with all 8.
fn clears_102(chain: &Chain) {
    let mut seen: Vec<(u32, u8)> = picks(chain, clone(), 60)
        .iter()
        .map(|at| (at.pos.0, at.probes))
        .collect();
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(seen, vec![(100, 1), (101, 0), (103, 8)]);
}

/// Spec: TRANSACTIONS 3 ("Position", "A clone's Flip to Make pairs": the build picks no position, and no probe, that a
/// live pair of the clone's strategy names in the market, its `bidPos` and its `askPos`, an empty leg's too; "The
/// probes" end before the first position so named, down to none)
#[test]
fn an_empty_legs_position_is_never_picked_nor_probed() {
    for bid_is_empty in [true, false] {
        let mut chain = hosting(50);
        chain.ok(&[vec![pool_warmed(market_key(1, 1), 100, 4)]]);
        let (bid, ask) = if bid_is_empty {
            ((LOW, U256::ZERO, 102), (HIGH, u(1_000_000), 500))
        } else {
            ((LOW, u(1_000_000), 500), (HIGH, U256::ZERO, 102))
        };
        host(&mut chain, 1, 1, bid, ask);
        clears_102(&chain);
    }
}

/// Spec: TRANSACTIONS 3 ("Position": those of a pair of an older version too, which a flip moves into the current one
/// at the same positions); OLO_INDEXING 1.4 (positions are per version)
#[test]
fn an_older_versions_pair_keeps_its_positions_clear_in_the_current_one() {
    for (bid_pos, ask_pos) in [(102, 500), (500, 102)] {
        let mut chain = hosting(50);
        let (bid, ask) = ((LOW, U256::ZERO, bid_pos), (HIGH, U256::ZERO, ask_pos));
        host(&mut chain, 1, 1, bid, ask);
        second_version(&mut chain);
        chain.ok(&[vec![pool_warmed(market_key(1, 2), 100, 4)]]);
        clears_102(&chain);
    }
}

/// The clone's pair 1 as `pair`, both legs empty.
fn hosts(chain: &mut Chain, pair: Pair) {
    chain
        .block_from(&[vec![by(strategy(), pair_set(1, pair))]])
        .unwrap();
}

/// A clone without a strategy.
fn plain() -> Address {
    Address::repeat_byte(0xc2)
}

/// Positions 100-103 of version 1 warmed, a second market of the same tokens, and beside the clone that hosts the pairs
/// one of Bob's without a strategy; then `pair`, if any.
fn warmed(pair: Option<Pair>) -> Chain {
    let mut chain = hosting(50);
    let created = vec![
        by(plain(), clone_initialized(bob())),
        by(factory(), broker_created(bob(), plain())),
    ];
    chain.block_from(&[created]).unwrap();
    let second = market_config(2, 1, 2, 50).word();
    chain.ok(&[vec![
        market_listed(2, base_token(), quote_token(), second),
        pool_warmed(market_key(1, 1), 100, 4),
    ]]);
    if let Some(pair) = pair {
        hosts(&mut chain, pair);
    }
    chain
}

/// Spec: TRANSACTIONS 3 ("Position": a live pair's positions, in the market)
#[test]
fn a_cancelled_pairs_positions_and_another_markets_are_free() {
    let free = picks(&warmed(None), clone(), 60);
    assert!(free.iter().any(|at| at.pos == Pos(102)));
    let pair = empty_pair((1, 1), 102, 103);
    let mut chain = warmed(Some(pair));
    assert_ne!(picks(&chain, clone(), 60), free);
    let cancel = by(strategy(), pair_cancelled(1, pair));
    chain.block_from(&[vec![cancel]]).unwrap();
    assert_eq!(picks(&chain, clone(), 60), free);
    let elsewhere = warmed(Some(empty_pair((2, 1), 102, 103)));
    assert_eq!(picks(&elsewhere, clone(), 60), free);
}

/// Spec: TRANSACTIONS 3 ("Position": the rule is for a maker that is a Broker clone with a FlipStrategy, and for that
/// strategy's pairs); OLO_INDEXING 6 ("Picking a position")
#[test]
fn every_other_makers_picks_are_the_same_with_and_without_the_pairs() {
    let without = warmed(None);
    let with = warmed(Some(empty_pair((1, 1), 101, 102)));
    for maker in [owner(), bob(), plain()] {
        assert_eq!(picks(&with, maker, 60), picks(&without, maker, 60));
    }
    assert_ne!(picks(&with, clone(), 60), picks(&without, clone(), 60));
    // A strategy without a pair changes nothing: the clone picks as the wallets do, seed for seed.
    assert_eq!(picks(&without, clone(), 60), picks(&without, bob(), 60));
}

/// Spec: TRANSACTIONS 3 ("Position": no position, and no probe, that a live pair names; "The probes" end before it);
/// OLO_INDEXING 3 (the probes are "mod 2^32")
#[test]
fn a_position_never_written_and_the_probes_past_the_last_one_are_cleared_too() {
    let first_pick = |warm: Option<u32>, leg: Option<u32>| {
        let mut chain = hosting(50);
        if let Some(pos) = warm {
            chain.ok(&[vec![pool_warmed(market_key(1, 1), pos, 1)]]);
        }
        if let Some(pos) = leg {
            // Its other leg is out of reach of every probe.
            let far = pos.wrapping_add(1 << 31);
            hosts(&mut chain, empty_pair((1, 1), pos, far));
        }
        picks(&chain, clone(), 1)[0]
    };
    // With no used position the pick is a fresh one: a pair's empty leg is at it, then three past it.
    let fresh = first_pick(None, None);
    assert!(!fresh.used);
    assert_ne!(first_pick(None, Some(fresh.pos.0)).pos, fresh.pos);
    let near = first_pick(None, Some(fresh.pos.0.wrapping_add(3)));
    assert_eq!((near.pos, near.probes), (fresh.pos, 2));
    // The last position's probes go on at 0.
    let last = first_pick(Some(u32::MAX), Some(1));
    assert_eq!((last.pos, last.probes), (Pos(u32::MAX), 1));
}

/// A pair to host: whether in version 1, its legs' positions, whether each holds an order, and whether it is cancelled.
type Hosted = (bool, [u32; 2], [bool; 2], bool);

/// A pair's two positions, never the same one (BROKER_HOSTING, EVENTS 5.6), among 100-129.
fn two_of_30() -> impl Strategy<Value = [u32; 2]> {
    (0u32..30, 1u32..30).prop_map(|(bid, apart)| [100 + bid, 100 + (bid + apart) % 30])
}

/// Hosts `pairs` as numbered, the older version's before the current one, and returns the positions that the live ones
/// name. A leg holds an order only where none rests in its version, and in a pair that stays.
fn host_all(chain: &mut Chain, pairs: &[Hosted]) -> BTreeSet<u32> {
    let mut named = BTreeSet::new();
    for (version, older) in [(1u16, true), (2, false)] {
        if !older {
            second_version(chain);
        }
        let mut held = BTreeSet::new();
        for (id, (_, at, holds, cancelled)) in (1u32..)
            .zip(pairs)
            .filter(|(_, (is_older, ..))| *is_older == older)
        {
            let [bid, ask] = [0, 1].map(|leg| {
                if holds[leg] && !cancelled && held.insert(at[leg]) {
                    u(1_000_000)
                } else {
                    U256::ZERO
                }
            });
            host(chain, id, version, (LOW, bid, at[0]), (HIGH, ask, at[1]));
            if *cancelled {
                let pair = empty_pair((1, version), at[0], at[1]);
                let cancel = by(strategy(), pair_cancelled(id, pair));
                chain.block_from(&[vec![cancel]]).unwrap();
            } else {
                named.extend(at);
            }
        }
    }
    named
}

proptest! {
    /// Spec: TRANSACTIONS 3 ("Position": whatever pairs a clone's strategy has, no order of a build lands where a live
    /// one names a position, whichever of the build's positions are busy by then; the probes end only there);
    /// OLO_INDEXING 6 (a used position while one is free)
    #[test]
    fn no_order_of_a_clones_build_can_land_at_a_position_a_live_pair_names(
        pairs in vec((any::<bool>(), two_of_30(), any::<[bool; 2]>(), prop::bool::weighted(0.2)), 0..20),
        seeds in vec(any::<u64>(), 8),
        most in prop_oneof![Just(PLACE_PROBES), Just(REST_PROBES)],
        wanted in 0u8..=15,
    ) {
        let mut chain = hosting(50);
        let named = host_all(&mut chain, &pairs);
        chain.ok(&[vec![pool_warmed(market_key(1, 2), 100, 30)]]);
        let view = Overlay::new(&chain.state);
        let live = view.state().book().strategy_pairs(strategy()).count();
        prop_assert_eq!(live, pairs.iter().filter(|(.., cancelled)| !cancelled).count());
        let picker = Picker::new(&view, MarketId(1), clone()).unwrap();
        let free = (100..130).any(|pos| !named.contains(&pos));
        for seed in seeds {
            let at = picker.pick(seed, wanted, most).unwrap();
            prop_assert_eq!(at.used, free);
            prop_assert!(!view.busy(position(at.version, at.pos)));
            let window = at.pos.0..=at.pos.0.saturating_add(u32::from(at.probes));
            prop_assert!(named.range(window.clone()).next().is_none(), "{:?} of {:?}", at, named);
            // They end at the most asked for, or right before a position so named.
            let whole = at.probes == wanted.min(most);
            prop_assert!(whole || named.contains(&window.end().saturating_add(1)));
        }
    }
}
