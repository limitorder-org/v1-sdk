//! The block prologue's values, worked by hand (EVENTS.md 8; ALGORITHMS.md 2, 7.3, 8.2, 9.2). P1 is tick 34,200,000
//! (d = 38, j = 0: P = 1), P2 34,300,000 (P = 2), 34,100,000 is P = 0.9 (d = 37) and 34,199,997 is P = 0.999997.

use alloy_primitives::U256;
use num_bigint::BigUint;
use std::collections::BTreeMap;

use super::logs::*;
use super::market::listed;
use super::ops::{deposit, k, place, stream};
use super::pairs::{fill, hosted};
use super::periphery_logs::{by, delegate_added, policy_set};
use super::pool::{P1, P2, buy};
use super::scenario_a::{clone, owner, step, strategy};
use crate::protocol::ids::{MarketId, Pos, Tick, VersionNo};
use crate::state::formulas::hourly::owner_values;
use crate::state::formulas::price::{floor_times, mid};
use crate::state::types::{Decimal, SvtReference};

fn svt(chain: &Chain, pos: u32) -> Option<SvtReference> {
    chain
        .state
        .book()
        .position((MarketId(1), VersionNo(1), Pos(pos)))
        .unwrap()
        .svt
        .clone()
}

fn reference(best: u32, walk_base: u64, num: u64, exp: u32) -> Option<SvtReference> {
    Some(SvtReference {
        best_tick: Tick(best),
        walk_base: U256::from(walk_base),
        walk_quote: Decimal {
            num: BigUint::from(num),
            exp,
        },
    })
}

/// Spec: ALGORITHMS 8.2 (an ask walks the bids from the highest: 1,000,000 at P1 takes the whole walk, so the level at
/// P = 0.9 is not taken and does not count in exp: exp = 43 − 38 = 5, num = 1,000,000 × 100,000 × 10^0 = 10^11)
#[test]
fn exp_counts_only_the_levels_the_walk_takes() {
    let mut chain = listed();
    chain.ok(&[vec![
        placed(bob(), Word::new(P1, true, 2_000_000, 1).word()),
        placed(bob(), Word::new(34_100_000, true, 2_000_000, 2).word()),
    ]]);
    chain.ok(&[vec![placed(
        alice(),
        Word::new(P1, false, 1_000_000, 3).word(),
    )]]);
    assert_eq!(svt(&chain, 3), reference(P1, 1_000_000, 100_000_000_000, 5));
}

/// Spec: ALGORITHMS 8.2 (at most the first 300 distinct ticks: of 301 asks of 1,000,000 at P1 + i, a bid of
/// 301,000,000 walks the first 300; walk quote Σ 1,000,000 × (100,000 + i) for i < 300 = 30,044,850 × 10^6, exp 5)
#[test]
fn the_walk_stops_at_300_levels() {
    let mut chain = listed();
    let asks: Vec<Ev> = (0..301u32)
        .map(|i| placed(alice(), Word::new(P1 + i, false, 1_000_000, i + 1).word()))
        .collect();
    chain.ok(&[asks]);
    chain.ok(&[vec![placed(
        bob(),
        Word::new(P1 + 300, true, 301_000_000, 400).word(),
    )]]);
    assert_eq!(
        svt(&chain, 400),
        reference(P1, 300_000_000, 30_044_850_000_000, 5)
    );
}

/// Spec: ALGORITHMS 8.1 (an Ops PLACE has a reference, at its own sub_index), 8.2 (a bid of 2,000,000 walks 1,500,000
/// at P1 and 500,000 at P2: num 1.5 × 10^11 + 10^11, exp 5)
#[test]
fn an_ops_place_has_its_reference() {
    let mut chain = listed();
    chain.ok(&[vec![
        placed(alice(), Word::new(P1, false, 1_500_000, 1).word()),
        placed(alice(), Word::new(P2, false, 1_000_000, 2).word()),
    ]]);
    let ops_log = stream(&[k()], &[deposit(1, 7), place(0, P2, true, 2_000_000, 3)]);
    chain.ok(&[vec![ops(bob(), &ops_log)]]);
    assert_eq!(svt(&chain, 3), reference(P1, 2_000_000, 250_000_000_000, 5));
}

/// Spec: ALGORITHMS 8.1 (batch sub-orders have no reference: a post takes none and leaves a Placed of the same block
/// its own), 8.2 (a later placement walks the posted asks: they are on the book, 1.3)
#[test]
fn a_batch_post_takes_no_reference() {
    let mut chain = listed();
    let post = batch_updated(
        alice(),
        batch_packed(0, 0b0001, 3, 1, 1),
        main_word(&[(0, P1, 0, 1_000_000, false)]),
        settlement_word(&[(0, 1_000_000)]),
    );
    chain.ok(&[vec![placed(
        alice(),
        Word::new(P2, false, 1_000_000, 1).word(),
    )]]);
    chain.ok(&[vec![
        post,
        placed(bob(), Word::new(P2, true, 1_000_000, 2).word()),
    ]]);
    // From the book before the block: the ask at P2 alone.
    assert_eq!(svt(&chain, 2), reference(P2, 1_000_000, 200_000_000_000, 5));
    chain.ok(&[vec![placed(
        bob(),
        Word::new(P2, true, 1_500_000, 3).word(),
    )]]);
    // The posted ask at P1 first, then 500,000 at P2: num 10^11 + 10^11.
    assert_eq!(svt(&chain, 3), reference(P1, 1_500_000, 200_000_000_000, 5));
}

/// Spec: ALGORITHMS 9.2 (an owner's value is Σ quoteDown(open, tick) of its live orders, pool and batch: the ask of
/// 2,000,000 at P1 with 500,000 bought counts its open 1,500,000, not the unclaimed; the bid of 10,000,001 at
/// P = 0.999997 counts quoteDown = 9,999,970; the batch ask of 1,000,000 at P2 counts 2,000,000: 13,499,970), EVENTS 8
/// (every whole hour a block passes is written, each from the state before it)
#[test]
fn hourly_values_count_open_amounts() {
    let mut chain = listed();
    let post = batch_updated(
        alice(),
        batch_packed(0, 0b0001, 3, 1, 1),
        main_word(&[(0, P2, 0, 1_000_000, false)]),
        settlement_word(&[(0, 1_000_000)]),
    );
    chain.ok(&[vec![
        placed(alice(), Word::new(P1, false, 2_000_000, 1).word()),
        placed(alice(), Word::new(34_199_997, true, 10_000_001, 2).word()),
        post,
    ]]);
    chain.ok(&[vec![buy(1, 500_000)]]);
    // Block 103 at T0 + 48 + 10,000 passes the hours T0 + 2,800, + 6,400 and + 10,000.
    chain.waited = 10_000;
    chain.ok(&[]);
    let rows: Vec<_> = chain.state.hourly().map(|(k, v)| (*k, *v)).collect();
    let value = U256::from(13_499_970u32);
    let expected: Vec<_> = [2_800, 6_400, 10_000]
        .iter()
        .map(|offset| ((alice(), MarketId(1), T0 + offset), value))
        .collect();
    assert_eq!(rows, expected);
}

/// A seat's expiry from its block's time and the first whole hour after it.
type Expiry = fn(u64, u64) -> u64;

/// C's pair 1 hosted (its bid of 2,000,000 at P1 in position 1, its ask of 2,000,000 at P2 in position 2), its
/// strategy enabled with no minimum, Bob's buy of 1,000,000 of the ask; then a block with the strategy's seat on C, with
/// claim, amend and place on every market, ending at `expiry(seated, hour)`: `seated` that block's time, `hour` the
/// first whole hour after it, which the chain returns with it.
fn seated_before_an_hour(expiry: Expiry) -> (Chain, u64) {
    let mut chain = hosted();
    step(&mut chain, vec![by(strategy(), policy_set(true, 0))]);
    fill(&mut chain, (2, 1), false, 1_000_000);
    let (_, seated) = chain.next();
    let hour = (seated / 3_600 + 1) * 3_600;
    let seat = delegate_added(strategy(), expiry(seated, hour), 1, 8 | 2 | 1, true);
    step(&mut chain, vec![by(clone(), seat)]);
    (chain, hour)
}

/// Brings the chain to a block at `hour`: the blocks 12 seconds apart before it applied without logs when `empty`, or
/// their numbers skipped, as a catch-up skips a final block with no log (SYNC 6.1); the block at `hour` the same.
fn to_the_hour(chain: &mut Chain, hour: u64, empty: bool) {
    while chain.next().1 + 12 < hour {
        if empty {
            chain.ok(&[]);
        } else {
            chain.number += 1;
        }
    }
    chain.waited += hour - chain.next().1;
    chain.ok(&[]);
}

/// C's owner's hourly value of market 1 at `hour`.
fn row(chain: &Chain, hour: u64) -> Option<U256> {
    chain
        .state
        .hourly()
        .find(|(key, _)| **key == (owner(), MarketId(1), hour))
        .map(|(_, value)| *value)
}

/// Spec: ALGORITHMS 9.2 (an owner's value counts its live book orders, `quoteDown(open, tick)`, and the JIT orders of
/// its flip-pending legs, `quoteDown(n − o, t)` at the other leg's tick t: C's bid of 2,000,000 at P1 counts 2,000,000,
/// its ask of 2,000,000 at P2 with 1,000,000 bought counts its open, quoteDown(1,000,000, P2) = 2,000,000, and the
/// ask's JIT order 2,000,000 at P1: 6,000,000 for C's owner, 4,000,000 without the JIT order; for an hour `H`, 7.3's
/// "now" is `H`), 7.3 (the ask is flip-pending while the seat holds, `expiry > now`: its proceeds,
/// quoteDown(1,000,000, P2) = 2,000,000, and the bid's 2,000,000 buy n = 4,000,000 at P1 over o = 2,000,000), EVENTS 8
/// (from the state at the end of the last block before `H`)
#[test]
fn an_hours_value_judges_the_flip_pending_legs_at_the_hour() {
    // A seat ending after the last block before the hour but not after the hour, ending at the hour, and after it.
    let cases: [(Expiry, u64); 3] = [
        (|seated, _| seated + 1, 4_000_000),
        (|_, hour| hour, 4_000_000),
        (|_, hour| hour + 1, 6_000_000),
    ];
    for (expiry, value) in cases {
        let (mut chain, hour) = seated_before_an_hour(expiry);
        to_the_hour(&mut chain, hour, false);
        assert_eq!(row(&chain, hour), Some(U256::from(value)));
    }
}

/// Spec: ALGORITHMS 9.2 (each hour's value judges the flip-pending legs at that hour: a seat ending a second after the
/// first hour holds for it, 6,000,000, and not for the next, 4,000,000, as in
/// `an_hours_value_judges_the_flip_pending_legs_at_the_hour`), EVENTS 8 (a block that passes several whole hours writes
/// each from the state at the end of the block before it)
#[test]
fn a_block_past_two_hours_judges_each_at_its_own() {
    let (mut chain, hour) = seated_before_an_hour(|_, hour| hour + 1);
    to_the_hour(&mut chain, hour + 3_600, false);
    let rows = (row(&chain, hour), row(&chain, hour + 3_600));
    assert_eq!(
        rows,
        (
            Some(U256::from(6_000_000u32)),
            Some(U256::from(4_000_000u32))
        )
    );
}

/// Spec: SYNC 6.1 (a final block with no log is skipped, and what time alone drives, the hourly values among it, comes
/// out the same at the next applied block); ALGORITHMS 9.2 (an hour's value judges the flip-pending legs at the hour:
/// a seat that ends after the last block with logs before `H` and before `H` no longer holds, 4,000,000 as in
/// `an_hours_value_judges_the_flip_pending_legs_at_the_hour`), 7.3; EVENTS 8; STATE 9.1 (the full hash covers the
/// hourly values)
#[test]
fn an_hours_value_is_the_same_with_or_without_the_blocks_without_logs_before_it() {
    // The seat ends 13 seconds after its block: after the first block without logs that follows, before the hour.
    let (mut applied, hour) = seated_before_an_hour(|seated, _| seated + 13);
    let (mut skipped, _) = seated_before_an_hour(|seated, _| seated + 13);
    to_the_hour(&mut applied, hour, true);
    to_the_hour(&mut skipped, hour, false);
    assert!(applied.outputs.len() > skipped.outputs.len() + 1);
    assert_eq!(applied.number, skipped.number);
    assert_eq!(row(&applied, hour), Some(U256::from(4_000_000u32)));
    assert_eq!(row(&skipped, hour), row(&applied, hour));
    assert_eq!(applied.state.hashes(), skipped.state.hashes());
    // A read after the hour judges the legs at its own time, the hour's block's: the seat has ended.
    assert_eq!(
        owner_values(&applied.state, owner(), hour),
        Ok(BTreeMap::from([(MarketId(1), U256::from(4_000_000u32))]))
    );
}

/// Spec: ALGORITHMS 2 (one side rests: the mid is the last price, P(last_tick) = P1 of the take that emptied the
/// ask at P1, not the resting ask's P2)
#[test]
fn the_mid_falls_back_to_the_last_price() {
    let mut chain = listed();
    chain.ok(&[vec![
        placed(alice(), Word::new(P1, false, 1_000_000, 1).word()),
        placed(alice(), Word::new(P2, false, 1_000_000, 2).word()),
    ]]);
    chain.ok(&[vec![buy(1, 1_000_000)]]);
    let m = mid(&chain.state, MarketId(1)).unwrap().unwrap();
    assert_eq!(
        floor_times(U256::from(1_000u32), &m),
        Ok(Some(U256::from(1_000u32)))
    );
}

/// Spec: ALGORITHMS 2 (the resting tops leave crossing orders out: a bid at P2 that crosses the ask at P1 is no resting
/// bid, so with no take the mid is the ask's P1, not (P2 + P1) / 2), STATE 5.2
#[test]
fn a_crossing_order_is_not_a_resting_top() {
    let mut chain = listed();
    chain.ok(&[vec![placed(
        alice(),
        Word::new(P1, false, 1_000_000, 1).word(),
    )]]);
    chain.ok(&[vec![placed(
        bob(),
        Word::new(P2, true, 1_000_000, 2).word(),
    )]]);
    let bid = chain
        .state
        .book()
        .position((MarketId(1), VersionNo(1), Pos(2)))
        .unwrap();
    assert_eq!(bid.crossing, Some(true));
    let m = mid(&chain.state, MarketId(1)).unwrap().unwrap();
    assert_eq!(
        floor_times(U256::from(1_000u32), &m),
        Ok(Some(U256::from(1_000u32)))
    );
}
