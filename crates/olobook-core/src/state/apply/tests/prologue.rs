//! The block prologue (EVENTS.md 8) and the formulas it and the epilogue use (ALGORITHMS.md 2, 8.2, 9.2, 11.2).
//! P1 is tick 34,200,000 (P = 1: decade 38, mantissa 100,000) and P2 is 34,300,000 (P = 2: mantissa 200,000).

use alloy_primitives::U256;
use num_bigint::BigUint;

use super::logs::*;
use super::market::listed;
use super::pool::{P1, P2};
use crate::protocol::ids::{MarketId, Pos, Tick, TokenId, VersionNo};
use crate::state::formulas::hosting::Valuation;
use crate::state::formulas::price::{floor_times, mid};
use crate::state::types::{Decimal, SvtReference};

fn svt(chain: &Chain, pos: u32) -> Option<SvtReference> {
    chain
        .state
        .book()
        .position((MarketId(1), VersionNo(1), Pos(pos)))
        .unwrap()
        .svt
        .clone()
}

/// Asks of 1,500,000 at P1 and 1,000,000 at P2, placed in block 101.
fn two_asks() -> Chain {
    let mut chain = listed();
    chain.ok(&[vec![
        placed(alice(), Word::new(P1, false, 1_500_000, 1).word()),
        placed(alice(), Word::new(P2, false, 1_000_000, 2).word()),
    ]]);
    chain
}

/// Spec: ALGORITHMS 8.2 (a bid of 2,000,000 walks 1,500,000 at P1 and 500,000 at P2: best tick P1, walk base
/// 2,000,000, walk quote 2,500,000 as num 1.5e11 + 1e11 over 10^5, exp = 43 − 38); EVENTS 8 (from the state at the end
/// of the previous block)
#[test]
fn a_placements_reference_walks_the_opposite_side() {
    let mut chain = listed();
    chain.ok(&[vec![
        placed(alice(), Word::new(P1, false, 1_500_000, 1).word()),
        placed(alice(), Word::new(P2, false, 1_000_000, 2).word()),
        placed(bob(), Word::new(P2, true, 2_000_000, 3).word()),
    ]]);
    // The asks of the same block are no part of the bid's book: none.
    assert_eq!(svt(&chain, 3), None);
    chain.ok(&[vec![placed(
        bob(),
        Word::new(P2, true, 2_000_000, 4).word(),
    )]]);
    let expected = SvtReference {
        best_tick: Tick(P1),
        walk_base: U256::from(2_000_000u32),
        walk_quote: Decimal {
            num: BigUint::from(250_000_000_000u64),
            exp: 5,
        },
    };
    // The resting bid at pos 3 is on the bid's own side: not walked.
    assert_eq!(svt(&chain, 4), Some(expected));
}

/// Spec: ALGORITHMS 8.1 (a Modified clears the order's reference for good)
#[test]
fn a_modify_clears_the_reference() {
    let mut chain = two_asks();
    chain.ok(&[vec![placed(
        bob(),
        Word::new(P1, true, 2_000_000, 3).word(),
    )]]);
    assert!(svt(&chain, 3).is_some());
    let modify = Word {
        old_tick: P1,
        ..Word::new(P1, true, 1_000_000, 3)
    };
    chain.ok(&[vec![modified(bob(), modify.word())]]);
    assert_eq!(svt(&chain, 3), None);
}

/// Spec: EVENTS 8 (each whole hour reached writes every owner's value per market; the rows before H − 23h go);
/// ALGORITHMS 9.2 (an ask of 2,000,000 at P = 1 is worth quoteDown(2,000,000) = 2,000,000; rows of 0 are not written)
#[test]
fn hourly_values() {
    let mut chain = listed();
    chain.ok(&[vec![placed(
        alice(),
        Word::new(P1, false, 2_000_000, 1).word(),
    )]]);
    // T0 = 1,700,000,000 is 472,222 hours and 800 s: the next whole hour H is T0 + 2,800.
    let hour = T0 + 2_800;
    chain.waited = 2_800;
    chain.ok(&[vec![]]);
    let rows: Vec<_> = chain
        .state
        .hourly()
        .map(|(key, value)| (*key, *value))
        .collect();
    assert_eq!(
        rows,
        vec![((alice(), MarketId(1), hour), U256::from(2_000_000u32))]
    );
    // 30 hours on: the 24 whole hours up to the last are written, the first one is gone.
    chain.waited += 30 * 3_600;
    chain.ok(&[vec![]]);
    // Each is the ask's value from the state before it: still 2,000,000.
    let rows: Vec<_> = chain
        .state
        .hourly()
        .map(|(key, value)| (*key, *value))
        .collect();
    let last = hour + 30 * 3_600;
    let expected: Vec<_> = (0..24)
        .map(|k| {
            let key = (alice(), MarketId(1), last - (23 - k) * 3_600);
            (key, U256::from(2_000_000u32))
        })
        .collect();
    assert_eq!(rows, expected);
}

/// Spec: ALGORITHMS 2 (the mid: the average of the resting tops; else the last price; else one side's top), 11.2 (a
/// transfer of the base valued at floor(amount × V), of the quote at its amount, of another token at none)
#[test]
fn mids_and_valuations() {
    let mut chain = two_asks();
    // Only asks rest: the mid is the ask top's price, P1 = 1.
    let one = mid(&chain.state, MarketId(1)).unwrap().unwrap();
    assert_eq!(
        floor_times(U256::from(1_000u32), &one),
        Ok(Some(U256::from(1_000u32)))
    );
    chain.ok(&[vec![placed(
        bob(),
        Word::new(34_100_000, true, 2_000_000, 3).word(),
    )]]);
    // A resting bid at 34,100,000 (decade 37, mantissa 900,000: P = 0.9) and the ask at P1: the mid is 0.95.
    let both = mid(&chain.state, MarketId(1)).unwrap().unwrap();
    assert_eq!(
        floor_times(U256::from(1_000u32), &both),
        Ok(Some(U256::from(950u32)))
    );
    let broker = crate::state::types::Broker {
        clone: alice(),
        owner: bob(),
        paused: false,
        strategy: None,
        home_market_id: Some(MarketId(1)),
        home_tick: Some(Tick(P2)),
        unknown_transfers: 0,
        created_block: 100,
        created_time: T0,
    };
    let valuation = Valuation::of(&chain.state, &broker).unwrap().unwrap();
    assert_eq!(
        valuation.value(TokenId(1), U256::from(1_001u32)),
        Ok(Some(U256::from(950u32)))
    );
    assert_eq!(
        valuation.value(TokenId(2), U256::from(1_001u32)),
        Ok(Some(U256::from(1_001u32)))
    );
    assert_eq!(valuation.value(TokenId(9), U256::from(1_001u32)), Ok(None));
    // Without a mid (an empty market), P(home_tick).
    assert_eq!(mid(&listed().state, MarketId(1)), Ok(None));
    let empty = Valuation::of(&listed().state, &broker).unwrap().unwrap();
    assert_eq!(
        empty.value(TokenId(1), U256::from(3u8)),
        Ok(Some(U256::from(6u8)))
    );
}
