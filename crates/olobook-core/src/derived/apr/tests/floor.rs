//! The divisor beside the mean (ALGORITHMS.md 9.1): the value, right before each take, of the owner's orders that the
//! take filled, weighted by the rebates its fills earned. On market 1 (300 ppm, a 5,000 bps share) a buy of 1,000,000
//! at P = 2 has a quote of 2,000,000 and a fee of 600, and its rebate is 300.

use super::*;
use crate::protocol::ids::Tick;

fn u(v: u64) -> U256 {
    U256::from(v)
}

/// Bob's buy of the pool records `(pos, units)` of `market`, q 0, at the take's quote and fee.
fn bought(market: u32, records: &[(u32, u32)], quote: u64, fee: u64) -> Ev {
    let records: Vec<(u32, u8, u32)> = records.iter().map(|(pos, n)| (*pos, 0, *n)).collect();
    let ev = TakeEv {
        key: market_key(market, 1),
        taker: bob(),
        buy: true,
        count: u32::try_from(records.len()).unwrap(),
        base: records.iter().map(|record| u64::from(record.2)).sum(),
        quote,
        fee,
        fills: pool_fills(&records),
    };
    ev.ev()
}

/// A block with that take alone.
fn buy(chain: &mut Chain, market: u32, records: &[(u32, u32)], quote: u64, fee: u64) {
    chain.ok(&[vec![bought(market, records, quote, fee)]]);
}

/// The same rows newest first, as a history read may give them.
fn reversed(chain: &Chain) -> Vec<FillRow> {
    let mut rows = fills(chain);
    rows.reverse();
    rows
}

/// Spec: ALGORITHMS 9.1 (`L = max(mean, Σ r_i × O_i / Σ r_i)`: an order that rested between two whole hours is in no
/// sample, so the mean is 0 and `L` its value before the take), 6 (per fill)
#[test]
fn an_order_that_no_sample_saw_is_the_divisor() {
    let mut chain = listed();
    place(&mut chain, alice(), P2, false, 1_000_000, 2);
    buy(&mut chain, 1, &[(2, 1_000_000)], 2_000_000, 600);
    let found = of_market_1(&chain, alice());
    assert_eq!(found.value_now, U256::ZERO);
    assert_eq!(found.rebate_24h, Some(u(300)));
    assert_eq!(found.avg_liquidity_24h, r(2_000_000, 1));
    // 300 × 365 / 2,000,000 = 0.05475.
    assert_eq!(found.apr, Some(r(109_500, 2_000_000)));
}

/// Spec: ALGORITHMS 9.1 (`O_i = Σ quoteDown(open, tick)` over the owner's orders that the take filled, `open` what each
/// had open before: not what was filled, not an order the take left, not another owner's)
#[test]
fn every_order_the_take_filled_counts_with_what_it_had_open() {
    let mut chain = listed();
    for (maker, pos) in [(alice(), 2), (alice(), 3), (alice(), 4), (carol(), 5)] {
        place(&mut chain, maker, P2, false, 1_000_000, pos);
    }
    let records = [(2, 1_000_000), (5, 1_000_000), (3, 500_000)];
    buy(&mut chain, 1, &records, 5_000_000, 1_500);
    // Alice's rebates 300 and 150; her two orders of the take 2,000,000 each before it, 4,000,000.
    for rows in [fills(&chain), reversed(&chain)] {
        let found = apr(&chain.state, &scope(alice(), &[1]), &rows, &COMPLETE).unwrap();
        assert_eq!(found.rebate_24h, Some(u(450)));
        assert_eq!(found.avg_liquidity_24h, r(4_000_000, 1));
        assert_eq!(found.apr, Some(r(450 * 365, 4_000_000)));
    }
}

/// Spec: ALGORITHMS 9.1 (each fill's own `O_i`, from what the order had open before that take, weighted by `r_i`: two
/// takes of one transaction are two takes)
#[test]
fn each_takes_value_is_weighted_by_its_rebates() {
    let mut chain = listed();
    place(&mut chain, alice(), P2, false, 4_000_000, 2);
    chain.ok(&[vec![
        bought(1, &[(2, 1_000_000)], 2_000_000, 600),
        bought(1, &[(2, 2_000_000)], 4_000_000, 1_200),
    ]]);
    // 300 earned on 8,000,000 and 600 on 6,000,000: (300 × 8,000,000 + 600 × 6,000,000) / 900 = 20,000,000 / 3.
    let found = of_market_1(&chain, alice());
    assert_eq!(found.avg_liquidity_24h, r(20_000_000, 3));
    assert_eq!(found.apr, Some(r(900 * 365 * 3, 20_000_000)));
    assert_eq!(found.avg_liquidity_24h.floor_decimal(0).unwrap(), "6666666");
}

/// Spec: ALGORITHMS 9.1 (a take may name one order twice: it counts once, with what it had open before its first fill
/// of the take); OI 3.1 (an order fills again when the list names it again)
#[test]
fn an_order_a_take_names_twice_counts_once() {
    let mut chain = listed();
    place(&mut chain, alice(), P2, false, 1_000_000, 2);
    buy(&mut chain, 1, &[(2, 250_000), (2, 500_000)], 1_500_000, 450);
    // Rebates 75 and 150, both on the 2,000,000 the order was worth before the take: not 2,000,000 + 1,500,000, and
    // not the 1,500,000 it was worth before its second fill.
    for rows in [fills(&chain), reversed(&chain)] {
        assert_eq!(rows.len(), 2);
        let found = apr(&chain.state, &scope(alice(), &[1]), &rows, &COMPLETE).unwrap();
        assert_eq!(found.avg_liquidity_24h, r(2_000_000, 1));
        assert_eq!(found.apr, Some(r(225 * 365, 2_000_000)));
    }
}

/// Spec: ALGORITHMS 1.3 (an owner's orders and fills are its own and its Broker clones'), 9.1 (`O_i` over the owner's
/// orders that the take filled: a clone's slot and its owner's own of the same number are two orders)
#[test]
fn a_clones_orders_are_its_owners_beside_its_own() {
    let mut chain = listed();
    with_clone(&mut chain);
    for maker in [owner(), clone()] {
        chain.ok(&[vec![batch_updated(
            maker,
            batch_packed(0, 0b0001, 3, 1, 1),
            main_word(&[(0, P1, 0, 1_000_000, false)]),
            settlement_word(&[(0, 1_000_000)]),
        )]]);
    }
    let both = TakeEv {
        key: market_key(1, 1),
        taker: bob(),
        buy: true,
        count: 2,
        base: 2_000_000,
        quote: 2_000_000,
        fee: 600,
        fills: [owner(), clone()]
            .map(|maker| batch_fills(maker, 3, &[(0, 0, 1_000_000)]))
            .concat(),
    };
    chain.ok(&[vec![both.ev()]]);
    // At P = 1: each fill's rebate 150 and each sub-order 1,000,000 before the take.
    let found = of_market_1(&chain, owner());
    assert_eq!(found.rebate_24h, Some(u(300)));
    assert_eq!(found.avg_liquidity_24h, r(2_000_000, 1));
}

/// Market 1 and market 2 of the same pair, Alice's ask in each bought whole: 1,000,000 and 3,000,000 at P = 2.
fn two_markets() -> Chain {
    let mut chain = listed();
    chain.ok(&[vec![market_listed(
        2,
        base_token(),
        quote_token(),
        market_config(2, 1, 2, 300).word(),
    )]]);
    place(&mut chain, alice(), P2, false, 1_000_000, 2);
    let second = Word {
        market: 2,
        ..Word::new(P2, false, 3_000_000, 2)
    };
    chain.ok(&[vec![placed(alice(), second.word())]]);
    buy(&mut chain, 1, &[(2, 1_000_000)], 2_000_000, 600);
    buy(&mut chain, 2, &[(2, 3_000_000)], 6_000_000, 1_800);
    chain
}

/// Spec: ALGORITHMS 9.1 (the fills of the scope's markets; a pair's `L` is reckoned from the pair's own fills and is not
/// the sum of its markets'), 1.3
#[test]
fn a_pairs_divisor_is_not_the_sum_of_its_markets() {
    let chain = two_markets();
    let of = |markets: &[u32]| {
        let scope = scope(alice(), markets);
        apr(&chain.state, &scope, &fills(&chain), &COMPLETE).unwrap()
    };
    let (one, two, pair) = (of(&[1]), of(&[2]), of(&[1, 2]));
    assert_eq!(
        (one.rebate_24h, one.avg_liquidity_24h),
        (Some(u(300)), r(2_000_000, 1))
    );
    assert_eq!(
        (two.rebate_24h, two.avg_liquidity_24h),
        (Some(u(900)), r(6_000_000, 1))
    );
    // (300 × 2,000,000 + 900 × 6,000,000) / 1,200 = 5,000,000, where the markets' add to 8,000,000.
    assert_eq!(
        (pair.rebate_24h, pair.avg_liquidity_24h),
        (Some(u(1_200)), r(5_000_000, 1))
    );
    assert_eq!(pair.apr, Some(r(1_200 * 365, 5_000_000)));
}

/// Spec: ALGORITHMS 9.1 (`i` runs over the fills `rebate24h` sums), 6 (`block_time` in the last 24 hours), 1.2
/// (`(now − 86,400, now]`), 9.2 (the hours after the first take hold 3,000,000 open at P = 2)
#[test]
fn a_fill_a_day_old_earns_no_part_of_the_divisor() {
    let mut chain = listed();
    place(&mut chain, alice(), P2, false, 4_000_000, 2);
    buy(&mut chain, 1, &[(2, 1_000_000)], 2_000_000, 600);
    wait(&mut chain, 86_400 - 12);
    buy(&mut chain, 1, &[(2, 1_000_000)], 2_000_000, 600);
    let mut rows = fills(&chain);
    let now = chain.state.book().cursor().time;
    assert_eq!(rows[0].block_time, now - 86_400);
    // The second fill alone, on 6,000,000: more than the mean, (24 × 6,000,000 + 4,000,000) / 25 = 5,920,000.
    let found = of_market_1(&chain, alice());
    assert_eq!(found.rebate_24h, Some(u(300)));
    assert_eq!(found.avg_liquidity_24h, r(6_000_000, 1));
    // A second younger, the first is in the window: 300 on 8,000,000 and 300 on 6,000,000.
    rows[0].block_time = now - 86_399;
    let found = apr(&chain.state, &scope(alice(), &[1]), &rows, &COMPLETE).unwrap();
    assert_eq!(found.rebate_24h, Some(u(600)));
    assert_eq!(found.avg_liquidity_24h, r(7_000_000, 1));
}

/// Spec: ALGORITHMS 9.1 (`L = mean` when the window is not covered; no APR without `rebate24h`), 1.5
#[test]
fn an_uncovered_window_leaves_the_mean() {
    let mut chain = listed();
    place(&mut chain, alice(), P2, false, 2_000_000, 2);
    buy(&mut chain, 1, &[(2, 1_000_000)], 2_000_000, 600);
    let from = chain.state.book().cursor().time - 86_400;
    let of = |history_from_time| {
        let coverage = Coverage {
            history_from_block: 104,
            history_from_time,
            start_block: 100,
        };
        let scope = scope(alice(), &[1]);
        apr(&chain.state, &scope, &fills(&chain), &coverage).unwrap()
    };
    // V_now = 2,000,000, the only sample: mean = 80,000; the take's order was worth 4,000,000.
    let imported = of(from + 1);
    assert_eq!(
        (
            imported.apr,
            imported.rebate_24h,
            imported.avg_liquidity_24h
        ),
        (None, None, r(80_000, 1))
    );
    assert_eq!(of(from).avg_liquidity_24h, r(4_000_000, 1));
}

/// Spec: ALGORITHMS 9.1 (without a rebate, `Σ r_i = 0`, `L` is the mean), 6 (per fill: feeDown(3,333, P2, 300) = 1 and
/// floor(1 × 0.5) = 0)
#[test]
fn fills_without_a_rebate_leave_the_mean() {
    let mut chain = listed();
    place(&mut chain, alice(), P2, false, 1_000_000, 2);
    buy(&mut chain, 1, &[(2, 3_333)], 6_666, 2);
    buy(&mut chain, 1, &[(2, 3_333)], 6_666, 2);
    // 993,334 open at P = 2: mean = 1,986,668 / 25.
    let found = of_market_1(&chain, alice());
    assert_eq!(found.rebate_24h, Some(U256::ZERO));
    assert_eq!(found.avg_liquidity_24h, r(1_986_668, 25));
    assert_eq!(found.apr, Some(r(0, 1)));
}

/// Spec: ALGORITHMS 9.1 (`O_i` is held at 2^256 − 1; `Σ r_i × O_i` and `Σ r_i` are exact, so no amount fails the read),
/// 1.1, 6 (`rebate24h` is held); EVENTS 1.5. A fill of 7 × 10^40 at tick 66,599,999, P = 999,999 × 10^30, has a quote of
/// 6,999,993 × 10^70 and a rebate of half its 300 ppm, 1,049,998,950 × 10^64.
#[test]
fn amounts_near_2_256_fail_nothing() {
    let e = |n: u64, exp: u32| u(n) * U256::from(10u8).pow(U256::from(exp));
    let (quote, part) = (e(6_999_993, 70), e(1_049_998_950, 64));
    let mut chain = listed();
    place(&mut chain, alice(), P2, false, 2_000_000, 2);
    buy(&mut chain, 1, &[(2, 100_000)], 200_000, 60);
    let large = FillRow {
        tick: Tick(66_599_999),
        units: 700_000_000,
        q: 32,
        open_after: U256::ZERO,
        ..fills(&chain).remove(0)
    };
    let of = |rows: &[FillRow]| {
        let scope = scope(alice(), &[1]);
        apr(&chain.state, &scope, rows, &COMPLETE).unwrap()
    };
    let yearly = |rebate: U256| Rational::amount(rebate).mul(&r(365, 1)).unwrap();
    // One order: its value exact, and its product with the rebate far past 256 bits.
    let one = of(std::slice::from_ref(&large));
    assert_eq!(one.avg_liquidity_24h, Rational::amount(quote));
    assert_eq!(
        one.apr,
        Some(yearly(part).div(&Rational::amount(quote)).unwrap())
    );
    // Two orders of one take, 13,999,986 × 10^70 past 2^256: held.
    let other = FillRow {
        order: RowOrder::Pool {
            pos: crate::protocol::ids::Pos(3),
        },
        sub_index: 1,
        ..large.clone()
    };
    let two = of(&[large.clone(), other]);
    assert_eq!(two.avg_liquidity_24h, Rational::amount(U256::MAX));
    assert_eq!(two.value_now, one.value_now);
    // 11,028 takes, whose rebates pass 256 bits: the day's rebate is held, the weights are not, so the divisor stays
    // each take's value.
    let many: Vec<FillRow> = (0..11_028)
        .map(|log_index| FillRow {
            log_index,
            ..large.clone()
        })
        .collect();
    let many = of(&many);
    assert_eq!(many.rebate_24h, Some(U256::MAX));
    assert_eq!(many.avg_liquidity_24h, Rational::amount(quote));
    assert_eq!(
        many.apr,
        Some(yearly(U256::MAX).div(&Rational::amount(quote)).unwrap())
    );
}

/// Ticks of the prices 14, 13, 13.2 and 12.8 quote units (6 decimals) per whole base (18): `P = 100,000 + j` times
/// 10^−16, so 14 × 10^−12 quote wei per base wei is j = 40,000 in decade 27.
const P14: u32 = 24_340_000;
const P13: u32 = 24_330_000;
const P132: u32 = 24_332_000;
const P128: u32 = 24_328_000;

/// One base token, in wei.
const WHOLE: u64 = 1_000_000_000_000_000_000;

/// A block with Alice's order of two whole base tokens at `tick`, position `pos`, stored at q 10.
fn two_tokens(chain: &mut Chain, tick: u32, is_bid: bool, pos: u32) {
    let word = Word {
        q: 10,
        ..Word::new(tick, is_bid, 2 * WHOLE, pos)
    };
    chain.ok(&[vec![placed(alice(), word.word())]]);
}

/// A block with Bob's take of `units` × 10^10 of the order at `pos`, at the book's quote and fee: the exact sum's ceil
/// for a buy and floor for a sell, and ceil of its 1,000 ppm (OI 5.6), each worked out apart.
fn take_units(chain: &mut Chain, taker_buys: bool, pos: u32, units: u32, quote: u64, fee: u64) {
    let ev = TakeEv {
        key: market_key(1, 1),
        taker: bob(),
        buy: taker_buys,
        count: 1,
        base: u64::from(units) * 10_000_000_000,
        quote,
        fee,
        fills: pool_fills(&[(pos, 10, units)]),
    };
    chain.ok(&[vec![ev.ev()]]);
}

/// The APR's figures of Alice's day: its rebate, `L` floored and the APR floored.
fn figures(chain: &Chain) -> (Option<U256>, String, Option<String>) {
    let found = of_market_1(chain, alice());
    (
        found.rebate_24h,
        found.avg_liquidity_24h.floor_decimal(0).unwrap(),
        found.apr.map(|a| a.floor_decimal(APR_PLACES).unwrap()),
    )
}

/// Spec: ALGORITHMS 9.1, 9.2, 6 (at 1,000 ppm and a share of 5,000 bps), 1.1; OI 5.6. A day of orders that no whole hour
/// saw: rebates 599, 7,000, 6,400, 13,000, 13,200, 12,798 and 1, on orders worth 28,000,000, 26,800,276, 12,800,276,
/// 26,000,000, 26,400,000, 25,600,000 and 3,447 before their takes. Each APR is `rebate × 365 / (Σ r × O / Σ r)`, worked
/// out apart from the code: 60.63% after the fifth fill, 78.83% after the sixth, with 3,447 still open, and 78.84%
/// after the seventh.
#[test]
fn a_day_of_orders_that_no_whole_hour_saw() {
    let mut chain = listed_as(market_config(1, 1, 2, 1_000));
    two_tokens(&mut chain, P14, true, 1);
    take_units(&mut chain, false, 1, 8_569_457, 1_199_723, 1_200);
    take_units(&mut chain, false, 1, 100_000_000, 14_000_000, 14_000);
    take_units(&mut chain, false, 1, 91_430_543, 12_800_276, 12_801);
    two_tokens(&mut chain, P13, false, 2);
    take_units(&mut chain, true, 2, 200_000_000, 26_000_000, 26_000);
    two_tokens(&mut chain, P132, true, 3);
    take_units(&mut chain, false, 3, 200_000_000, 26_400_000, 26_400);
    assert_eq!(
        figures(&chain),
        (
            Some(u(40_199)),
            "24199002".into(),
            Some("0.60633222".into())
        )
    );
    two_tokens(&mut chain, P128, false, 4);
    take_units(&mut chain, true, 4, 199_973_070, 25_596_553, 25_597);
    assert_eq!(of_market_1(&chain, alice()).value_now, u(3_447));
    assert_eq!(
        figures(&chain),
        (
            Some(u(52_997)),
            "24537322".into(),
            Some("0.78834619".into())
        )
    );
    take_units(&mut chain, true, 4, 26_930, 3_448, 4);
    assert_eq!(of_market_1(&chain, alice()).value_now, U256::ZERO);
    assert_eq!(
        figures(&chain),
        (
            Some(u(52_998)),
            "24536859".into(),
            Some("0.78837593".into())
        )
    );
    assert_eq!(chain.state.hourly().count(), 0);
}
