//! Saved vs taking (ALGORITHMS.md 8.3): what `f` base wei of a limit order's fills saved against taking the same size
//! when it was placed, from the reference the reducer kept on the order (8.2, `state::formulas::svt`). The parts are
//! floored to quote wei and shown; `throughBest` and `excluded` are decided on the exact per-unit values, the same for
//! every `f`. An excluded order is left out of every sum: the Rebates summary and the 24h card, which sums each fill
//! of the last 24 hours, null unless that window is covered (1.5).

use alloy_primitives::U256;
use num_bigint::BigInt;

use crate::derived::coverage::Coverage;
use crate::derived::error::DerivedError;
use crate::derived::owed::version_of;
use crate::derived::rational::Rational;
use crate::derived::rebates::{Scope, fill_base};
use crate::derived::window::{DAY_SECS, now, start};
use crate::protocol::error::ArithmeticError;
use crate::state::DeploymentState;
use crate::state::formulas::price::{big, price};
use crate::state::rows::{FillRow, RowOrder};
use crate::state::types::{PoolOrder, SvtReference, Version};

/// The ppm scale of a fee.
const PPM: u32 = 1_000_000;

/// The value of an order's fills against taking (API.md 3.2), quote wei, signed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedVsTaking {
    /// `f × (b − p)` for a bid, `f × (p − b)` for an ask, floored.
    pub spread: BigInt,
    /// `f × (a − b)` for a bid, `f × (b − a)` for an ask, floored.
    pub slippage: BigInt,
    /// `f × a × fee / 10^6`, floored.
    pub fee: BigInt,
    /// The sum of the three floored parts.
    pub total: BigInt,
    /// `s < 0`: placed through the opposite best (a client shows `—` for its spread).
    pub through_best: bool,
    /// `t < 0`: left out of every sum (a client shows `—`).
    pub excluded: bool,
}

impl SavedVsTaking {
    /// The sum of several orders' figures (API.md 6.4 `savedVsTaking24h`, `summary`): the parts of those not excluded
    /// added (ALGORITHMS.md 8.3: an excluded order is left out of every sum), both flags false.
    pub fn sum<'a>(
        items: impl IntoIterator<Item = &'a SavedVsTaking>,
    ) -> Result<Self, DerivedError> {
        let mut out = Self {
            spread: BigInt::ZERO,
            slippage: BigInt::ZERO,
            fee: BigInt::ZERO,
            total: BigInt::ZERO,
            through_best: false,
            excluded: false,
        };
        for item in items.into_iter().filter(|item| !item.excluded) {
            out.spread = add(&out.spread, &item.spread)?;
            out.slippage = add(&out.slippage, &item.slippage)?;
            out.fee = add(&out.fee, &item.fee)?;
            out.total = add(&out.total, &item.total)?;
        }
        Ok(out)
    }
}

/// `a + b` of unbounded integers.
fn add(a: &BigInt, b: &BigInt) -> Result<BigInt, DerivedError> {
    Ok(a.checked_add(b).ok_or(ArithmeticError {
        op: "a saved vs taking sum",
    })?)
}

/// The figure of `f` base wei of a pool order's fills (ALGORITHMS.md 8.3): none for an order without a reference
/// (8.1: a batch sub-order, a modified order, a placement with no opposite level).
pub fn saved_vs_taking(
    order: &PoolOrder,
    version: &Version,
    f: U256,
) -> Result<Option<SavedVsTaking>, DerivedError> {
    let Some(reference) = order.svt.as_ref() else {
        return Ok(None);
    };
    figure(order.is_bid, order.tick, reference, version.fee_ppm, f).map(Some)
}

fn figure(
    is_bid: bool,
    tick: crate::protocol::ids::Tick,
    reference: &SvtReference,
    fee_ppm: u32,
    f: U256,
) -> Result<SavedVsTaking, DerivedError> {
    let p = Rational::of_ratio(&price(tick)?);
    let b = Rational::of_ratio(&price(reference.best_tick)?);
    // a = walk_quote / walk_base, walk_quote = num / 10^exp.
    let walk_quote = Rational::new(
        BigInt::from(reference.walk_quote.num.clone()),
        num_bigint::BigUint::from(10u8).pow(reference.walk_quote.exp),
    )?;
    if reference.walk_base.is_zero() {
        return Err(ArithmeticError {
            op: "a walk of no base",
        }
        .into());
    }
    let a = walk_quote.div(&Rational::integer(BigInt::from(big(reference.walk_base))))?;
    let fee_rate = Rational::new(fee_ppm.into(), PPM.into())?;
    // Per unit of base: s, the slippage per unit and the fee per unit.
    let s = if is_bid { b.sub(&p)? } else { p.sub(&b)? };
    let slip = if is_bid { a.sub(&b)? } else { b.sub(&a)? };
    let fee = a.mul(&fee_rate)?;
    let t = s.add(&slip)?.add(&fee)?;
    let f = Rational::amount(f);
    let spread = f.mul(&s)?.floor()?;
    let slippage = f.mul(&slip)?.floor()?;
    let fee_part = f.mul(&fee)?.floor()?;
    let total = add(&add(&spread, &slippage)?, &fee_part)?;
    Ok(SavedVsTaking {
        spread,
        slippage,
        fee: fee_part,
        total,
        through_best: s.is_negative(),
        excluded: t.is_negative(),
    })
}

/// The 24h card (ALGORITHMS.md 8.3; API.md 6.4 `savedVsTaking24h`): the sum over the scope's fills with
/// `block_time` in `(now − 86,400, now]` of each fill's figure, `f` its base, excluded orders and orders without a
/// reference left out; none unless the window is covered (1.5). Each fill comes with the record of the order it
/// filled (the state's, or the database's for an ended one), or none for a batch sub-order's fill.
pub fn saved_vs_taking_24h<'a>(
    state: &DeploymentState,
    scope: &Scope,
    fills: impl IntoIterator<Item = (&'a FillRow, Option<&'a PoolOrder>)>,
    coverage: &Coverage,
) -> Result<Option<SavedVsTaking>, DerivedError> {
    let now = now(state);
    let start = start(now, DAY_SECS)?;
    if !coverage.covers_from(start) {
        return Ok(None);
    }
    let mut figures = Vec::new();
    for (fill, record) in fills {
        if !scope.counts(fill) || fill.block_time <= start || fill.block_time > now {
            continue;
        }
        let Some(record) = record else {
            continue;
        };
        let RowOrder::Pool { pos } = fill.order else {
            continue;
        };
        if record.pos != pos || record.incarnation != fill.incarnation {
            return Err(DerivedError::RecordMismatch);
        }
        let version = version_of(state, fill.market_id, fill.version)?;
        if let Some(figure) = saved_vs_taking(record, version, fill_base(fill)?)? {
            figures.push(figure);
        }
    }
    SavedVsTaking::sum(&figures).map(Some)
}

#[cfg(test)]
mod tests;
