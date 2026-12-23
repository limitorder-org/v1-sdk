//! APR (ALGORITHMS.md 9.1): for an owner and a scope (one market, or a pair's markets),
//! `APR = rebate24h × 365 / L`, `L = max(mean, Σ_i r_i × O_i / Σ_i r_i)`. `mean = (Σ_h V_h + V_now) / 25`, with `V_h`
//! the hourly values of the last 24 whole hours `H`, `now − 86,400 < H ≤ now` (an hour without a row is 0), and `V_now`
//! the value from the current state (9.2, `state::formulas::hourly`: the book orders' and the flip-pending legs' JIT
//! orders'). `i` runs over the fills `rebate24h` sums (6, `rebates`), `r_i` a fill's rebate, and `O_i` the value, right
//! before the Take that made the fill, of the owner's orders that the take filled, read from the fills' rows (SCHEMA.md
//! 4.2), each order once (OI 3.1). `L = mean` without a rebate or a covered window (1.5). No APR when `L = 0` or
//! without the 24-hour rebate.

use alloy_primitives::{Address, U256};
use num_bigint::{BigInt, BigUint};
use std::collections::BTreeMap;

use crate::derived::coverage::Coverage;
use crate::derived::error::DerivedError;
use crate::derived::rational::Rational;
use crate::derived::rebates::{Scope, fill_base, fill_rebate, rebate_24h};
use crate::derived::window::{DAY_SECS, now, start};
use crate::protocol::amount::held_add;
use crate::protocol::error::ArithmeticError;
use crate::protocol::grid::quote_down;
use crate::state::DeploymentState;
use crate::state::formulas::hourly::owner_values;
use crate::state::formulas::price::{add, big, mul};
use crate::state::rows::{FillRow, RowOrder};

/// The 24 hourly values and the current one (ALGORITHMS.md 9.1).
const SAMPLES: u32 = 25;
/// Days in a year, as 9.1 annualises.
const YEAR_DAYS: u32 = 365;
/// The places an APR is reported to, floored (9.1).
pub const APR_PLACES: u8 = 8;

/// An owner's APR over a scope (ALGORITHMS.md 9.1; API.md 6.4).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Apr {
    /// `rebate24h × 365 / L`; none when `L = 0` or the rebate is none.
    pub apr: Option<Rational>,
    /// The scope's 24-hour rebate (6), which the APR annualises (`rebate24h`); none unless the window is covered (1.5).
    pub rebate_24h: Option<U256>,
    /// `L`, quote wei (`avgLiquidity24h`): the mean, and never less than the value of the orders that earned the
    /// rebates.
    pub avg_liquidity_24h: Rational,
    /// `V_now`: the value of the owner's open orders and its JIT orders in the scope now, held at `2^256 − 1` (9.2;
    /// `openValue`).
    pub value_now: U256,
}

/// The APR of `scope` (ALGORITHMS.md 9.1). `fills` holds every `fills` row the last 24 hours have of the owner's orders
/// in the scope's markets, in any order; rows of another owner or market, or outside the window, are left out. A
/// pair's `L` is not the sum of its markets', so each scope is asked on its own.
pub fn apr(
    state: &DeploymentState,
    scope: &Scope,
    fills: &[FillRow],
    coverage: &Coverage,
) -> Result<Apr, DerivedError> {
    let now = now(state);
    let from = start(now, DAY_SECS)?;
    let rebate_24h = rebate_24h(state, scope, fills, coverage)?;
    let value_now = value_now(state, scope, now)?;
    let mean = mean(state, scope, (from, now), value_now)?;
    // The fills are whole only in a covered window, the one with a 24-hour rebate.
    let earning = match rebate_24h {
        Some(_) => {
            let counted = fills.iter().filter(|f| scope.counts_within(f, from, now));
            earning_value(state, counted)?
        }
        None => None,
    };
    let avg_liquidity_24h = match earning {
        Some(earning) => mean.max(earning),
        None => mean,
    };
    let apr = match rebate_24h {
        Some(rebate) if !avg_liquidity_24h.is_zero() => Some(
            Rational::amount(rebate)
                .mul(&Rational::integer(YEAR_DAYS))?
                .div(&avg_liquidity_24h)?,
        ),
        Some(_) | None => None,
    };
    Ok(Apr {
        apr,
        rebate_24h,
        avg_liquidity_24h,
        value_now,
    })
}

/// `V_now` over the scope's markets (ALGORITHMS.md 9.1, 9.2).
fn value_now(state: &DeploymentState, scope: &Scope, now: u64) -> Result<U256, DerivedError> {
    let current = owner_values(state, scope.owner, now)?;
    let mut value = U256::ZERO;
    for market in &scope.markets {
        value = held_add(value, current.get(market).copied().unwrap_or_default());
    }
    Ok(value)
}

/// `(Σ_h V_h + V_now) / 25` (ALGORITHMS.md 9.1), the hours those of `(from, now]`.
fn mean(
    state: &DeploymentState,
    scope: &Scope,
    (from, now): (u64, u64),
    value_now: U256,
) -> Result<Rational, DerivedError> {
    let op = "an APR's mean";
    let mut sum = BigUint::ZERO;
    // The whole hours H with now − 86,400 < H ≤ now: the owner's hourly rows in the scope (rows are kept at whole
    // hours only, EVENTS.md 8).
    for ((who, market, hour), value) in state.hourly() {
        if *who == scope.owner && scope.markets.contains(market) && *hour > from && *hour <= now {
            sum = add(&sum, &big(*value), op)?;
        }
    }
    let total = add(&sum, &big(value_now), op)?;
    Ok(Rational::integer(BigInt::from(total)).div(&Rational::integer(SAMPLES))?)
}

/// `Σ_i r_i × O_i / Σ_i r_i` over the fills (ALGORITHMS.md 9.1): the value of the orders that earned the rebates,
/// weighted by them; none without a rebate. Both sums are exact (1.1).
fn earning_value<'a>(
    state: &DeploymentState,
    fills: impl Iterator<Item = &'a FillRow>,
) -> Result<Option<Rational>, DerivedError> {
    // Each Take's fills: one log's.
    let mut takes: BTreeMap<(u64, u32), Vec<&FillRow>> = BTreeMap::new();
    for fill in fills {
        let take = (fill.block_number, fill.log_index);
        takes.entry(take).or_default().push(fill);
    }
    let op = "an APR's earning value";
    let (mut weighted, mut weights) = (BigUint::ZERO, BigUint::ZERO);
    for fills in takes.values() {
        let value = big(taken_value(fills)?);
        for fill in fills {
            let rebate = big(fill_rebate(state, fill)?);
            weighted = add(&weighted, &mul(&rebate, &value, op)?, op)?;
            weights = add(&weights, &rebate, op)?;
        }
    }
    if weights == BigUint::ZERO {
        return Ok(None);
    }
    Ok(Some(Rational::new(BigInt::from(weighted), weights)?))
}

/// `O` of one Take's fills (ALGORITHMS.md 9.1): `Σ quoteDown(open, tick)` over the orders it filled, each once, with
/// what the order had open before its first fill of the take, held at `2^256 − 1` (EVENTS.md 1.5).
fn taken_value(fills: &[&FillRow]) -> Result<U256, DerivedError> {
    // An order's first fill of the take is the one of the lowest index: a take may name an order twice (OI 3.1).
    let mut first: BTreeMap<(Address, RowOrder), &FillRow> = BTreeMap::new();
    for fill in fills {
        let held = first.entry((fill.maker, fill.order)).or_insert(fill);
        if fill.sub_index < held.sub_index {
            *held = fill;
        }
    }
    let mut value = U256::ZERO;
    for fill in first.values() {
        // An amount the book held, so it fits 256 bits (EVENTS.md 1.5).
        let open = fill
            .open_after
            .checked_add(fill_base(fill)?)
            .ok_or(ArithmeticError {
                op: "an order's open amount before a fill",
            })?;
        value = held_add(value, quote_down(open, fill.tick)?);
    }
    Ok(value)
}

#[cfg(test)]
mod tests;
