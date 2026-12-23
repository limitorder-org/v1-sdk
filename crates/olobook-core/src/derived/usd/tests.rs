//! USD prices (ALGORITHMS.md 4), worked out by hand: market 1 is X/S with X token 1 and the stablecoin S token 2,
//! both of 6 decimals; P099, P1 and P101 are P = 0.99, 1 and 1.01.

use alloy_primitives::{Address, U256};
use num_bigint::{BigInt, BigUint};
use std::collections::BTreeSet;

use super::*;
use crate::derived::fixtures::*;
use crate::protocol::ids::{MarketId, Slot, TokenId, VersionNo};
use crate::state::test_support::logs::*;
use crate::state::test_support::set_opens_for_test;

fn r(num: i64, den: u64) -> Rational {
    Rational::new(BigInt::from(num), BigUint::from(den)).unwrap()
}

fn settings(floor: u64) -> UsdSettings {
    UsdSettings {
        stablecoins: BTreeSet::from([quote_token()]),
        band_bps: 200,
        depth_floor_usd: floor,
        include_proprietary: false,
    }
}

/// X/S with a resting bid of 1e9 at 0.99, a resting ask of 1e9 at 1.01 and an ask of 1e9 at 1.5 outside the band:
/// mid 1, bid side quoteDown(1e9, 0.99) = 990,000,000 S wei (990 USD), ask side 1,010,000,000 (1,010 USD).
fn x_over_s() -> Chain {
    let mut chain = listed();
    place(&mut chain, alice(), P099, true, 1_000_000_000, 1);
    place(&mut chain, bob(), P101, false, 1_000_000_000, 2);
    place(&mut chain, bob(), P15, false, 1_000_000_000, 3);
    chain
}

/// Spec: ALGORITHMS 4 (step 1: a stablecoin is 10^−decimals USD per wei; step 3: the band's resting orders, X/S
/// sides valued `Σ quoteDown(open, t)`, the depth the smaller side's USD; step 4: it qualifies at the floor; step 5:
/// X/S gives `M / 10^decimals(S)`); CONFIG 4 (usd_band_bps 200)
#[test]
fn a_token_takes_its_deepest_qualifying_markets_mid() {
    let chain = x_over_s();
    let stable = usd_price(&chain.state, TokenId(2), &settings(900))
        .unwrap()
        .unwrap();
    assert_eq!(
        (stable.per_wei.clone(), stable.source),
        (r(1, 1_000_000), UsdSource::Stablecoin)
    );
    let x = usd_price(&chain.state, TokenId(1), &settings(900))
        .unwrap()
        .unwrap();
    // The depth is the bid side's 990 USD (the ask at 1.5 is outside 1 × 1.02); M = 1 S wei per X wei.
    assert_eq!(
        x.source,
        UsdSource::Market {
            market: MarketId(1),
            depth: r(990, 1)
        }
    );
    assert_eq!(x.per_wei, r(1, 1_000_000));
    assert_eq!(x.per_token(6).unwrap(), r(1, 1));
    // Below the floor, no candidate qualifies and X has no price (step 6).
    assert_eq!(
        usd_price(&chain.state, TokenId(1), &settings(991)).unwrap(),
        None
    );
}

/// Spec: ALGORITHMS 4 (step 2: either way round; step 3: S/X sides valued `Σ open` S wei; step 5: S/X gives
/// `1 / (M × 10^decimals(S))`)
#[test]
fn a_token_quoted_against_a_stablecoin_base_is_priced_by_the_inverse() {
    let mut chain = listed();
    let y = Address::repeat_byte(0xc3);
    chain.ok(&[vec![market_listed(
        2,
        quote_token(),
        y,
        market_config(2, 2, 3, 300).word(),
    )]]);
    set_decimals(&mut chain, 3, Some(18));
    // A bid at 1.98 (j = 98,000) and an ask at 2.02 (j = 102,000) of 1e9 S wei each: mid 2 Y wei per S wei; both
    // within 2 % of it; each side 1e9 S wei, 1,000 USD.
    for (who, tick, is_bid, pos) in [
        (alice(), 34_298_000, true, 1),
        (bob(), 34_302_000, false, 2),
    ] {
        let word = Word {
            market: 2,
            ..Word::new(tick, is_bid, 1_000_000_000, pos)
        };
        chain.ok(&[vec![placed(who, word.word())]]);
    }
    let found = usd_price(&chain.state, TokenId(3), &settings(1_000))
        .unwrap()
        .unwrap();
    assert_eq!(found.per_wei, r(1, 2_000_000));
    // Per whole Y token: 10^18 / (2 × 10^6).
    assert_eq!(found.per_token(18).unwrap(), r(500_000_000_000, 1));
}

/// Spec: ALGORITHMS 4 (step 5: the deepest qualifying candidate; ties: the lowest market id)
#[test]
fn the_deepest_candidate_wins_and_a_tie_keeps_the_lowest_id() {
    let mut chain = x_over_s();
    chain.ok(&[vec![market_listed(
        2,
        base_token(),
        quote_token(),
        market_config(2, 1, 2, 1_000).word(),
    )]]);
    let in_2 = |tick, is_bid, amount, pos| {
        let word = Word {
            market: 2,
            ..Word::new(tick, is_bid, amount, pos)
        };
        placed(carol(), word.word())
    };
    // Market 2 (the same pair at 1,000 ppm) holds market 1's band (a bid at 0.99, an ask at 1.01, 1e9 each): the same depth, 990 USD.
    chain.ok(&[
        vec![in_2(P099, true, 1_000_000_000, 1)],
        vec![in_2(P101, false, 1_000_000_000, 2)],
    ]);
    let tie = usd_price(&chain.state, TokenId(1), &settings(900))
        .unwrap()
        .unwrap();
    assert!(matches!(
        tie.source,
        UsdSource::Market {
            market: MarketId(1),
            ..
        }
    ));
    // One more bid of 1e8 at 1 in market 2: its mid moves to (1 + 1.01) / 2 = 1.005 and its bid side to 990,000,000
    // + 100,000,000 = 1,090 USD, its depth to min(1,090, 1,010) = 1,010 USD: market 2 is the deepest.
    chain.ok(&[vec![in_2(P1, true, 100_000_000, 3)]]);
    let deeper = usd_price(&chain.state, TokenId(1), &settings(900))
        .unwrap()
        .unwrap();
    assert_eq!(
        deeper.source,
        UsdSource::Market {
            market: MarketId(2),
            depth: r(1_010, 1)
        }
    );
    assert_eq!(deeper.per_wei, r(1_005, 1_000_000_000));
}

/// Spec: ALGORITHMS 4 (a token whose decimals are unknown is no stablecoin S of any candidate, and any USD amount that
/// divides by its 10^decimals is none); SYNC 5.3
#[test]
fn unknown_decimals_give_no_usd_amount() {
    let mut chain = x_over_s();
    let x = usd_price(&chain.state, TokenId(1), &settings(900))
        .unwrap()
        .unwrap();
    // X's own decimals unknown: its per-wei price stands, its per-token price is none.
    set_decimals(&mut chain, 1, None);
    assert_eq!(
        usd_price(&chain.state, TokenId(1), &settings(900)).unwrap(),
        Some(x.clone())
    );
    assert_eq!(x.per_token_of(&chain.state, TokenId(1)).unwrap(), None);
    // S's decimals unknown: S has no price, and no market is X's candidate.
    set_decimals(&mut chain, 2, None);
    assert_eq!(
        usd_price(&chain.state, TokenId(2), &settings(900)).unwrap(),
        None
    );
    assert_eq!(
        usd_price(&chain.state, TokenId(1), &settings(900)).unwrap(),
        None
    );
}

/// Spec: ALGORITHMS 4 (step 3: the resting bids with `P(t) ≥ M × (1 − b)` count: one at exactly the band's edge)
#[test]
fn a_bid_at_the_bands_edge_counts() {
    let mut chain = x_over_s();
    // M = 1, b = 2 %: a bid of 1e8 at exactly 0.98 (d = 37, j = 880,000) adds quoteDown(1e8, 0.98) = 98,000,000 S wei:
    // the bid side is 1,088 USD, the depth min(1,088, 1,010) = 1,010.
    place(&mut chain, carol(), 34_180_000, true, 100_000_000, 4);
    let x = usd_price(&chain.state, TokenId(1), &settings(900))
        .unwrap()
        .unwrap();
    assert_eq!(
        x.source,
        UsdSource::Market {
            market: MarketId(1),
            depth: r(1_010, 1)
        }
    );
}

/// Spec: ALGORITHMS 4 (a stablecoin whose decimals are unknown is no S of any candidate: with a floor of 0, the other
/// stablecoin's market of depth 0 gives the price, never the lower id's whose stablecoin's decimals are unknown); CONFIG
/// 4 (`usd_depth_floor_usd` from 0)
#[test]
fn a_stablecoin_of_unknown_decimals_is_no_candidate_even_at_a_floor_of_0() {
    let mut chain = x_over_s();
    // Stablecoin S2 (token 3, 6 decimals) and market 2, X/S2, holding one ask of 1e9 at 1.5: its mid 1.5, its bid
    // side empty, its depth 0.
    let s2 = Address::repeat_byte(0xc3);
    chain.ok(&[vec![market_listed(
        2,
        base_token(),
        s2,
        market_config(2, 1, 3, 300).word(),
    )]]);
    set_decimals(&mut chain, 3, Some(6));
    let ask = Word {
        market: 2,
        ..Word::new(P15, false, 1_000_000_000, 1)
    };
    chain.ok(&[vec![placed(bob(), ask.word())]]);
    set_decimals(&mut chain, 2, None);
    let both = UsdSettings {
        stablecoins: BTreeSet::from([quote_token(), s2]),
        band_bps: 200,
        depth_floor_usd: 0,
        include_proprietary: false,
    };
    let x = usd_price(&chain.state, TokenId(1), &both).unwrap().unwrap();
    // Market 1's stablecoin has no decimals: market 2 gives 1.5 / 10^6 per wei.
    assert_eq!(
        x.source,
        UsdSource::Market {
            market: MarketId(2),
            depth: r(0, 1)
        }
    );
    assert_eq!(x.per_wei, r(15, 10_000_000));
}

/// Spec: ALGORITHMS 1.1, 4 (step 3: a side's value is exact, whatever its size: two bids and two asks of 2^255 at P = 1
/// are 2^256 S wei a side, a depth of 2^256 / 10^6 USD; step 5: M = 1)
#[test]
fn a_depth_past_256_bits_is_exact() {
    let mut chain = listed();
    let subs = [
        (0, P1, 0, 1, true),
        (1, P1, 0, 1, true),
        (2, P1, 0, 1, false),
        (3, P1, 0, 1, false),
    ];
    let bases = settlement_word(&[(0, 1), (1, 1), (2, 1), (3, 1)]);
    let post = batch_updated(
        alice(),
        batch_packed(0, 0b1111, 3, 1, 1),
        main_word(&subs),
        bases,
    );
    chain.ok(&[vec![post]]);
    let key = (MarketId(1), VersionNo(1), alice(), Slot(3));
    set_opens_for_test(&mut chain.state, key, [Some(U256::from(1u8) << 255); 4]);
    let x = usd_price(&chain.state, TokenId(1), &settings(1_000))
        .unwrap()
        .unwrap();
    let side = BigInt::from(BigUint::from(2u8).pow(256));
    let depth = Rational::new(side, BigUint::from(1_000_000u32)).unwrap();
    let source = UsdSource::Market {
        market: MarketId(1),
        depth,
    };
    assert_eq!((x.per_wei, x.source), (r(1, 1_000_000), source));
}
