//! Amounts no contract holds, past 256 bits (EVENTS.md 1.5), where a price makes them: a flip's amount (ALGORITHMS.md
//! 7.3) with the hourly value that counts it (9.2), an hourly sum (9.2), and a batch call's split maker part (6.1).
//! TOP is the grid's top tick, 66,599,999 (d = 73: P = 999,999 × 10^30); FLOOR the lowest maker tick, 3,600,000 (d = 4:
//! P = 10^−34); LOW is 25,200,000 (d = 28: P = 10^−10). Market 1 charges 300 ppm, its makers' share 5,000 bps, its
//! minQuote 1,000,000.

use alloy_primitives::{Address, U256};
use proptest::prelude::*;
use std::collections::BTreeMap;

use super::batch::{call, key};
use super::logs::*;
use super::periphery_logs::*;
use super::placed_word;
use super::pool::P1;
use super::scenario_a::{clone, listed_with_clone, owner, step, strategy};
use crate::protocol::ids::{MarketId, Pos, Tick, TokenId, VersionNo};
use crate::protocol::take_sum::{TakeSum, take_sum};
use crate::state::formulas::flip::flip_pending;
use crate::state::formulas::hourly::owner_values;
use crate::state::test_support::set_opens_for_test;

pub(super) const TOP: u32 = 66_599_999;
const FLOOR: u32 = 3_600_000;
const LOW: u32 = 25_200_000;

/// `n × 10^exp`.
pub(super) fn e(n: u64, exp: u32) -> U256 {
    U256::from(n) * U256::from(10u8).pow(U256::from(exp))
}

/// Bob's buy of `units × 10^q` of each order at its tick, whole: its log and its sums (OLO_INDEXING 3).
fn bought(fills: Vec<u8>, records: &[(u32, u8, u32)]) -> (Ev, TakeSum) {
    let of = |(units, q, tick): &(u32, u8, u32)| (*units, *q, Tick(*tick));
    let sum = take_sum(records.iter().map(of), true, 300).unwrap();
    let take = TakeEv {
        key: market_key(1, 1),
        taker: bob(),
        buy: true,
        count: u32::try_from(records.len()).unwrap(),
        base: 0,
        quote: 0,
        fee: 0,
        fills,
    };
    (take.of([sum.base, sum.quote, sum.fee]), sum)
}

/// C's pair 1, its strategy enabled and seated: an empty bid leg reserved at `bid_tick` in position 1, and an ask of
/// `units × 10^q` at `ask_tick` in position 2, which Bob buys whole; and what he pays before the fee.
fn sold_ask(bid_tick: u32, ask_tick: u32, (units, q): (u32, u8)) -> (Chain, U256) {
    let mut chain = listed_with_clone();
    let ask = placed_word(ask_tick, false, q, e(units.into(), q.into()), 2, 1, 1);
    let pair = Pair {
        bid_pos: 1,
        ask_pos: 2,
        bid_tick,
        ask_tick,
        market: 1,
        version: 1,
    };
    let seat = delegate_added(strategy(), u64::MAX, 1, 0xFFFF, true);
    step(
        &mut chain,
        vec![
            by(strategy(), policy_set(true, 0)),
            by(clone(), seat),
            by(book(), placed(clone(), ask)),
            by(strategy(), pair_set(1, pair)),
        ],
    );
    let (take, sum) = bought(pool_fills(&[(2, q, units)]), &[(units, q, ask_tick)]);
    step(&mut chain, vec![by(book(), take)]);
    (chain, sum.quote)
}

/// The JIT order of C's sold ask, `(o, n)`.
fn jit(chain: &Chain) -> Option<(U256, U256)> {
    let ask = (MarketId(1), VersionNo(1), Pos(2));
    let now = chain.state.book().cursor().time;
    let found = flip_pending(&chain.state, ask, now).unwrap();
    found.map(|jit| (jit.open, jit.stored))
}

/// The hourly values the next block, an hour later, writes.
fn an_hour_later(chain: &mut Chain) -> Vec<(Address, U256)> {
    chain.waited += 3_600;
    chain.ok(&[]);
    let rows = chain.state.hourly();
    rows.map(|((who, _, _), value)| (*who, *value)).collect()
}

/// C's ask of 5 × 10^31 at TOP sold for 4,999,995 × 10^61 quote, its bid leg empty at LOW.
pub(super) fn sold_past_256_bits() -> Chain {
    let (chain, quote) = sold_ask(LOW, TOP, (500_000_000, 23));
    assert_eq!(quote, e(4_999_995, 61));
    chain
}

/// Spec: ALGORITHMS 7.3 (condition 4: the 4,999,995 × 10^61 quote buys a bid of 4,999,995 × 10^71 at LOW, past 256 bits,
/// which counts as 2^112 − 1, stored 519,229,685 × 10^25), 9.2 (the hour's value: the JIT order's quoteDown at LOW,
/// 519,229,685 × 10^15, the ask having nothing open)
#[test]
fn a_flip_past_256_bits_counts_as_the_most_an_order_holds() {
    let mut chain = sold_past_256_bits();
    assert_eq!(jit(&chain), Some((U256::ZERO, e(519_229_685, 25))));
    let value = e(519_229_685, 15);
    assert_eq!(an_hour_later(&mut chain), vec![(owner(), value)]);
}

/// Spec: ALGORITHMS 7.3 (condition 4: an ask of 1,000 at TOP sold for 999,999 × 10^33 quote buys a bid of n =
/// 999,999 × 10^67 at FLOOR, and its worth is compared with minQuote exactly, 1.1, n × 100,000 being past 256 bits), 9.2
/// (the hour's value: quoteDown(n, FLOOR) = 999,999 × 10^33)
#[test]
fn a_flips_worth_is_exact_at_the_grids_floor() {
    let (mut chain, quote) = sold_ask(FLOOR, TOP, (1_000, 0));
    assert_eq!(quote, e(999_999, 33));
    assert_eq!(jit(&chain), Some((U256::ZERO, e(999_999, 67))));
    assert_eq!(an_hour_later(&mut chain), vec![(owner(), quote)]);
}

/// Alice's slot of four asks of 1,000,000 at P1 (P = 1), each then given its open amount.
fn asks_of(opens: [U256; 4]) -> Chain {
    let mut chain = super::market::listed();
    let subs = [0, 1, 2, 3].map(|i| (i, P1, 0, 1_000_000, false));
    let bases = [0, 1, 2, 3].map(|i| (i, 1_000_000));
    let post = call(0, 0b1111, main_word(&subs), settlement_word(&bases));
    chain.ok(&[vec![post]]);
    set_opens_for_test(&mut chain.state, key(), opens.map(Some));
    chain
}

/// Spec: ALGORITHMS 9.2 (at P = 1 a value is the sum of the open amounts; one past 256 bits is held at 2^256 − 1,
/// EVENTS 1.5, whatever the order of its terms; one that fits is exact, up to 2^256 − 1 itself)
#[test]
fn an_hourly_sum_past_256_bits_is_held() {
    let (zero, one) = (U256::ZERO, U256::from(1u8));
    let half = one << 255;
    let cases = [
        ([U256::MAX, one, zero, one], U256::MAX),
        ([one, U256::MAX, one, zero], U256::MAX),
        ([half, zero, half, half], U256::MAX),
        ([half - one, half, zero, zero], U256::MAX),
        ([half - one, half - one, zero, zero], U256::MAX - one),
    ];
    for (opens, value) in cases {
        let chain = asks_of(opens);
        let values = owner_values(&chain.state, alice(), T0);
        assert_eq!(values, Ok(BTreeMap::from([(MarketId(1), value)])));
    }
}

/// Spec: ALGORITHMS 6.1 (asks of 1,000,000,000 and 500,000,000 at TOP, bought whole: fees of 2,999,997 × 10^35 and
/// 14,999,985 × 10^34, F = 44,999,955 × 10^34, the call's part half of it, 224,999,775 × 10^33; the split is exact, 1.1,
/// though part × fee_i is past 256 bits: half of each fee, no remainder), EVENTS 4.12 (the claim pays each its part, the
/// pot the rest)
#[test]
fn a_batch_calls_split_is_exact_at_the_grids_top() {
    let mut chain = super::market::listed();
    let subs = [
        (0, TOP, 0, 1_000_000_000, false),
        (1, TOP, 0, 500_000_000, false),
    ];
    let bases = settlement_word(&[(0, 1_000_000_000), (1, 500_000_000)]);
    chain.ok(&[vec![call(0, 0b0011, main_word(&subs), bases)]]);
    let (take, _) = bought(
        batch_fills(alice(), 3, &[(0, 0, 1_000_000_000), (1, 0, 500_000_000)]),
        &[(1_000_000_000, 0, TOP), (500_000_000, 0, TOP)],
    );
    chain.ok(&[vec![take]]);
    let out = chain.ok(&[vec![call(4, 0b0011, main_word(&[]), settlement_word(&[]))]]);
    let paid: Vec<(U256, U256)> = (out.rows.order_events.iter())
        .map(|row| (row.fee, row.maker_part))
        .collect();
    let expected = vec![
        (e(2_999_997, 35), e(14_999_985, 34)),
        (e(14_999_985, 34), e(74_999_925, 33)),
    ];
    assert_eq!(paid, expected);
    assert_eq!(chain.state.book().fee_pot(TokenId(2)), e(224_999_775, 33));
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 128, ..ProptestConfig::default() })]

    /// Spec: EVENTS 1.5 (whatever the ask, its tick and its bid leg's, the block that passes the hour applies),
    /// ALGORITHMS 7.3, 9.2 (the hour's value is the JIT order's alone, no more than the proceeds that buy it)
    #[test]
    fn an_hour_passes_whatever_the_flip(
        units in 1_000_001u32..(1 << 29),
        q in 0u8..=24,
        (bid_tick, ask_tick) in (FLOOR..TOP, 34_200_000..=TOP),
    ) {
        prop_assume!(bid_tick < ask_tick);
        let (mut chain, quote) = sold_ask(bid_tick, ask_tick, (units, q));
        let rows = an_hour_later(&mut chain);
        prop_assert!(rows.iter().all(|(who, value)| *who == owner() && *value <= quote));
        prop_assert_eq!(rows.len(), usize::from(jit(&chain).is_some()));
    }
}
