//! APR (ALGORITHMS.md 9), worked out by hand on market 1: an owner's ask of 1,000,000 at P = 2 is worth
//! quoteDown(1,000,000, 2) = 2,000,000 quote wei an hour (9.2). The mean is here; what the divisor is beside it, the
//! value of the orders that earned the rebates, is in `floor`.

use alloy_primitives::U256;
use num_bigint::{BigInt, BigUint};
use std::collections::BTreeSet;

use super::*;
use crate::derived::fixtures::*;
use crate::protocol::ids::{MarketId, Slot, VersionNo};
use crate::state::test_support::logs::*;
use crate::state::test_support::periphery_logs::policy_set;
use crate::state::test_support::{set_hourly_for_test, set_opens_for_test};

mod floor;

fn r(num: i64, den: u64) -> Rational {
    Rational::new(BigInt::from(num), BigUint::from(den)).unwrap()
}

/// A history from the book's start block, which covers every window.
const COMPLETE: Coverage = Coverage {
    history_from_block: 100,
    history_from_time: 0,
    start_block: 100,
};

fn scope(owner: Address, markets: &[u32]) -> Scope {
    Scope {
        owner,
        markets: markets
            .iter()
            .copied()
            .map(MarketId)
            .collect::<BTreeSet<_>>(),
    }
}

/// Every fill row the chain's blocks wrote, in block order.
fn fills(chain: &Chain) -> Vec<FillRow> {
    chain
        .outputs
        .values()
        .flat_map(|out| out.rows.fills.clone())
        .collect()
}

/// The owner's APR over market 1 from the chain's fills, the history complete.
fn of_market_1(chain: &Chain, owner: Address) -> Apr {
    apr(&chain.state, &scope(owner, &[1]), &fills(chain), &COMPLETE).unwrap()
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

/// Spec: ALGORITHMS 9.1 (`APR = rebate24h × 365 / L`, `L = max(mean, Σ r_i × O_i / Σ r_i)`,
/// `mean = (Σ_h V_h + V_now) / 25`, an hour without a row is 0; floored to 8 places), 9.2 (`Σ quoteDown(open, tick)` per
/// owner and market per whole hour), 6 (per fill `floor(feeDown(f, t, feePpm) × makerBps / 10^4)`: 500,000 at P = 2 is
/// a fee of 300 and a rebate of 150)
#[test]
fn the_mean_is_the_divisor_where_it_is_more_than_what_earned_the_rebates() {
    let mut chain = listed();
    place(&mut chain, alice(), P2, false, 100_000_000, 2);
    place(&mut chain, alice(), P2, false, 1_000_000, 3);
    let placed_at = chain.state.book().cursor().time;
    let first_hour = placed_at.div_ceil(3_600) * 3_600;
    let (_, next) = chain.next();
    wait(&mut chain, first_hour + 7_200 + 1 - next);
    chain.ok(&[]);
    take(&mut chain, bob(), true, 3, 500_000, 1_000_000, 300);
    let hours = chain
        .state
        .hourly()
        .filter(|((who, _, _), _)| *who == alice())
        .count();
    assert_eq!(hours, 3);
    // Σ V_h = 3 × 202,000,000, V_now = 201,000,000: mean = 807,000,000 / 25 = 32,280,000, above the 2,000,000 the
    // order the take filled was worth before it. APR = 150 × 365 / 32,280,000.
    let found = of_market_1(&chain, alice());
    assert_eq!(found.avg_liquidity_24h, r(32_280_000, 1));
    assert_eq!(found.value_now, U256::from(201_000_000u32));
    assert_eq!(found.rebate_24h, Some(U256::from(150u8)));
    assert_eq!(found.apr, Some(r(54_750, 32_280_000)));
    assert_eq!(
        found.apr.unwrap().floor_decimal(APR_PLACES).unwrap(),
        "0.00169609"
    );
    assert_eq!(
        found.avg_liquidity_24h.floor_decimal(0).unwrap(),
        "32280000"
    );
}

/// Spec: ALGORITHMS 9.1 (no APR when `L = 0`; without a rebate `L` is the mean)
#[test]
fn no_apr_without_a_divisor() {
    let chain = three_hours();
    let nobody = of_market_1(&chain, bob());
    assert_eq!((nobody.apr, nobody.avg_liquidity_24h), (None, r(0, 1)));
    assert_eq!(nobody.rebate_24h, Some(U256::ZERO));
    // Alice's ask earned nothing: the mean of three hours and now, 8,000,000 / 25, and an APR of 0.
    let idle = of_market_1(&chain, alice());
    assert_eq!(
        (idle.apr, idle.avg_liquidity_24h),
        (Some(r(0, 1)), r(320_000, 1))
    );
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
/// 7.3 (the ask's proceeds, 2,000,000, and the bid's open, 2,000,000, buy n = 4,000,000 at P = 1); 9.1 (without a
/// rebate, here without the fill, `L` is the mean)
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
    let found = apr(&chain.state, &scope(owner(), &[1]), &[], &COMPLETE).unwrap();
    assert_eq!(found.value_now, U256::from(6_000_000u32));
    assert_eq!(found.avg_liquidity_24h, r(960_000, 1));
    // With the fill, the ask was worth 4,000,000 before the take, more than the mean: 300 × 365 / 4,000,000.
    let found = of_market_1(&chain, owner());
    assert_eq!(found.avg_liquidity_24h, r(4_000_000, 1));
    assert_eq!(found.apr, Some(r(109_500, 4_000_000)));
}

/// Spec: ALGORITHMS 9.1 (the mean of the hourly values and V_now is exact: 24 hours held at 2^256 − 1, each a row of
/// 9.2's, and V_now 1,000,000, far above the 2,000,000 that earned the rebate), 9.2
#[test]
fn a_mean_of_held_values_is_exact() {
    let mut chain = three_hours();
    take(&mut chain, bob(), true, 2, 500_000, 1_000_000, 300);
    let now = chain.state.book().cursor().time;
    let last = now / 3_600 * 3_600;
    for i in 0..24 {
        let key = (alice(), MarketId(1), last - i * 3_600);
        set_hourly_for_test(&mut chain.state, key, U256::MAX);
    }
    let found = of_market_1(&chain, alice());
    let held = BigInt::from(BigUint::from(2u8).pow(256)) - 1;
    let mean = Rational::new(held * 24 + 1_000_000, BigUint::from(25u8)).unwrap();
    assert_eq!(found.avg_liquidity_24h, mean);
    assert_eq!(found.value_now, U256::from(1_000_000u32));
    assert_eq!(found.apr, Some(r(54_750, 1).div(&mean).unwrap()));
}

/// Spec: ALGORITHMS 9.1 (V_now over the scope's markets is held at 2^256 − 1, as 9.2 holds a market's)
#[test]
fn the_value_now_of_a_scope_is_held() {
    let mut chain = listed();
    let second = market_config(2, 1, 2, 1_000);
    chain.ok(&[vec![market_listed(
        2,
        base_token(),
        quote_token(),
        second.word(),
    )]]);
    let main = |market| {
        batch_updated(
            alice(),
            batch_packed(0, 0b0001, 3, 1, market),
            main_word(&[(0, P1, 0, 1_000_000, false)]),
            settlement_word(&[(0, 1_000_000)]),
        )
    };
    chain.ok(&[vec![main(1)], vec![main(2)]]);
    // Each market's sub-order given 2^255 open, at P = 1.
    let markets = [MarketId(1), MarketId(2)];
    for market in markets {
        let key = (market, VersionNo(1), alice(), Slot(3));
        let open = [Some(U256::from(1u8) << 255), None, None, None];
        set_opens_for_test(&mut chain.state, key, open);
    }
    let value = |markets: &[u32]| {
        let scope = scope(alice(), markets);
        apr(&chain.state, &scope, &[], &COMPLETE).unwrap().value_now
    };
    assert_eq!(value(&[1]), U256::from(1u8) << 255);
    assert_eq!(value(&[1, 2]), U256::MAX);
}
