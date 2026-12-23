//! Exact signed rationals for the derived numbers (ALGORITHMS.md 1.1: integers are unbounded, prices and ratios are
//! exact rationals `n / d`, nothing is floating point; `floor`, `ceil` and `round_half_even` are the only roundings),
//! and their decimal strings (ALGORITHMS.md 1.4; API.md 1.2: a rational leaves the service as a decimal string
//! floored to a stated number of places).

use alloy_primitives::U256;
use num_bigint::{BigInt, BigUint, Sign};
use num_traits::{CheckedDiv, CheckedMul, CheckedSub, Zero};
use std::cmp::Ordering;

use crate::protocol::error::ArithmeticError;
use crate::state::formulas::price::{Ratio, big};

/// An exact rational `num / den` with `den > 0`. Not kept reduced: equality and order compare the values.
#[derive(Clone, Debug)]
pub struct Rational {
    num: BigInt,
    den: BigUint,
}

fn checked<T>(value: Option<T>, op: &'static str) -> Result<T, ArithmeticError> {
    value.ok_or(ArithmeticError { op })
}

/// `−n`, by its sign: an unbounded integer's negation never fails.
fn negate(n: &BigInt) -> BigInt {
    let (sign, magnitude) = n.clone().into_parts();
    let flipped = match sign {
        Sign::Minus => Sign::Plus,
        Sign::NoSign => Sign::NoSign,
        Sign::Plus => Sign::Minus,
    };
    BigInt::from_biguint(flipped, magnitude)
}

/// `10^exp` as an unbounded integer.
fn pow10(exp: u32) -> BigUint {
    BigUint::from(10u8).pow(exp)
}

/// `10^decimals` as a rational: a whole token's wei.
pub(crate) fn ten_to(decimals: u8) -> Rational {
    Rational::integer(BigInt::from(pow10(u32::from(decimals))))
}

impl Rational {
    /// `num / den`; a zero denominator is an error.
    pub fn new(num: BigInt, den: BigUint) -> Result<Self, ArithmeticError> {
        if den.is_zero() {
            return Err(ArithmeticError {
                op: "a rational over 0",
            });
        }
        Ok(Self { num, den })
    }

    /// The integer `n`.
    pub fn integer(n: impl Into<BigInt>) -> Self {
        Self {
            num: n.into(),
            den: BigUint::from(1u8),
        }
    }

    /// A 256-bit amount.
    pub fn amount(value: U256) -> Self {
        Self::integer(BigInt::from(big(value)))
    }

    /// The state layer's non-negative ratio (a price, a mid).
    pub(crate) fn of_ratio(ratio: &Ratio) -> Self {
        Self {
            num: BigInt::from(ratio.num.clone()),
            den: ratio.den.clone(),
        }
    }

    /// The numerator.
    pub fn numer(&self) -> &BigInt {
        &self.num
    }

    /// The denominator, above 0.
    pub fn denom(&self) -> &BigUint {
        &self.den
    }

    fn den_signed(&self) -> BigInt {
        BigInt::from(self.den.clone())
    }

    /// `self + other`.
    pub fn add(&self, other: &Self) -> Result<Self, ArithmeticError> {
        let op = "a rational sum";
        let left = checked(self.num.checked_mul(&other.den_signed()), op)?;
        let right = checked(other.num.checked_mul(&self.den_signed()), op)?;
        Ok(Self {
            num: checked(left.checked_add(&right), op)?,
            den: checked(self.den.checked_mul(&other.den), op)?,
        })
    }

    /// `self − other`.
    pub fn sub(&self, other: &Self) -> Result<Self, ArithmeticError> {
        self.add(&other.neg())
    }

    /// `−self`.
    pub fn neg(&self) -> Self {
        Self {
            num: negate(&self.num),
            den: self.den.clone(),
        }
    }

    /// `self × other`.
    pub fn mul(&self, other: &Self) -> Result<Self, ArithmeticError> {
        let op = "a rational product";
        Ok(Self {
            num: checked(self.num.checked_mul(&other.num), op)?,
            den: checked(self.den.checked_mul(&other.den), op)?,
        })
    }

    /// `self / other`; dividing by 0 is an error.
    pub fn div(&self, other: &Self) -> Result<Self, ArithmeticError> {
        let op = "a rational quotient";
        if other.num.is_zero() {
            return Err(ArithmeticError { op });
        }
        let num = checked(self.num.checked_mul(&other.den_signed()), op)?;
        let den = checked(self.den_signed().checked_mul(&other.num), op)?;
        // Keep the denominator positive: the sign moves to the numerator.
        let (sign, magnitude) = den.into_parts();
        let num = if sign == Sign::Minus {
            negate(&num)
        } else {
            num
        };
        Self::new(num, magnitude)
    }

    /// Whether the value is below 0.
    pub fn is_negative(&self) -> bool {
        self.num.sign() == Sign::Minus
    }

    /// Whether the value is 0.
    pub fn is_zero(&self) -> bool {
        self.num.is_zero()
    }

    /// `floor(x)`: the greatest integer at or below the value, toward −∞ for negatives too (ALGORITHMS.md 1.1).
    pub fn floor(&self) -> Result<BigInt, ArithmeticError> {
        let op = "a floor";
        let den = self.den_signed();
        // Truncating division rounds toward 0; a negative value with a remainder is one below it.
        let quotient = checked(self.num.checked_div(&den), op)?;
        let back = checked(quotient.checked_mul(&den), op)?;
        if back != self.num && self.is_negative() {
            checked(quotient.checked_sub(&BigInt::from(1u8)), op)
        } else {
            Ok(quotient)
        }
    }

    /// `ceil(x)`: the least integer at or above the value (ALGORITHMS.md 1.1).
    pub fn ceil(&self) -> Result<BigInt, ArithmeticError> {
        Ok(negate(&self.neg().floor()?))
    }

    /// `floor(x)` as an amount; a negative value or one past 256 bits is an error.
    pub fn floor_amount(&self) -> Result<U256, ArithmeticError> {
        let op = "a floored amount";
        let (sign, magnitude) = self.floor()?.into_parts();
        if sign == Sign::Minus {
            return Err(ArithmeticError { op });
        }
        crate::state::formulas::price::narrow(&magnitude, op)
    }

    /// The value floored to `places` decimal places, written with exactly that many digits after the point and a
    /// leading `-` when negative (API.md 1.2: rationals are decimal strings floored to the places stated).
    pub fn floor_decimal(&self, places: u8) -> Result<String, ArithmeticError> {
        let scaled = self.mul(&Self::integer(BigInt::from(pow10(u32::from(places)))))?;
        decimal(&scaled.floor()?, places)
    }

    /// `round_half_even(x, k)`: the value to `places` decimal places, ties to even (ALGORITHMS.md 1.1; for display
    /// strings only, 1.4).
    pub fn round_half_even(&self, places: u8) -> Result<String, ArithmeticError> {
        let op = "a rounding";
        let scaled = self.mul(&Self::integer(BigInt::from(pow10(u32::from(places)))))?;
        let floor = scaled.floor()?;
        // The part above the floor, doubled, against 1: below rounds down, above rounds up, equal rounds to even.
        let rest = scaled.sub(&Self::integer(floor.clone()))?;
        let doubled = rest.mul(&Self::integer(2u8))?;
        let one = Self::integer(1u8);
        let up = match doubled.cmp(&one) {
            Ordering::Less => false,
            Ordering::Greater => true,
            Ordering::Equal => floor.bit(0),
        };
        let rounded = if up {
            checked(floor.checked_add(&BigInt::from(1u8)), op)?
        } else {
            floor
        };
        decimal(&rounded, places)
    }
}

/// `n / 10^places` written in decimal with exactly `places` digits after the point.
fn decimal(n: &BigInt, places: u8) -> Result<String, ArithmeticError> {
    let op = "a decimal string";
    let sign = if n.sign() == Sign::Minus { "-" } else { "" };
    if places == 0 {
        return Ok(format!("{sign}{}", n.magnitude()));
    }
    let scale = pow10(u32::from(places));
    let whole = checked(n.magnitude().checked_div(&scale), op)?;
    let fraction = checked(
        n.magnitude()
            .checked_sub(&checked(whole.checked_mul(&scale), op)?),
        op,
    )?;
    let width = usize::from(places);
    Ok(format!("{sign}{whole}.{fraction:0>width$}"))
}

impl PartialEq for Rational {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Rational {}

impl PartialOrd for Rational {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Rational {
    #[expect(
        clippy::arithmetic_side_effects,
        reason = "products of unbounded integers never overflow, and an ordering cannot return an error"
    )]
    fn cmp(&self, other: &Self) -> Ordering {
        // a/b against c/d with b, d > 0: a·d against c·b.
        let left = &self.num * other.den_signed();
        let right = &other.num * self.den_signed();
        left.cmp(&right)
    }
}

#[cfg(test)]
mod tests;
