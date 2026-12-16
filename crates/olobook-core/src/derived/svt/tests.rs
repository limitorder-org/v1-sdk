//! Saved vs taking (ALGORITHMS.md 8.3) of references the reducer kept at placement (8.2), worked out by hand on
//! market 1 (300 ppm): P099, P1, P101, P15, P2 are P = 0.99, 1, 1.01, 1.5, 2.

use alloy_primitives::U256;
use num_bigint::BigInt;

use std::collections::BTreeSet;

use super::*;
use crate::derived::coverage::Coverage;
use crate::derived::fixtures::*;
use crate::derived::rebates::Scope;
use crate::protocol::ids::{MarketId, Pos, VersionNo};
use crate::state::test_support::logs::*;

fn order(chain: &Chain, pos: u32) -> (PoolOrder, Version) {
    let record = chain
        .state
        .book()
        .position((MarketId(1), VersionNo(1), Pos(pos)))
        .unwrap()
        .clone();
    let version = chain
        .state
        .book()
        .version((MarketId(1), VersionNo(1)))
        .unwrap()
        .clone();
    (record, version)
}

fn figure(
    spread: i64,
    slippage: i64,
    fee: i64,
    through_best: bool,
    excluded: bool,
) -> SavedVsTaking {
    SavedVsTaking {
        spread: BigInt::from(spread),
        slippage: BigInt::from(slippage),
        fee: BigInt::from(fee),
        total: BigInt::from(spread + slippage + fee),
        through_best,
        excluded,
    }
}

/// Asks of 1,000,000 at P = 1 and P = 1.5, each in a block of its own, then the bids under test: a bid of 1,500,000
/// walks 1,000,000 at 1 and 500,000 at 1.5, `walk_quote` 1,750,000 (8.2), so `a = 7/6` and `b = 1`.
fn two_asks() -> Chain {
    let mut chain = listed();
    place(&mut chain, bob(), P1, false, 1_000_000, 1);
    place(&mut chain, bob(), P15, false, 1_000_000, 2);
    chain
}

/// Spec: ALGORITHMS 8.3 (bid: spread `f × (b − p)`, slippage `f × (a − b)`, fee `f × a × fee / 10^6`, each floored;
/// total of the floored parts; `throughBest` when `s < 0`, excluded when `t < 0`); 8.2 (the reference)
#[test]
fn a_bid_below_the_best_ask_saves_its_spread_and_the_walks_slippage() {
    let mut chain = two_asks();
    place(&mut chain, alice(), P099, true, 1_500_000, 3);
    let (record, version) = order(&chain, 3);
    // f = 300,000, p = 0.99: spread 300,000 × 0.01 = 3,000; slippage 300,000 × 1/6 = 50,000; fee 300,000 × 7/6 × 300
    // / 10^6 = 105. s = 0.01 ≥ 0, t > 0.
    let found = saved_vs_taking(&record, &version, U256::from(300_000u32)).unwrap();
    assert_eq!(found, Some(figure(3_000, 50_000, 105, false, false)));
}

/// Spec: ALGORITHMS 8.3 (a bid placed through the opposite best: `s < 0`; `t = s + (a − b) + a × fee / 10^6 < 0`
/// excludes it; the negative spread floors toward −∞)
#[test]
fn a_bid_through_the_best_ask_is_excluded() {
    let mut chain = two_asks();
    place(&mut chain, alice(), P2, true, 1_500_000, 3);
    let (record, version) = order(&chain, 3);
    // f = 600,001, p = 2: spread 600,001 × (1 − 2) = −600,001; slippage floor(600,001 / 6) = floor(100,000.17) =
    // 100,000; fee floor(600,001 × 7 / 20,000) = floor(210.00035) = 210. s = −1, t = −1 + 1/6 + 7/20,000 < 0.
    let found = saved_vs_taking(&record, &version, U256::from(600_001u32)).unwrap();
    assert_eq!(found, Some(figure(-600_001, 100_000, 210, true, true)));
}

/// Spec: ALGORITHMS 8.3 (ask: spread `f × (p − b)`, slippage `f × (b − a)`; an excluded order is left out of every
/// sum); 8.2 (an ask walks the bids from the highest tick down)
#[test]
fn an_ask_above_the_best_bid() {
    let mut chain = listed();
    place(&mut chain, bob(), P1, true, 1_000_000, 1);
    place(&mut chain, bob(), P099, true, 1_000_000, 2);
    // An ask of 1,500,000 at 1.01 walks 1,000,000 at 1 and 500,000 at 0.99: walk_quote 1,495,000, a = 299/300, b = 1.
    place(&mut chain, alice(), P101, false, 1_500_000, 3);
    let (record, version) = order(&chain, 3);
    // f = 100,000: spread 100,000 × 0.01 = 1,000; slippage floor(100,000 / 300) = 333; fee floor(100,000 × 299/300 ×
    // 300 / 10^6) = floor(29.9) = 29.
    let found = saved_vs_taking(&record, &version, U256::from(100_000u32)).unwrap();
    assert_eq!(found, Some(figure(1_000, 333, 29, false, false)));
    // A sum adds the parts and clears both flags (API.md 6.4); an excluded order is left out of it (8.3).
    let through = figure(-5, 2, 1, true, false);
    let excluded = figure(-7, 3, 1, true, true);
    let found = found.unwrap();
    let sum = SavedVsTaking::sum([&found, &through, &excluded]).unwrap();
    assert_eq!(sum, figure(995, 335, 30, false, false));
    assert_eq!(
        SavedVsTaking::sum([&found, &excluded]).unwrap(),
        figure(1_000, 333, 29, false, false)
    );
}

/// Spec: ALGORITHMS 8.1 (an order without a reference has no figure: here a bid placed on an empty opposite side, 8.2
/// "No level: none")
#[test]
fn no_reference_no_figure() {
    let mut chain = listed();
    place(&mut chain, alice(), P1, true, 1_000_000, 1);
    let (record, version) = order(&chain, 1);
    assert_eq!(
        saved_vs_taking(&record, &version, U256::from(1u8)).unwrap(),
        None
    );
}

/// Spec: ALGORITHMS 8.3 (each part floored toward −∞: a fractional spread; `throughBest` on `s < 0` alone, excluded on
/// `t < 0` alone)
#[test]
fn parts_floor_and_through_best_is_decided_on_the_spread_alone() {
    let mut chain = two_asks();
    place(&mut chain, alice(), P099, true, 1_500_000, 3);
    place(&mut chain, alice(), P101, true, 1_500_000, 4);
    let (record, version) = order(&chain, 3);
    // f = 300,050 at p = 0.99: spread 3,000.5 → 3,000; slippage 300,050 / 6 = 50,008.33 → 50,008; fee 300,050 × 7 /
    // 20,000 = 105.0175 → 105.
    let found = saved_vs_taking(&record, &version, U256::from(300_050u32)).unwrap();
    assert_eq!(found, Some(figure(3_000, 50_008, 105, false, false)));
    // A bid at 1.01 through the best ask 1: s = −0.01 < 0, but t = −0.01 + 1/6 + 7/20,000 > 0: through the best, not
    // excluded. f = 600,000: spread −6,000, slippage 100,000, fee 210.
    let (record, version) = order(&chain, 4);
    let found = saved_vs_taking(&record, &version, U256::from(600_000u32)).unwrap();
    assert_eq!(found, Some(figure(-6_000, 100_000, 210, true, false)));
}

/// Spec: ALGORITHMS 8.3 (the 24h card: each fill of the last 24 hours, `f` its base; excluded orders left out of every
/// sum; null unless the window is covered, 1.5); API 6.4 (`savedVsTaking24h`: sums, flags false)
#[test]
fn the_24h_card_sums_the_days_fills_of_orders_not_excluded() {
    let mut chain = two_asks();
    place(&mut chain, alice(), P099, true, 1_500_000, 3);
    place(&mut chain, alice(), P2, true, 1_500_000, 4);
    // Bob sells 300,000 into the bid at 0.99 (quote floor(297,000), fee ceil(89.1) = 90) and 100,000 into the bid at
    // 2, which is excluded (quote 200,000, fee 60).
    take(&mut chain, bob(), false, 3, 300_000, 297_000, 90);
    take(&mut chain, bob(), false, 4, 100_000, 200_000, 60);
    let fills: Vec<FillRow> = chain
        .outputs
        .values()
        .flat_map(|o| o.rows.fills.clone())
        .collect();
    let records: Vec<PoolOrder> = [3, 4].map(|pos| order(&chain, pos).0).into();
    let paired: Vec<_> = fills.iter().zip(records.iter().map(Some)).collect();
    let scope = Scope {
        owner: alice(),
        markets: BTreeSet::from([MarketId(1)]),
    };
    let complete = Coverage {
        history_from_block: 100,
        history_from_time: 0,
        start_block: 100,
    };
    // Only the bid at 0.99 counts, f = 300,000: 3,000, 50,000, 105 (as the first test of this file).
    let card = saved_vs_taking_24h(&chain.state, &scope, paired.clone(), &complete).unwrap();
    assert_eq!(card, Some(figure(3_000, 50_000, 105, false, false)));
    let imported = Coverage {
        history_from_block: 110,
        history_from_time: chain.state.book().cursor().time,
        start_block: 100,
    };
    assert_eq!(
        saved_vs_taking_24h(&chain.state, &scope, paired.clone(), &imported).unwrap(),
        None
    );
    // A fill given with another order's record is refused.
    let swapped = vec![(paired[0].0, paired[1].1)];
    assert_eq!(
        saved_vs_taking_24h(&chain.state, &scope, swapped, &complete),
        Err(DerivedError::RecordMismatch)
    );
}

/// Spec: ALGORITHMS 8.3 (the 24h card takes the fills of `(now − 86,400, now]`: a fill exactly a day old is left out),
/// 1.2
#[test]
fn the_24h_card_leaves_a_fill_a_day_old_out() {
    let mut chain = two_asks();
    place(&mut chain, alice(), P099, true, 1_500_000, 3);
    take(&mut chain, bob(), false, 3, 300_000, 297_000, 90);
    wait(&mut chain, 86_400 - 12);
    chain.ok(&[]);
    let fills: Vec<FillRow> = chain
        .outputs
        .values()
        .flat_map(|o| o.rows.fills.clone())
        .collect();
    assert_eq!(
        fills[0].block_time,
        chain.state.book().cursor().time - 86_400
    );
    let record = order(&chain, 3).0;
    let scope = Scope {
        owner: alice(),
        markets: BTreeSet::from([MarketId(1)]),
    };
    let complete = Coverage {
        history_from_block: 100,
        history_from_time: 0,
        start_block: 100,
    };
    let card = saved_vs_taking_24h(
        &chain.state,
        &scope,
        [(&fills[0], Some(&record))],
        &complete,
    )
    .unwrap();
    assert_eq!(card, Some(figure(0, 0, 0, false, false)));
}
