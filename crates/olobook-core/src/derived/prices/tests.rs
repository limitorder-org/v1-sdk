//! Prices of a market and of a pair (ALGORITHMS.md 2), worked out by hand on market 1 (P1 is P = 1, P2 is P = 2).

use num_bigint::{BigInt, BigUint};

use super::*;
use crate::derived::fixtures::*;
use crate::protocol::ids::{MarketId, Tick, TokenId};
use crate::state::test_support::logs::*;

fn r(num: i64, den: u64) -> Rational {
    Rational::new(BigInt::from(num), BigUint::from(den)).unwrap()
}

/// Spec: ALGORITHMS 2 (best bid and ask with crossing orders included; resting tops; mid = (P(restingBid) +
/// P(restingAsk)) / 2; spread = (P(bestAsk) − P(bestBid)) / mid, negative on a crossed book); STATE 5.2
#[test]
fn a_crossing_bid_moves_the_best_bid_but_not_the_mid() {
    let mut chain = listed();
    place(&mut chain, alice(), P099, true, 1_000_000, 1);
    place(&mut chain, bob(), P2, false, 1_000_000, 2);
    let prices = market_prices(&chain.state, MarketId(1)).unwrap();
    // mid = (0.99 + 2) / 2 = 1.495; spread = (2 − 0.99) / 1.495 = 1.01 / 1.495 = 202 / 299.
    assert_eq!(
        (
            prices.best_bid,
            prices.best_ask,
            prices.resting_bid,
            prices.resting_ask
        ),
        (
            Some(Tick(P099)),
            Some(Tick(P2)),
            Some(Tick(P099)),
            Some(Tick(P2))
        )
    );
    assert_eq!(prices.mid, Some(r(1_495, 1_000)));
    assert_eq!(prices.spread, Some(r(202, 299)));
    assert_eq!(prices.last, None);
    // A bid at 2.5, above the resting ask, is crossing (STATE 5.2): the best bid, not a resting top.
    place(&mut chain, alice(), P25, true, 1_000_000, 3);
    let prices = market_prices(&chain.state, MarketId(1)).unwrap();
    assert_eq!(
        (prices.best_bid, prices.resting_bid),
        (Some(Tick(P25)), Some(Tick(P099)))
    );
    assert_eq!(prices.mid, Some(r(1_495, 1_000)));
    // (2 − 2.5) / 1.495 = −100 / 299.
    assert_eq!(prices.spread, Some(r(-100, 299)));
}

/// Spec: ALGORITHMS 2 (mid: the last price without both resting sides; else the one side's top; else none; the last
/// price is P(last_tick) of the latest take)
#[test]
fn the_mid_falls_back_to_the_last_price_then_one_side() {
    let mut chain = listed();
    assert_eq!(market_prices(&chain.state, MarketId(1)).unwrap().mid, None);
    place(&mut chain, bob(), P2, false, 1_000_000, 2);
    assert_eq!(
        market_prices(&chain.state, MarketId(1)).unwrap().mid,
        Some(r(2, 1))
    );
    // A buy of 400,000 at P = 2: quote 800,000, fee ceil(800,000 × 300 / 10^6) = 240.
    take(&mut chain, alice(), true, 2, 400_000, 800_000, 240);
    place(&mut chain, carol(), P15, false, 1_000_000, 3);
    let prices = market_prices(&chain.state, MarketId(1)).unwrap();
    // No resting bid: the last price (2) wins over the one resting side's top (1.5).
    assert_eq!((prices.last, prices.mid), (Some(r(2, 1)), Some(r(2, 1))));
    assert_eq!(prices.spread, None);
}

/// Spec: ALGORITHMS 2 (a take's first and last price, its average `quote / base` and, with the fee, `(quote + fee) /
/// base` for a buy, `(quote − fee) / base` for a sell)
#[test]
fn a_takes_prices() {
    let mut chain = listed();
    place(&mut chain, bob(), P2, false, 1_000_000, 2);
    place(&mut chain, carol(), P1, true, 1_000_000, 3);
    take(&mut chain, alice(), true, 2, 500_000, 1_000_000, 300);
    // A sell of 300,000 at P = 1: quote 300,000, fee ceil(90) = 90.
    take(&mut chain, alice(), false, 3, 300_000, 300_000, 90);
    let window = chain.state.book().window(MarketId(1)).unwrap();
    let buy = window_take_prices(&window.takes[0]).unwrap();
    assert_eq!((buy.first.clone(), buy.last.clone()), (r(2, 1), r(2, 1)));
    assert_eq!(buy.average, r(2, 1));
    assert_eq!(buy.average_with_fee, r(1_000_300, 500_000));
    let sell = window_take_prices(&window.takes[1]).unwrap();
    assert_eq!(
        (sell.average, sell.average_with_fee),
        (r(1, 1), r(299_910, 300_000))
    );
}

/// Spec: ALGORITHMS 2 (a pair's merged book is the union of its markets' books, its mid over the union); 1.3 (a pair:
/// the markets of those tokens in that order, not proprietary)
#[test]
fn a_pairs_prices_are_over_its_markets() {
    let mut chain = listed();
    // Market 2 lists the same pair at 1,000 ppm; market 3 swaps base and quote, another pair.
    chain.ok(&[vec![
        market_listed(
            2,
            base_token(),
            quote_token(),
            market_config(2, 1, 2, 1_000).word(),
        ),
        market_listed(
            3,
            quote_token(),
            base_token(),
            market_config(3, 2, 1, 300).word(),
        ),
    ]]);
    assert_eq!(
        pair_markets(&chain.state, TokenId(1), TokenId(2), false),
        vec![MarketId(1), MarketId(2)]
    );
    place(&mut chain, alice(), P099, true, 1_000_000, 1);
    let ask = Word {
        market: 2,
        ..Word::new(P15, false, 1_000_000, 1)
    };
    chain.ok(&[vec![placed(bob(), ask.word())]]);
    let pair = pair_prices(&chain.state, &[MarketId(1), MarketId(2)]).unwrap();
    // Resting bid 0.99 in market 1, resting ask 1.5 in market 2: mid (0.99 + 1.5) / 2 = 1.245.
    assert_eq!(
        (pair.resting_bid, pair.resting_ask),
        (Some(Tick(P099)), Some(Tick(P15)))
    );
    assert_eq!(pair.mid, Some(r(1_245, 1_000)));
    assert_eq!(
        market_prices(&chain.state, MarketId(2)).unwrap().mid,
        Some(r(3, 2))
    );
}

/// Spec: ALGORITHMS 2 (a pair's best bid and ask over the union, crossing orders included; its last price the latest
/// take over its markets; spread negative on a crossed book); STATE 5.2 (classes per market)
#[test]
fn a_pairs_best_prices_and_last_price() {
    let mut chain = listed();
    chain.ok(&[vec![market_listed(
        2,
        base_token(),
        quote_token(),
        market_config(2, 1, 2, 1_000).word(),
    )]]);
    let in_2 = |tick, is_bid, pos| Word {
        market: 2,
        ..Word::new(tick, is_bid, 1_000_000, pos)
    };
    place(&mut chain, alice(), P099, true, 1_000_000, 1);
    place(&mut chain, bob(), P2, false, 1_000_000, 2);
    chain.ok(&[vec![placed(bob(), in_2(P15, false, 1).word())]]);
    // A bid at 2 in market 2 crosses its ask at 1.5 there.
    chain.ok(&[vec![placed(carol(), in_2(P2, true, 2).word())]]);
    let pair = pair_prices(&chain.state, &[MarketId(1), MarketId(2)]).unwrap();
    assert_eq!(
        (pair.best_bid, pair.best_ask),
        (Some(Tick(P2)), Some(Tick(P15)))
    );
    assert_eq!(
        (pair.resting_bid, pair.resting_ask),
        (Some(Tick(P099)), Some(Tick(P15)))
    );
    // mid (0.99 + 1.5) / 2 = 1.245; spread (1.5 − 2) / 1.245 = −100 / 249.
    assert_eq!(
        (pair.mid, pair.spread),
        (Some(r(1_245, 1_000)), Some(r(-100, 249)))
    );
    // A take in market 1 at 2, then one in market 2 at 1.5: the pair's last price is market 2's.
    take(&mut chain, carol(), true, 2, 1_000, 2_000, 1);
    let in_market_2 = TakeEv {
        key: market_key(2, 1),
        taker: alice(),
        buy: true,
        count: 1,
        base: 1_000,
        quote: 1_500,
        fee: 2,
        fills: pool_fills(&[(1, 0, 1_000)]),
    };
    chain.ok(&[vec![in_market_2.ev()]]);
    assert_eq!(
        pair_prices(&chain.state, &[MarketId(1), MarketId(2)])
            .unwrap()
            .last,
        Some(r(3, 2))
    );
    assert_eq!(
        market_prices(&chain.state, MarketId(1)).unwrap().last,
        Some(r(2, 1))
    );
}

/// Spec: BACKEND_API 1.2 (a `price`: whole quote tokens per whole base token, `P(tick) × 10^(decimals(base) −
/// decimals(quote))`, rounded down to 18 places and written with exactly 18, `"2.503000000000000000"`); OI 1.2 (tick
/// 23,550,300: d = 26, m = 250,300, P 2.503e-12)
#[test]
fn a_price_is_written_in_whole_tokens_with_18_places() {
    let p = tick_price(Tick(23_550_300)).unwrap();
    let written = |base, quote| whole_price(&p, base, quote).unwrap();
    assert_eq!(written(18, 6), "2.503000000000000000");
    assert_eq!(written(6, 6), "0.000000000002503000");
    // 2.503e-24: nothing is left at 18 places. 2.503e12: a whole number.
    assert_eq!(written(6, 18), "0.000000000000000000");
    assert_eq!(written(30, 6), "2503000000000.000000000000000000");
    // 2 / 3 rounded down, not to the nearest.
    assert_eq!(whole_price(&r(2, 3), 6, 6).unwrap(), "0.666666666666666666");
    assert_eq!(average_price(U256::from(3u8), U256::from(2u8)), Ok(r(2, 3)));
    assert!(average_price(U256::ZERO, U256::from(2u8)).is_err());
}
