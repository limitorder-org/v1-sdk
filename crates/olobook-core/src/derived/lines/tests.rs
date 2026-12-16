//! Price lines (ALGORITHMS.md 5), worked out by hand on market 1 (P1 is P = 1, P2 is P = 2): blocks are 12 seconds
//! apart, so each block's time is known before it is applied.

use num_bigint::{BigInt, BigUint};

use super::*;
use crate::derived::fixtures::*;
use crate::protocol::ids::MarketId;
use crate::state::test_support::logs::*;

fn r(num: i64, den: u64) -> Rational {
    Rational::new(BigInt::from(num), BigUint::from(den)).unwrap()
}

/// A take at P = 1, a day's wait, then a take at P = 2 in the last block: start = now − 86,400 is 24 seconds after
/// the first take.
fn two_takes() -> Chain {
    let mut chain = listed();
    place(&mut chain, bob(), P1, false, 1_000_000, 2);
    take(&mut chain, alice(), true, 2, 1_000, 1_000, 1);
    wait(&mut chain, 86_400);
    place(&mut chain, bob(), P2, false, 1_000_000, 3);
    take(&mut chain, alice(), true, 3, 1_000, 2_000, 1);
    chain
}

/// Spec: ALGORITHMS 5 (segment k covers `(start + (k − 1) × L, start + k × L]`; a segment with no take carries the
/// previous value; the first previous value is the latest take at or before start, here the window's before; the
/// spark is 36 segments of 40 min, the 1H chart 240 of 15 s)
#[test]
fn segments_carry_the_last_price_forward() {
    let chain = two_takes();
    let spark = price_line(&chain.state, &[MarketId(1)], LineKind::Spark)
        .unwrap()
        .unwrap();
    // The second take is at now, the end of segment 36; the first is before start.
    let mut expected = vec![Some(r(1, 1)); 35];
    expected.push(Some(r(2, 1)));
    assert_eq!(spark, expected);
    let hour = price_line(&chain.state, &[MarketId(1)], LineKind::Chart1H)
        .unwrap()
        .unwrap();
    assert_eq!(hour.len(), 240);
    assert_eq!(
        (hour[0].clone(), hour[239].clone()),
        (Some(r(1, 1)), Some(r(2, 1)))
    );
    assert!(hour[..239].iter().all(|v| *v == Some(r(1, 1))));
}

/// Spec: ALGORITHMS 5 (segments before any value have none; a line with fewer than two values is not drawn)
#[test]
fn a_line_of_fewer_than_two_values_is_not_drawn() {
    let mut chain = listed();
    assert_eq!(
        price_line(&chain.state, &[MarketId(1)], LineKind::HoverCard).unwrap(),
        None
    );
    place(&mut chain, bob(), P1, false, 1_000_000, 2);
    take(&mut chain, alice(), true, 2, 1_000, 1_000, 1);
    // One take, at now: only the last of the 96 segments has a value.
    assert_eq!(
        price_line(&chain.state, &[MarketId(1)], LineKind::HoverCard).unwrap(),
        None
    );
    // A block 15 minutes later: the take now ends segment 95, and 96 carries it.
    wait(&mut chain, 900 - 12);
    chain.ok(&[]);
    let line = price_line(&chain.state, &[MarketId(1)], LineKind::HoverCard)
        .unwrap()
        .unwrap();
    assert_eq!(line.iter().filter(|v| v.is_some()).count(), 2);
    assert_eq!(
        (line[94].clone(), line[95].clone()),
        (Some(r(1, 1)), Some(r(1, 1)))
    );
}
