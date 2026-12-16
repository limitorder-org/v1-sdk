//! APR (ALGORITHMS.md 9.1): for an owner and a scope (one market, or a pair's markets),
//! `APR = rebate24h × 365 / mean`, `mean = (Σ_h V_h + V_now) / 25`, with `V_h` the hourly values of the last 24 whole
//! hours `H`, `now − 86,400 < H ≤ now` (an hour without a row is 0), and `V_now` the value from the current state
//! (9.2, `state::formulas::hourly`: the book orders' and the flip-pending legs' JIT orders'). No APR when `mean = 0` or
//! without the 24-hour rebate (6, 1.5).

use alloy_primitives::{Address, U256};

use crate::derived::error::DerivedError;
use crate::derived::rational::Rational;
use crate::derived::window::{DAY_SECS, now, start};
use crate::protocol::error::ArithmeticError;
use crate::protocol::ids::MarketId;
use crate::state::DeploymentState;
use crate::state::formulas::hourly::owner_values;

/// The 24 hourly values and the current one (ALGORITHMS.md 9.1).
const SAMPLES: u32 = 25;
/// Days in a year, as 9.1 annualises.
const YEAR_DAYS: u32 = 365;
/// The places an APR is reported to, floored (9.1).
pub const APR_PLACES: u8 = 8;

/// An owner's APR over a scope (ALGORITHMS.md 9.1; API.md 6.4).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Apr {
    /// `rebate24h × 365 / mean`; none when `mean = 0` or the rebate is none.
    pub apr: Option<Rational>,
    /// `(Σ_h V_h + V_now) / 25`, quote wei (`avgLiquidity24h`).
    pub mean: Rational,
    /// `V_now`: the value of the owner's open orders and its JIT orders in the scope now (9.2; `openValue`).
    pub value_now: U256,
}

/// The APR of `owner` over `markets`, with the scope's 24-hour rebate (`rebate_24h`, ALGORITHMS.md 6).
pub fn apr(
    state: &DeploymentState,
    owner: Address,
    markets: &[MarketId],
    rebate_24h: Option<U256>,
) -> Result<Apr, DerivedError> {
    let op = ArithmeticError {
        op: "an APR's mean",
    };
    let now = now(state);
    let from = start(now, DAY_SECS)?;
    let mut sum = U256::ZERO;
    // The whole hours H with now − 86,400 < H ≤ now: the owner's hourly rows in the scope (rows are kept at whole
    // hours only, EVENTS.md 8).
    for ((who, market, hour), value) in state.hourly() {
        if *who == owner && markets.contains(market) && *hour > from && *hour <= now {
            sum = sum.checked_add(*value).ok_or(op)?;
        }
    }
    let current = owner_values(state, owner, now)?;
    let mut value_now = U256::ZERO;
    for market in markets {
        value_now = value_now
            .checked_add(current.get(market).copied().unwrap_or_default())
            .ok_or(op)?;
    }
    let total = sum.checked_add(value_now).ok_or(op)?;
    let mean = Rational::amount(total).div(&Rational::integer(SAMPLES))?;
    let apr = match rebate_24h {
        Some(rebate) if !mean.is_zero() => Some(
            Rational::amount(rebate)
                .mul(&Rational::integer(YEAR_DAYS))?
                .div(&mean)?,
        ),
        Some(_) | None => None,
    };
    Ok(Apr {
        apr,
        mean,
        value_now,
    })
}

#[cfg(test)]
mod tests;
