//! 24-hour numbers (ALGORITHMS.md 3), worked out by hand on market 1 (P1 is P = 1, P2 is P = 2).

use alloy_primitives::U256;
use num_bigint::{BigInt, BigUint};
use std::collections::BTreeSet;

use super::*;
use crate::derived::fixtures::*;
use crate::derived::usd::{UsdSettings, usd_prices};
use crate::protocol::ids::{MarketId, Ordinal, Tick, VersionNo};
use crate::state::test_support::logs::*;

fn r(num: i64, den: u64) -> Rational {
    Rational::new(BigInt::from(num), BigUint::from(den)).unwrap()
}

fn settings() -> UsdSettings {
    UsdSettings {
        stablecoins: BTreeSet::from([quote_token()]),
        band_bps: 200,
        depth_floor_usd: 1_000,
        include_proprietary: false,
    }
}

/// Spec: ALGORITHMS 3 (trades, volume Σ quote before fee, in USD Σ quote × usd(quote) / 10^decimals(quote); fees Σ fee;
/// change
/// `(last − ref) / ref`, ref the latest take at or before now − 86,400, kept as the window's `before`); 4 step 1;
/// STATE 4.1
#[test]
fn a_take_a_day_old_is_the_changes_reference() {
    let mut chain = listed();
    place(&mut chain, bob(), P1, false, 1_000_000, 2);
    // A buy of 100,000 at P = 1: quote 100,000, fee ceil(30) = 30.
    take(&mut chain, alice(), true, 2, 100_000, 100_000, 30);
    wait(&mut chain, 86_400);
    place(&mut chain, bob(), P2, false, 1_000_000, 3);
    // A buy of 200,000 at P = 2, more than a day later: quote 400,000, fee ceil(120) = 120.
    take(&mut chain, alice(), true, 3, 200_000, 400_000, 120);
    let usd = usd_prices(&chain.state, &settings()).unwrap();
    let day = day(&chain.state, &[MarketId(1)], &usd).unwrap();
    assert_eq!((day.trades, day.volume), (1, U256::from(400_000u32)));
    // The day's fees: the one take's 120; the take a day old is outside.
    assert_eq!(day.fee, U256::from(120u32));
    // The quote token is a 6-decimal stablecoin: 400,000 × 10^−6 USD.
    assert_eq!(day.volume_usd, Some(r(2, 5)));
    // ref = the first take's P = 1, the window's before: (2 − 1) / 1.
    assert_eq!(day.change, Some(r(1, 1)));
    // The quote token's decimals unknown: the USD volume, which divides by 10^decimals(quote), is none.
    set_decimals(&mut chain, 2, None);
    let day = super::day(&chain.state, &[MarketId(1)], &usd).unwrap();
    assert_eq!(day.volume_usd, None);
}

/// Spec: ALGORITHMS 3 (without a take at or before now − 86,400, ref is the first take of the window; none without
/// a take; no USD volume without a USD price of the quote token)
#[test]
fn without_a_take_before_the_window_the_first_take_is_the_reference() {
    let mut chain = listed();
    let empty = day(&chain.state, &[MarketId(1)], &Default::default()).unwrap();
    assert_eq!((empty.trades, empty.change.clone()), (0, None));
    assert_eq!(empty.fee, U256::ZERO);
    assert_eq!(empty.volume_usd, None);
    place(&mut chain, bob(), P2, false, 1_000_000, 2);
    place(&mut chain, bob(), P1, false, 1_000_000, 3);
    take(&mut chain, alice(), true, 3, 100_000, 100_000, 30);
    take(&mut chain, alice(), true, 2, 200_000, 400_000, 120);
    let day = day(&chain.state, &[MarketId(1)], &Default::default()).unwrap();
    assert_eq!((day.trades, day.volume), (2, U256::from(500_000u32)));
    assert_eq!(day.change, Some(r(1, 1)));
    assert_eq!(day.volume_usd, None);
}

/// Spec: ALGORITHMS 3 (the window `(now − 86,400, now]`; ref the latest take at or before `now − 86,400`), 1.2
#[test]
fn a_take_exactly_a_day_old_is_the_reference_not_a_trade() {
    let mut chain = listed();
    place(&mut chain, bob(), P1, false, 1_000_000, 2);
    place(&mut chain, bob(), P2, false, 1_000_000, 3);
    take(&mut chain, alice(), true, 2, 100_000, 100_000, 30);
    let first = chain.state.book().cursor().time;
    // The next take lands exactly a day after the first: now − 86,400 is the first take's time.
    wait(&mut chain, 86_400 - 12);
    take(&mut chain, alice(), true, 3, 200_000, 400_000, 120);
    assert_eq!(chain.state.book().cursor().time, first + 86_400);
    let day = day(&chain.state, &[MarketId(1)], &Default::default()).unwrap();
    // One trade; the change against the take at now − 86,400: (2 − 1) / 1.
    assert_eq!(
        (day.trades, day.volume, day.change),
        (1, U256::from(400_000u32), Some(r(1, 1)))
    );
}

/// Spec: ALGORITHMS 3 (a pair sums its markets' trades, volumes and fees, and takes its change from its latest take and
/// the latest take at or before the window over all its markets; raw P(t))
#[test]
fn a_pairs_day_is_over_its_markets() {
    let mut chain = listed();
    chain.ok(&[vec![market_listed(
        2,
        base_token(),
        quote_token(),
        market_config(2, 1, 2, 1_000).word(),
    )]]);
    let in_2 = |tick, pos| Word {
        market: 2,
        ..Word::new(tick, false, 1_000_000, pos)
    };
    place(&mut chain, bob(), P1, false, 1_000_000, 2);
    place(&mut chain, bob(), P2, false, 1_000_000, 3);
    chain.ok(&[vec![placed(bob(), in_2(P15, 2).word())]]);
    // Market 1 at P = 1, then a day later market 2 at 1.5 (quote 150,000, fee ceil(150) = 150 at 1,000 ppm) and market
    // 1 at 2.
    take(&mut chain, alice(), true, 2, 100_000, 100_000, 30);
    wait(&mut chain, 86_400);
    let in_market_2 = TakeEv {
        key: market_key(2, 1),
        taker: alice(),
        buy: true,
        count: 1,
        base: 100_000,
        quote: 150_000,
        fee: 150,
        fills: pool_fills(&[(2, 0, 100_000)]),
    };
    chain.ok(&[vec![in_market_2.ev()]]);
    take(&mut chain, alice(), true, 3, 100_000, 200_000, 60);
    let pair = day(
        &chain.state,
        &[MarketId(1), MarketId(2)],
        &Default::default(),
    )
    .unwrap();
    // Two trades; the latest take is market 1's at 2, the reference market 1's at 1: (2 − 1) / 1. Fees 150 + 60.
    assert_eq!(
        (pair.trades, pair.volume, pair.change),
        (2, U256::from(350_000u32), Some(r(1, 1)))
    );
    assert_eq!(pair.fee, U256::from(210u32));
    // Market 2 alone: one trade, its reference its only take: (1.5 − 1.5) / 1.5.
    let alone = day(&chain.state, &[MarketId(2)], &Default::default()).unwrap();
    assert_eq!((alone.trades, alone.change), (1, Some(r(0, 1))));
    assert_eq!(alone.fee, U256::from(150u32));
}

/// Spec: ALGORITHMS 3 (none when the window has no take: a take exactly a day old is outside `(now − 86,400, now]`)
#[test]
fn a_window_holding_only_a_take_a_day_old_has_no_change() {
    let mut chain = listed();
    place(&mut chain, bob(), P1, false, 1_000_000, 2);
    take(&mut chain, alice(), true, 2, 100_000, 100_000, 30);
    wait(&mut chain, 86_400 - 12);
    chain.ok(&[]);
    let day = day(&chain.state, &[MarketId(1)], &Default::default()).unwrap();
    assert_eq!((day.trades, day.change), (0, None));
}

/// The numbers of markets 1 and 2 together with these takes in the window, each `(market, quote, fee)`.
fn day_of(takes: &[(u32, U256, U256)]) -> (u64, U256, U256) {
    let mut chain = listed();
    let second = market_config(2, 1, 2, 1_000).word();
    chain.ok(&[vec![market_listed(2, base_token(), quote_token(), second)]]);
    let (block, time) = chain.next();
    chain.state.begin_block(block);
    for (market, quote, fee) in takes {
        let take = WindowTake {
            ordinal: Ordinal {
                block,
                log_index: 0,
                sub_index: 0,
            },
            time,
            version: VersionNo(1),
            is_buy: true,
            base: U256::from(1u8),
            quote: *quote,
            fee: *fee,
            first_tick: Tick(P1),
            last_tick: Tick(P1),
        };
        chain.state.append_take(MarketId(*market), take);
    }
    chain.state.end_block(block, Default::default(), time);
    let markets = [MarketId(1), MarketId(2)];
    let day = day(&chain.state, &markets, &Default::default()).unwrap();
    (day.trades, day.volume, day.fee)
}

/// Spec: ALGORITHMS 3 (a volume or a fee sum past 256 bits is held at 2^256 − 1, a market's and a pair's; one that fits
/// is exact)
#[test]
fn a_volume_past_256_bits_is_held() {
    let (zero, one, half) = (U256::ZERO, U256::from(1u8), U256::from(1u8) << 255);
    let one_market = [(1, half, U256::MAX), (1, half, one), (1, one, one)];
    assert_eq!(day_of(&one_market), (3, U256::MAX, U256::MAX));
    let two_markets = [(1, half, one), (2, half, U256::MAX)];
    assert_eq!(day_of(&two_markets), (2, U256::MAX, U256::MAX));
    let exact = [(1, half, one), (2, half - one - one, zero)];
    assert_eq!(day_of(&exact), (2, U256::MAX - one, one));
}
