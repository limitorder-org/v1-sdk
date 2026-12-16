//! Checked arithmetic on exact unbounded integers for the engine's selections and bounds (OLO_INDEXING 3: the exact
//! sum `Σ amount × m × 10^d` over 10^43, wider than 256 bits at the highest decades), every operation a method that
//! names its failure (CONTRIBUTING.md R18), as `derived::rational` does.

use alloy_primitives::U256;
use num_bigint::BigUint;
use num_traits::{CheckedAdd, CheckedDiv, CheckedMul, CheckedSub};

use crate::protocol::error::ArithmeticError;
use crate::protocol::grid::price;
use crate::protocol::ids::Tick;

fn checked<T>(value: Option<T>, op: &'static str) -> Result<T, ArithmeticError> {
    value.ok_or(ArithmeticError { op })
}

/// `a + b`.
pub(crate) fn add(a: &BigUint, b: &BigUint) -> Result<BigUint, ArithmeticError> {
    checked(a.checked_add(b), "engine add")
}

/// `a × b`.
pub(crate) fn mul(a: &BigUint, b: &BigUint) -> Result<BigUint, ArithmeticError> {
    checked(a.checked_mul(b), "engine mul")
}

/// `floor(a / b)`, refused for `b = 0`.
pub(crate) fn div(a: &BigUint, b: &BigUint) -> Result<BigUint, ArithmeticError> {
    checked(a.checked_div(b), "engine div")
}

/// `ceil(a / b)`, refused for `b = 0`.
pub(crate) fn ceil_div(a: &BigUint, b: &BigUint) -> Result<BigUint, ArithmeticError> {
    let q = div(a, b)?;
    if mul(&q, b)? == *a {
        Ok(q)
    } else {
        add(&q, &one())
    }
}

/// `max(a − b, 0)`.
pub(crate) fn sub_or_zero(a: &BigUint, b: &BigUint) -> BigUint {
    a.checked_sub(b).unwrap_or_default()
}

/// 1.
pub(crate) fn one() -> BigUint {
    BigUint::from(1u8)
}

/// 10^e.
pub(crate) fn pow10(e: u32) -> BigUint {
    BigUint::from(10u8).pow(e)
}

/// A U256 as an unbounded integer.
pub(crate) fn big(v: U256) -> BigUint {
    BigUint::from_bytes_be(&v.to_be_bytes::<32>())
}

/// An unbounded integer as a U256, refused past 256 bits.
pub(crate) fn to_u256(v: &BigUint) -> Result<U256, ArithmeticError> {
    let bytes = v.to_bytes_be();
    checked(
        (bytes.len() <= 32).then(|| U256::from_be_slice(&bytes)),
        "engine u256",
    )
}

/// `m × 10^d`: P(t) × 10^43.
pub(crate) fn price_num(tick: Tick) -> Result<BigUint, ArithmeticError> {
    let p = price(tick);
    mul(&BigUint::from(p.mantissa), &pow10(p.decade))
}

/// 10^43, the prices' denominator.
pub(crate) fn price_den() -> BigUint {
    pow10(43)
}
