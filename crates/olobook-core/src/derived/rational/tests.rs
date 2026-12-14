//! Tests of exact rationals and their decimal strings (ALGORITHMS.md 1.1, 1.4; API.md 1.2).

use num_bigint::{BigInt, BigUint};

use super::Rational;

fn r(num: i64, den: u64) -> Rational {
    Rational::new(BigInt::from(num), BigUint::from(den)).unwrap()
}

/// Spec: ALGORITHMS 1.1 (floor toward −∞ also for negatives; ceil the least integer at or above)
#[test]
fn floor_and_ceil_round_toward_their_sides() {
    assert_eq!(r(7, 2).floor().unwrap(), BigInt::from(3));
    assert_eq!(r(-7, 2).floor().unwrap(), BigInt::from(-4));
    assert_eq!(r(-6, 2).floor().unwrap(), BigInt::from(-3));
    assert_eq!(r(7, 2).ceil().unwrap(), BigInt::from(4));
    assert_eq!(r(-7, 2).ceil().unwrap(), BigInt::from(-3));
}

/// Spec: ALGORITHMS 1.1 (exact rationals: equal values compare equal whatever their form); 9.1 (`0.00083421` is
/// 0.083421 %, floored to 8 places)
#[test]
fn values_compare_and_floor_to_places() {
    assert_eq!(r(1, 2), r(3, 6));
    assert!(r(-1, 3) < r(0, 1));
    assert!(r(2, 3) > r(5, 8));
    // 83,421 / 10^8 floored to 8 places; one more wei of numerator below the next step changes nothing.
    assert_eq!(
        r(83_421, 100_000_000).floor_decimal(8).unwrap(),
        "0.00083421"
    );
    assert_eq!(
        r(834_219, 1_000_000_000).floor_decimal(8).unwrap(),
        "0.00083421"
    );
    assert_eq!(r(-1, 3).floor_decimal(2).unwrap(), "-0.34");
    assert_eq!(r(15, 4).floor_decimal(0).unwrap(), "3");
    assert!(r(1, 1).div(&r(0, 1)).is_err());
}

/// Spec: ALGORITHMS 1.1 (`round_half_even(x, k)`: ties to even)
#[test]
fn round_half_even_breaks_ties_to_even() {
    assert_eq!(r(5, 2).round_half_even(0).unwrap(), "2");
    assert_eq!(r(7, 2).round_half_even(0).unwrap(), "4");
    assert_eq!(r(1251, 1000).round_half_even(2).unwrap(), "1.25");
    assert_eq!(r(1255, 1000).round_half_even(2).unwrap(), "1.26");
    assert_eq!(r(1245, 1000).round_half_even(2).unwrap(), "1.24");
    assert_eq!(r(-5, 2).round_half_even(0).unwrap(), "-2");
}
