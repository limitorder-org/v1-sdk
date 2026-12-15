//! A placement's Saved vs taking reference (ALGORITHMS.md 8.2): the walk of its size over the opposite side of its
//! market's book, as it stood at the end of the previous block.

use alloy_primitives::U256;
use num_bigint::BigUint;

use crate::protocol::error::ArithmeticError;
use crate::protocol::grid;
use crate::protocol::ids::{MarketId, Tick};
use crate::state::deployment::DeploymentState;
use crate::state::formulas::price::{PRICE_SCALE, add, big, mul, pow10};
use crate::state::types::{Decimal, SvtReference};

/// The walk reads at most this many distinct ticks (ALGORITHMS.md 8.2).
const MAX_LEVELS: usize = 300;

/// The reference of an order of `stored` base wei on `is_bid`'s side of `market` (ALGORITHMS.md 8.2): none when the
/// opposite side is empty.
pub(crate) fn reference(
    state: &DeploymentState,
    market: MarketId,
    is_bid: bool,
    stored: U256,
) -> Result<Option<SvtReference>, ArithmeticError> {
    // A bid walks the asks from the lowest tick up, an ask the bids from the highest down.
    let mut taken: Vec<(Tick, U256)> = Vec::new();
    let mut remaining = stored;
    let mut best = None;
    for ((_, _, tick), level) in state.levels(market, !is_bid).take(MAX_LEVELS) {
        best.get_or_insert(*tick);
        if remaining.is_zero() {
            break;
        }
        let x = remaining.min(level.open);
        if !x.is_zero() {
            taken.push((*tick, x));
        }
        remaining = remaining
            .checked_sub(x)
            .ok_or(ArithmeticError { op: "a walk" })?;
    }
    let Some(best_tick) = best else {
        return Ok(None);
    };
    let walk_base = taken.iter().try_fold(U256::ZERO, |sum, (_, x)| {
        sum.checked_add(*x).ok_or(ArithmeticError {
            op: "a walk's base",
        })
    })?;
    Ok(Some(SvtReference {
        best_tick,
        walk_base,
        walk_quote: walk_quote(&taken)?,
    }))
}

/// `Σ x × P(tick)` as `num / 10^exp`, `exp = max(0, max of (43 − d))` over the levels the walk took, `num = Σ x × (100,000
/// + j) × 10^(d − 43 + exp)` (ALGORITHMS.md 8.2).
fn walk_quote(taken: &[(Tick, U256)]) -> Result<Decimal, ArithmeticError> {
    let op = "a walk's quote";
    // `max(0, 43 − d)`: a decade above 43 needs no power of ten below the point, which is what saturating gives.
    let exp = taken
        .iter()
        .map(|(tick, _)| PRICE_SCALE.saturating_sub(grid::price(*tick).decade))
        .fold(0, u32::max);
    let mut num = BigUint::ZERO;
    for (tick, x) in taken {
        let p = grid::price(*tick);
        // `d − 43 + exp ≥ 0` by the choice of `exp`; the sum below cannot pass u32.
        let power = p
            .decade
            .checked_add(exp)
            .and_then(|sum| sum.checked_sub(PRICE_SCALE))
            .ok_or(ArithmeticError { op })?;
        let term = mul(
            &mul(&big(*x), &BigUint::from(p.mantissa), op)?,
            &pow10(power),
            op,
        )?;
        num = add(&num, &term, op)?;
    }
    Ok(Decimal { num, exp })
}
