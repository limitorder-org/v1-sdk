//! Exact prices (ALGORITHMS.md 1.1: `P(t)` and rationals built from them, never floating point) and a market's mid
//! (ALGORITHMS.md 2).

use alloy_primitives::U256;
use num_bigint::BigUint;
use num_traits::{CheckedAdd, CheckedDiv, CheckedMul};

use crate::protocol::error::ArithmeticError;
use crate::protocol::grid;
use crate::protocol::ids::{MarketId, Tick};
use crate::state::deployment::DeploymentState;
use crate::state::types::WindowTake;

/// The power of ten under every price: `P(t) = m × 10^d / 10^43`.
pub(crate) const PRICE_SCALE: u32 = 43;

/// An exact non-negative rational `num / den`, `den > 0`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Ratio {
    pub(crate) num: BigUint,
    pub(crate) den: BigUint,
}

/// A 256-bit amount as an unbounded integer.
pub(crate) fn big(value: U256) -> BigUint {
    BigUint::from_bytes_be(&value.to_be_bytes::<32>())
}

/// An unbounded integer as a 256-bit amount; none when it does not fit.
pub(crate) fn fits(value: &BigUint) -> Option<U256> {
    let bytes = value.to_bytes_be();
    (bytes.len() <= 32).then(|| U256::from_be_slice(&bytes))
}

/// An unbounded integer that must fit 256 bits.
pub(crate) fn narrow(value: &BigUint, op: &'static str) -> Result<U256, ArithmeticError> {
    fits(value).ok_or(ArithmeticError { op })
}

/// `10^exp`.
pub(crate) fn pow10(exp: u32) -> BigUint {
    BigUint::from(10u8).pow(exp)
}

/// `a × b`. Unbounded: `None` never comes, but the arithmetic stays checked (CONTRIBUTING.md R18).
pub(crate) fn mul(a: &BigUint, b: &BigUint, op: &'static str) -> Result<BigUint, ArithmeticError> {
    a.checked_mul(b).ok_or(ArithmeticError { op })
}

/// `a + b`, as [`mul`].
pub(crate) fn add(a: &BigUint, b: &BigUint, op: &'static str) -> Result<BigUint, ArithmeticError> {
    a.checked_add(b).ok_or(ArithmeticError { op })
}

/// `P(t) = (100,000 + j) × 10^d / 10^43` (OLO_INDEXING notation).
pub(crate) fn price(t: Tick) -> Result<Ratio, ArithmeticError> {
    let p = grid::price(t);
    Ok(Ratio {
        num: mul(&BigUint::from(p.mantissa), &pow10(p.decade), "a price")?,
        den: pow10(PRICE_SCALE),
    })
}

/// `(P(a) + P(b)) / 2`: the average of two prices (ALGORITHMS.md 1.1).
pub(crate) fn average(a: Tick, b: Tick) -> Result<Ratio, ArithmeticError> {
    let (a, b) = (price(a)?, price(b)?);
    // Both are over 10^43.
    Ok(Ratio {
        num: add(&a.num, &b.num, "a mid")?,
        den: mul(&a.den, &BigUint::from(2u8), "a mid")?,
    })
}

/// `floor(amount × r)`, unbounded.
pub(crate) fn floor_of(amount: &BigUint, r: &Ratio) -> Result<BigUint, ArithmeticError> {
    let op = "floor(amount × price)";
    let product = mul(amount, &r.num, op)?;
    product.checked_div(&r.den).ok_or(ArithmeticError { op })
}

/// `floor(amount × r)`; none when it does not fit 256 bits (ALGORITHMS.md 11.2).
pub(crate) fn floor_times(amount: U256, r: &Ratio) -> Result<Option<U256>, ArithmeticError> {
    Ok(fits(&floor_of(&big(amount), r)?))
}

/// A market's best resting bid and ask over every version (ALGORITHMS.md 2; STATE.md 5.2).
pub(crate) fn resting_tops(
    state: &DeploymentState,
    market: MarketId,
) -> (Option<Tick>, Option<Tick>) {
    let top = |is_bid| {
        state
            .levels(market, is_bid)
            .find(|(_, level)| !level.resting.is_empty())
            .map(|((_, _, tick), _)| *tick)
    };
    (top(true), top(false))
}

/// The best resting bid and ask over several markets' books together: a pair's merged book (ALGORITHMS.md 2).
pub(crate) fn resting_tops_over(
    state: &DeploymentState,
    markets: &[MarketId],
) -> (Option<Tick>, Option<Tick>) {
    let mut tops: (Option<Tick>, Option<Tick>) = (None, None);
    for market in markets {
        let (bid, ask) = resting_tops(state, *market);
        tops.0 = tops.0.max(bid);
        tops.1 = match (tops.1, ask) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
    }
    tops
}

/// A market's latest take, any version (ALGORITHMS.md 2, "Last price"): its window's newest, or the last one the
/// window dropped (STATE.md 4.1).
pub(crate) fn last_take(state: &DeploymentState, market: MarketId) -> Option<&WindowTake> {
    let window = state.book().window(market)?;
    window.takes.back().or(window.before.as_ref())
}

/// The latest take over several markets, by log position: a pair's (ALGORITHMS.md 2).
pub(crate) fn last_take_over<'a>(
    state: &'a DeploymentState,
    markets: &[MarketId],
) -> Option<&'a WindowTake> {
    markets
        .iter()
        .filter_map(|market| last_take(state, *market))
        .max_by_key(|take| take.ordinal)
}

/// A market's mid (ALGORITHMS.md 2): the average of the resting tops when both exist; else the last price; else the
/// one resting side's top; else none.
pub(crate) fn mid(
    state: &DeploymentState,
    market: MarketId,
) -> Result<Option<Ratio>, ArithmeticError> {
    mid_over(state, &[market])
}

/// The mid of several markets' books together (ALGORITHMS.md 2: a pair's mid is computed as a market's, over the
/// union of its markets' books).
pub(crate) fn mid_over(
    state: &DeploymentState,
    markets: &[MarketId],
) -> Result<Option<Ratio>, ArithmeticError> {
    match resting_tops_over(state, markets) {
        (Some(bid), Some(ask)) => average(bid, ask).map(Some),
        (bid, ask) => last_take_over(state, markets)
            .map(|take| take.last_tick)
            .or(bid)
            .or(ask)
            .map(price)
            .transpose(),
    }
}
