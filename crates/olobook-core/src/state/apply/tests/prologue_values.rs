//! The block prologue's values, worked by hand (EVENTS.md 8; ALGORITHMS.md 2, 8.2, 9.2). P1 is tick 34,200,000
//! (d = 38, j = 0: P = 1), P2 34,300,000 (P = 2), 34,100,000 is P = 0.9 (d = 37) and 34,199,997 is P = 0.999997.

use alloy_primitives::U256;
use num_bigint::BigUint;

use super::logs::*;
use super::market::listed;
use super::ops::{deposit, k, place, stream};
use super::pool::{P1, P2, buy};
use crate::protocol::ids::{MarketId, Pos, Tick, VersionNo};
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
        Ok(U256::from(1_000u32))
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
        Ok(U256::from(1_000u32))
    );
}
