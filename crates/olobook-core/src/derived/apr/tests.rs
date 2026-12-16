//! APR (ALGORITHMS.md 9), worked out by hand on market 1: an owner's ask of 1,000,000 at P = 2 is worth
//! quoteDown(1,000,000, 2) = 2,000,000 quote wei an hour (9.2).

use alloy_primitives::U256;
use num_bigint::{BigInt, BigUint};

use super::*;
use crate::derived::fixtures::*;
use crate::protocol::ids::MarketId;
use crate::state::test_support::logs::*;
use crate::state::test_support::periphery_logs::policy_set;

fn r(num: i64, den: u64) -> Rational {
    Rational::new(BigInt::from(num), BigUint::from(den)).unwrap()
}

/// The ask placed, then a block that crosses three whole hours: the prologue writes the ask's value for each.
fn three_hours() -> Chain {
    let mut chain = listed();
    place(&mut chain, alice(), P2, false, 1_000_000, 2);
    let placed_at = chain.state.book().cursor().time;
    let first_hour = placed_at.div_ceil(3_600) * 3_600;
    // The next block lands 1 second after the third whole hour following the placement.
    let (_, next) = chain.next();
    wait(&mut chain, first_hour + 7_200 + 1 - next);
    chain.ok(&[]);
    chain
}

/// Spec: ALGORITHMS 9.1 (`APR = rebate24h × 365 / mean`, `mean = (Σ_h V_h + V_now) / 25`, an hour without a row is 0;
/// floored to 8 places), 9.2 (`Σ quoteDown(open, tick)` per owner and market per whole hour)
#[test]
fn the_apr_is_a_years_rebate_over_the_mean_value() {
    let chain = three_hours();
    let hours = chain
        .state
        .hourly()
        .filter(|((who, _, _), _)| *who == alice())
        .count();
    assert_eq!(hours, 3);
    // Σ V_h = 3 × 2,000,000, V_now = 2,000,000: mean = 8,000,000 / 25 = 320,000; APR = 150 × 365 / 320,000.
    let found = apr(
        &chain.state,
        alice(),
        &[MarketId(1)],
        Some(U256::from(150u8)),
    )
    .unwrap();
    assert_eq!(found.mean, r(320_000, 1));
    assert_eq!(found.value_now, U256::from(2_000_000u32));
    assert_eq!(found.apr, Some(r(54_750, 320_000)));
    assert_eq!(
        found.apr.unwrap().floor_decimal(APR_PLACES).unwrap(),
        "0.17109375"
    );
    assert_eq!(found.mean.floor_decimal(0).unwrap(), "320000");
}

/// Spec: ALGORITHMS 9.1 (no APR when `mean = 0`, or without the 24-hour rebate: 1.5)
#[test]
fn no_apr_without_a_mean_or_a_rebate() {
    let chain = three_hours();
    let nobody = apr(&chain.state, bob(), &[MarketId(1)], Some(U256::from(150u8))).unwrap();
    assert_eq!((nobody.apr, nobody.mean), (None, r(0, 1)));
    let uncovered = apr(&chain.state, alice(), &[MarketId(1)], None).unwrap();
    assert_eq!(uncovered.apr, None);
}

/// The clone's pair 1 (its bid of 2,000,000 at P1 in position 1, its ask of 2,000,000 at P2 in position 2), its
/// strategy enabled with no minimum and seated for good with claim, amend and place on every market; Bob's buy of
/// 1,000,000 of the ask; then a block 1 second past the third whole hour after it.
fn a_pending_flip_three_hours() -> Chain {
    let policy = (policy_set(true, 0), seat(u64::MAX, 8 | 2 | 1, true));
    let mut chain = hosted_pair(listed(), policy, [(P1, 2_000_000, 1), (P2, 2_000_000, 2)]);
    take(&mut chain, bob(), true, 2, 1_000_000, 2_000_000, 600);
    let taken_at = chain.state.book().cursor().time;
    let first_hour = taken_at.div_ceil(3_600) * 3_600;
    let (_, next) = chain.next();
    wait(&mut chain, first_hour + 7_200 + 1 - next);
    chain.ok(&[]);
    chain
}

/// Spec: ALGORITHMS 9.1 (`mean = (Σ_h V_h + V_now) / 25`), 9.2 (the owner's book orders and the JIT orders of its
/// flip-pending legs: the bid's 2,000,000, the ask's open 1,000,000 at P = 2, 2,000,000, and the ask's JIT order of
/// n − o = 4,000,000 − 2,000,000 at P1, 2,000,000: 6,000,000 an hour and now; mean = 4 × 6,000,000 / 25 = 960,000),
/// 7.3 (the ask's proceeds, 2,000,000, and the bid's open, 2,000,000, buy n = 4,000,000 at P = 1)
#[test]
fn a_flip_pending_legs_jit_order_counts_in_the_mean() {
    let chain = a_pending_flip_three_hours();
    let hours: Vec<U256> = chain
        .state
        .hourly()
        .filter(|((who, _, _), _)| *who == owner())
        .map(|(_, value)| *value)
        .collect();
    assert_eq!(hours, vec![U256::from(6_000_000u32); 3]);
    let found = apr(
        &chain.state,
        owner(),
        &[MarketId(1)],
        Some(U256::from(150u8)),
    )
    .unwrap();
    assert_eq!(found.value_now, U256::from(6_000_000u32));
    assert_eq!(found.mean, r(960_000, 1));
    assert_eq!(found.apr, Some(r(54_750, 960_000)));
}
