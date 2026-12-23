//! Tests of the grid's rounding and of `toUnits` against OLO_INDEXING's worked numbers.

use alloy_primitives::U256;

use super::*;

/// Spec: OI 1.2 ("a bid of 1.23456789e18 at tick 26,234,567 (P 2.34567e-9) escrows 2,895,888,863 (ceil of
/// 2,895,888,862.54); its cancel refunds 2,895,888,862")
#[test]
fn bid_escrow_and_refund() {
    let amount = U256::from(1_234_567_890_000_000_000u64);
    assert_eq!(
        quote_up(amount, Tick(26_234_567)),
        Ok(U256::from(2_895_888_863u64))
    );
    assert_eq!(
        quote_down(amount, Tick(26_234_567)),
        Ok(U256::from(2_895_888_862u64))
    );
}

/// Spec: OI 5.4 (worked: 6/6 decimals, 50 ppm, a bid of 10,000,001 at P 0.999997 escrowed quoteUp = 9,999,971; sold
/// 4,000,000, fee feeDown = 199; quoteDown(6,000,001) = 5,999,982; quoteUp(3,000,001) = 2,999,992)
#[test]
fn worked_settle_numbers() {
    // P 0.999997 = 999,997 × 10^-6: m = 999,997, d = 37, j = 899,997.
    let t = Tick(37 * 900_000 + 899_997);
    assert_eq!(
        quote_up(U256::from(10_000_001u32), t),
        Ok(U256::from(9_999_971u32))
    );
    assert_eq!(
        fee_down(U256::from(4_000_000u32), t, 50),
        Ok(U256::from(199u32))
    );
    assert_eq!(
        quote_down(U256::from(6_000_001u32), t),
        Ok(U256::from(5_999_982u32))
    );
    assert_eq!(
        quote_up(U256::from(6_000_001u32), t),
        Ok(U256::from(5_999_983u32))
    );
    assert_eq!(
        quote_up(U256::from(3_000_001u32), t),
        Ok(U256::from(2_999_992u32))
    );
}

/// Spec: OI notation (d ≥ 43: P is an integer and nothing rounds)
#[test]
fn whole_prices_do_not_round() {
    // Tick 39,600,123: d = 44, m = 100,123, P = 1,001,230.
    let t = Tick(39_600_123);
    assert_eq!(quote_down(U256::from(3u8), t), Ok(U256::from(3_003_690u32)));
    assert_eq!(quote_up(U256::from(3u8), t), Ok(U256::from(3_003_690u32)));
    assert_eq!(
        fee_down(U256::from(3u8), t, 1_000_000),
        Ok(U256::from(3_003_690u32))
    );
    assert_eq!(fee_down(U256::from(3u8), t, 1), Ok(U256::from(3u32)));
    assert_eq!(quote_up(U256::ZERO, t), Ok(U256::ZERO));
}

/// Spec: OI 1.2 (the toUnits table)
#[test]
fn to_units_table() {
    let cases: [(u128, u8, u32); 8] = [
        (1_111_000_000_000_000_000, 10, 111_100_000),
        (1_123_456_789_123_456_789, 10, 112_345_678),
        (10_000_000_000_000_000_000, 10, 1_000_000_000),
        (400_000_000_000_000, 6, 400_000_000),
        (500_000_000, 0, 500_000_000),
        (2_000_000_000, 1, 200_000_000),
        ((1 << 30) - 1, 0, (1 << 30) - 1),
        (1 << 30, 1, 107_374_182),
    ];
    for (amount, q, units) in cases {
        assert_eq!(
            Stored::of(U256::from(amount)),
            Ok(Stored { q, units }),
            "{amount}"
        );
    }
    // Dropped: 1,123,456,789,123,456,789 keeps 1.12345678e18; 2^30 keeps 1,073,741,820.
    let kept = Stored::of(U256::from(1_123_456_789_123_456_789u128))
        .unwrap()
        .amount();
    assert_eq!(kept, Ok(U256::from(1_123_456_780_000_000_000u128)));
    assert_eq!(
        Stored::of(U256::from(1u64 << 30)).unwrap().amount(),
        Ok(U256::from(1_073_741_820u64))
    );
}

/// Spec: BACKEND_API 1.2 (a sell's price rounds up); OI 1.2 ("Display price": $2,500 on ETH/USDC is P = 2.5e-9, tick
/// 26,250,000; notation: t = d × 900,000 + j is (100,000 + j) × 10^(d − 43))
#[test]
fn a_price_on_the_grid_is_its_own_tick_both_ways() {
    // 250,000 × 10^-14: d = −14 + 43 = 29, j = 150,000.
    let m = U256::from(250_000u32);
    assert_eq!(tick_at_or_above(m, -14), Some(Tick(26_250_000)));
    assert_eq!(tick_at_or_below(m, -14), Some(Tick(26_250_000)));
    // The same price written with more figures: 2,500,000,000 × 10^-18.
    let long = U256::from(2_500_000_000u64);
    assert_eq!(tick_at_or_above(long, -18), Some(Tick(26_250_000)));
}

/// Spec: BACKEND_API 1.2 (a buy's price rounds down, a sell's up); OI notation
#[test]
fn a_price_between_two_ticks_rounds_up_to_the_higher() {
    // 2,500,001 × 10^-15 = 250,000.1 × 10^-14: the ticks of 250,000 and 250,001 × 10^-14 lie either side.
    let m = U256::from(2_500_001u32);
    assert_eq!(tick_at_or_above(m, -15), Some(Tick(26_250_001)));
    assert_eq!(tick_at_or_below(m, -15), Some(Tick(26_250_000)));
    // Dropped digits far below the sixth figure still round up: 250,000.000001 × 10^-14.
    let m = U256::from(250_000_000_001u64);
    assert_eq!(tick_at_or_above(m, -20), Some(Tick(26_250_001)));
    // A short mantissa is exact: 25 × 10^-10 = 250,000 × 10^-14.
    assert_eq!(
        tick_at_or_above(U256::from(25u8), -10),
        Some(Tick(26_250_000))
    );
}

/// Spec: BACKEND_API 1.2; OI notation (decade d's last step 999,999 × 10^(d − 43) is followed by decade d + 1's first,
/// 100,000 × 10^(d + 1 − 43) = 1,000,000 × 10^(d − 43))
#[test]
fn a_price_past_a_decades_last_step_rounds_up_to_the_next_decade() {
    // 9,999,995 × 10^-15 = 999,999.5 × 10^-14: above decade 29's last step, tick 29 × 900,000 + 899,999 = 26,999,999
    // (999,999 × 10^-14), at most decade 30's first, tick 27,000,000 (100,000 × 10^-13 = 1,000,000 × 10^-14).
    let m = U256::from(9_999_995u32);
    assert_eq!(tick_at_or_above(m, -15), Some(Tick(27_000_000)));
    assert_eq!(tick_at_or_below(m, -15), Some(Tick(26_999_999)));
}

/// Spec: BACKEND_API 1.2 (a sell's limit price rounds up to the tick at or above it); OI 1.2 (ticks run 1 ..
/// 66,599,999; tick 0 is never a price; above the grid's top no tick is at or above a price: none); core
/// PriceGrid.tickAtOrBelow (its clamp to MAX_TICK above the top)
#[test]
fn a_price_off_the_grid_clamps_to_its_ends() {
    // At or below P(1) = 100,001 × 10^-43: tick 1. Tick 0's would-be price 100,000 × 10^-43 too.
    assert_eq!(tick_at_or_above(U256::from(1u8), -60), Some(MIN_TICK));
    assert_eq!(
        tick_at_or_above(U256::from(100_000u32), -43),
        Some(MIN_TICK)
    );
    assert_eq!(tick_at_or_above(U256::from(100_001u32), -43), Some(Tick(1)));
    // 100,001.1 × 10^-43: above P(1), at most P(2) = 100,002 × 10^-43.
    assert_eq!(
        tick_at_or_above(U256::from(1_000_011u32), -44),
        Some(Tick(2))
    );
    // P(MAX_TICK) = 999,999 × 10^30 is its own tick; above it no tick is at or above: none, while the tick at or
    // below is MAX_TICK.
    assert_eq!(tick_at_or_above(U256::from(999_999u32), 30), Some(MAX_TICK));
    assert_eq!(tick_at_or_above(U256::from(9_999_991u32), 29), None);
    assert_eq!(
        tick_at_or_below(U256::from(9_999_991u32), 29),
        Some(MAX_TICK)
    );
    assert_eq!(tick_at_or_above(U256::from(1u8), 40), None);
    assert_eq!(tick_at_or_below(U256::from(1u8), 40), Some(MAX_TICK));
    assert_eq!(tick_at_or_above(U256::ZERO, 0), None);
}

/// `P(t)` against `mantissa × 10^exp10`, exactly: both are an integer times a power of ten, so shifting both by 10^100
/// leaves two integers.
fn compare(t: Tick, mantissa: u64, exp10: i32) -> std::cmp::Ordering {
    use num_bigint::BigUint;
    let ten = |e: i64| BigUint::from(10u8).pow(u32::try_from(e + 100).unwrap());
    let p = price(t);
    let tick_side = BigUint::from(p.mantissa) * ten(i64::from(p.decade) - 43);
    let price_side = BigUint::from(mantissa) * ten(i64::from(exp10));
    tick_side.cmp(&price_side)
}

proptest::proptest! {
    /// Spec: BACKEND_API 1.2 (a sell's price rounds up to the lowest tick at or above it); OI 1.2 (ticks 1 ..
    /// 66,599,999)
    #[test]
    fn the_tick_at_or_above_is_the_lowest_whose_price_is_not_below(
        mantissa in 1u64..1_000_000_000_000, exp10 in -60i32..40,
    ) {
        // Above P(MAX_TICK), none; else P(t) ≥ x and P(t − 1) < x (below P(1), tick 1).
        let Some(t) = tick_at_or_above(U256::from(mantissa), exp10) else {
            proptest::prop_assert!(compare(MAX_TICK, mantissa, exp10).is_lt());
            return Ok(());
        };
        proptest::prop_assert!(compare(t, mantissa, exp10).is_ge());
        if t > MIN_TICK {
            proptest::prop_assert!(compare(Tick(t.0 - 1), mantissa, exp10).is_lt());
        }
        // Against the tick at or below: the same tick on the grid's prices, the next one between them.
        let below = tick_at_or_below(U256::from(mantissa), exp10).unwrap();
        if compare(below, mantissa, exp10).is_eq() {
            proptest::prop_assert_eq!(t, below);
        } else if below < MAX_TICK && compare(below, mantissa, exp10).is_lt() {
            proptest::prop_assert_eq!(t, Tick(below.0 + 1));
        }
    }

    /// Spec: OI 1.2 (toUnits keeps units below 2^30 and drops less than 10^q); ALGORITHMS 1.1 (quoteUp − quoteDown
    /// is 0 or 1)
    #[test]
    fn rounding_properties(limbs in proptest::array::uniform2(proptest::num::u64::ANY), tick in 3_600_000u32..66_600_000) {
        let amount = U256::from_limbs([limbs[0], limbs[1], 0, 0]);
        let stored = Stored::of(amount).unwrap();
        proptest::prop_assert!(stored.units < UNITS_LIMIT);
        let kept = stored.amount().unwrap();
        proptest::prop_assert!(kept <= amount);
        proptest::prop_assert!(amount - kept < pow10(u32::from(stored.q)).unwrap());
        let down = quote_down(amount, Tick(tick)).unwrap();
        let up = quote_up(amount, Tick(tick)).unwrap();
        proptest::prop_assert!(up == down || up == down + U256::from(1u8));
        proptest::prop_assert!(fee_down(amount, Tick(tick), 1_000_000).unwrap() == down);
    }
}

/// Spec: OI 1.2 ("minQuote": `stored × P(t) ≥ minQuote`), ALGORITHMS 1.1 (exact, whatever the products' size): at tick
/// 3,600,000 (P = 10^−34) 2^256 − 1 are worth floor((2^256 − 1) / 10^34) and no more; at 66,599,999 (P = 999,999 × 10^30)
/// 2^136 are worth exactly 2^136 × 999,999 × 10^30, and 2^200 more than any 256-bit minQuote
#[test]
fn a_worth_past_256_bits_is_exact() {
    let ten = |exp: u32| U256::from(10u8).pow(U256::from(exp));
    let (one, floor, top) = (U256::from(1u8), Tick(3_600_000), Tick(66_599_999));
    let low = U256::MAX / ten(34);
    assert_eq!(meets_min_quote(U256::MAX, floor, low), Ok(true));
    assert_eq!(meets_min_quote(U256::MAX, floor, low + one), Ok(false));
    assert_eq!(meets_min_quote(one, floor, U256::MAX), Ok(false));
    let high = (one << 136) * U256::from(999_999u32) * ten(30);
    assert_eq!(meets_min_quote(one << 136, top, high), Ok(true));
    assert_eq!(meets_min_quote(one << 136, top, high + one), Ok(false));
    assert_eq!(meets_min_quote(one << 200, top, U256::MAX), Ok(true));
}
