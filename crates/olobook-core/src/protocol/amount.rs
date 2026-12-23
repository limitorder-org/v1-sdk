//! Exact integer arithmetic on amounts (EVENTS.md 1.1: exact integers, rounding only where a function says so;
//! OLO_INDEXING 1.2). Every operation is checked (CONTRIBUTING.md R18): one that would leave 256 bits is an error,
//! never a wrap or a panic, but for the sums and counts EVENTS.md 1.5 holds at their bound ([`held_add`], `held_next`).

use alloy_primitives::{U256, U512};

use crate::protocol::error::{ArithmeticError, UnitsError};

/// The largest q of an order: `toUnits` of an amount below 2^112 needs no more (OLO_INDEXING 1.2).
pub const MAX_Q: u8 = 25;
/// An order stores fewer than 2^30 units (OLO_INDEXING 1.2).
pub const UNITS_LIMIT: u32 = 1 << 30;

/// `a × b`.
pub fn mul(a: U256, b: U256) -> Result<U256, ArithmeticError> {
    a.checked_mul(b).ok_or(ArithmeticError {
        op: "multiplication",
    })
}

/// `10^exp`.
pub fn pow10(exp: u32) -> Result<U256, ArithmeticError> {
    U256::from(10u8)
        .checked_pow(U256::from(exp))
        .ok_or(ArithmeticError { op: "power of ten" })
}

/// `a / b` and `a mod b`, `b` nonzero.
pub fn div_rem(a: U256, b: U256) -> Result<(U256, U256), ArithmeticError> {
    match (a.checked_div(b), a.checked_rem(b)) {
        (Some(q), Some(r)) => Ok((q, r)),
        (None, _) | (_, None) => Err(ArithmeticError {
            op: "division by zero",
        }),
    }
}

/// `a + b` of amounts only the indexing service computes, held at `2^256 − 1` past it (EVENTS.md 1.5): the sum of any
/// number of them does not depend on their order. An amount the book holds too is added with a check instead.
pub fn held_add(a: U256, b: U256) -> U256 {
    // Saturating is the rule itself, not a stand-in for a check.
    a.saturating_add(b)
}

/// The most a count only the indexing service keeps comes to, `2^31 − 1` (EVENTS.md 1.5): what its database column
/// holds.
pub(crate) const MAX_COUNT: u32 = (1 << 31) - 1;

/// One more than `count`, a count only the indexing service keeps, held at `2^31 − 1` (EVENTS.md 1.5).
pub(crate) fn held_next(count: u32) -> u32 {
    // Saturating is the rule itself, not a stand-in for a check.
    count.saturating_add(1).min(MAX_COUNT)
}

/// `a` as a 512-bit integer, for products of amounts and prices that can pass 256 bits (STATE.md 1).
pub fn widen(a: U256) -> U512 {
    let [l0, l1, l2, l3] = a.into_limbs();
    U512::from_limbs([l0, l1, l2, l3, 0, 0, 0, 0])
}

/// `a` back as a 256-bit integer; an error when it does not fit.
pub fn narrow(a: U512, op: &'static str) -> Result<U256, ArithmeticError> {
    match a.into_limbs() {
        [l0, l1, l2, l3, 0, 0, 0, 0] => Ok(U256::from_limbs([l0, l1, l2, l3])),
        _ => Err(ArithmeticError { op }),
    }
}

/// `a × b` in 512 bits.
pub fn mul_wide(a: U512, b: U512) -> Result<U512, ArithmeticError> {
    a.checked_mul(b).ok_or(ArithmeticError {
        op: "multiplication",
    })
}

/// `a + b` in 512 bits.
pub fn add_wide(a: U512, b: U512) -> Result<U512, ArithmeticError> {
    a.checked_add(b).ok_or(ArithmeticError { op: "addition" })
}

/// `10^exp` in 512 bits.
pub fn pow10_wide(exp: u32) -> Result<U512, ArithmeticError> {
    U512::from(10u8)
        .checked_pow(U512::from(exp))
        .ok_or(ArithmeticError { op: "power of ten" })
}

/// `floor(a / b)` and whether it dropped a remainder, `b` nonzero.
pub fn div_wide(a: U512, b: U512) -> Result<(U512, bool), ArithmeticError> {
    match (a.checked_div(b), a.checked_rem(b)) {
        (Some(q), Some(r)) => Ok((q, !r.is_zero())),
        (None, _) | (_, None) => Err(ArithmeticError {
            op: "division by zero",
        }),
    }
}

/// The units of `10^q` an order's amount holds (OLO_INDEXING 1.2: `amount = units × 10^q`, `units < 2^30`,
/// `q ≤ 25`). An amount that is no order's is an error, never a rounded or capped value.
pub fn units_of(amount: U256, q: u8) -> Result<u32, UnitsError> {
    if q > MAX_Q {
        return Err(UnitsError::QAbove25 { q });
    }
    let unit = pow10(u32::from(q)).map_err(|_| UnitsError::QAbove25 { q })?;
    let (units, rest) = div_rem(amount, unit).map_err(|_| UnitsError::QAbove25 { q })?;
    if !rest.is_zero() {
        return Err(UnitsError::NotWholeUnits { q });
    }
    match u32::try_from(units) {
        Ok(units) if units < UNITS_LIMIT => Ok(units),
        Ok(_) | Err(_) => Err(UnitsError::TooManyUnits { q }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Spec: OI 1.2 (the toUnits table: 2^30 is stored at q 1 as 107,374,182 units; 1e19 at q 10 as 1e9)
    #[test]
    fn units_of_order_amounts() {
        assert_eq!(units_of(U256::from(1_073_741_820u64), 1), Ok(107_374_182));
        assert_eq!(
            units_of(U256::from(10_000_000_000_000_000_000u128), 10),
            Ok(1_000_000_000)
        );
        assert_eq!(
            units_of(U256::from(UNITS_LIMIT - 1), 0),
            Ok(UNITS_LIMIT - 1)
        );
        assert_eq!(units_of(U256::ZERO, 25), Ok(0));
    }

    /// Spec: OI 1.2 (q ≤ 25, whole units, fewer than 2^30)
    #[test]
    fn amounts_no_order_holds() {
        assert_eq!(
            units_of(U256::from(UNITS_LIMIT), 0),
            Err(UnitsError::TooManyUnits { q: 0 })
        );
        assert_eq!(
            units_of(U256::from(150u8), 2),
            Err(UnitsError::NotWholeUnits { q: 2 })
        );
        assert_eq!(
            units_of(U256::ZERO, 26),
            Err(UnitsError::QAbove25 { q: 26 })
        );
        assert_eq!(
            units_of(U256::MAX, 0),
            Err(UnitsError::TooManyUnits { q: 0 })
        );
    }
}
