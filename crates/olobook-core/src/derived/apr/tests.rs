//! APR (ALGORITHMS.md 9), worked out by hand on market 1: an owner's ask of 1,000,000 at P = 2 is worth
//! quoteDown(1,000,000, 2) = 2,000,000 quote wei an hour (9.2).

use alloy_primitives::U256;
use num_bigint::{BigInt, BigUint};

use super::*;
use crate::derived::fixtures::*;
use crate::protocol::ids::MarketId;
use crate::state::test_support::logs::*;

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
