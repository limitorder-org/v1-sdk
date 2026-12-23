//! Rebates (ALGORITHMS.md 6): the maker's part of the taker fee, and a fill's base and quote it is reckoned on (API.md
//! 3.3; BACKEND_API 3.3, "The take in an answer"). Per fill, `floor(feeDown(f, t, feePpm) × makerBps / 10^4)`, the
//! settle's formula (OI 5.4; the reducer's, `state::formulas`) over the fill alone: what the chain pays for it when it
//! is settled alone, an estimate when a settle pays several fills, since the chain floors once over their sum.
//! Unclaimed, what a claim now pays (`owed`); over the last 24 hours and in the hover card's 96 cells of 15 minutes,
//! sums over the owner's fills as maker, null unless the window is covered (1.5). Claimed rebates are state and rows
//! already (`maker_part_total`, `order_events.maker_part`).

use alloy_primitives::{Address, U256};
use std::collections::BTreeSet;

use crate::derived::coverage::Coverage;
use crate::derived::error::DerivedError;
use crate::derived::lines::LineKind;
use crate::derived::owed::{live_order, owed, version_of};
use crate::derived::window::{now, start};
use crate::protocol::amount::{held_add, mul, pow10};
use crate::protocol::error::ArithmeticError;
use crate::protocol::grid::quote_down;
use crate::protocol::ids::{MarketId, Tick};
use crate::state::formulas::settle::Settle;
use crate::state::rows::FillRow;
use crate::state::{DeploymentState, OrderKey};

/// A fill's base and quote (API.md 3.3; ALGORITHMS.md 10; BACKEND_API 3.3, a take's fills): `units × 10^q` of the
/// order filled, and `quoteDown(base, tick)`. One computation for a `fills` row and an engine's fill alike.
pub fn fill_amounts(tick: Tick, q: u8, units: u32) -> Result<(U256, U256), ArithmeticError> {
    let base = mul(U256::from(units), pow10(u32::from(q))?)?;
    Ok((base, quote_down(base, tick)?))
}

/// A fill's base: `units × 10^q`.
pub fn fill_base(fill: &FillRow) -> Result<U256, DerivedError> {
    Ok(fill_amounts(fill.tick, fill.q, fill.units)?.0)
}

/// A fill's quote: `quoteDown(base, tick)` (API.md 3.3; ALGORITHMS.md 10).
pub fn fill_quote(fill: &FillRow) -> Result<U256, DerivedError> {
    Ok(fill_amounts(fill.tick, fill.q, fill.units)?.1)
}

/// A fill's rebate (ALGORITHMS.md 6, "Per fill"): `floor(feeDown(f, t, feePpm) × makerBps / 10^4)` at its version's
/// fee and share, `f` the fill's base: the settle's formula (OI 5.4) over the fill alone.
pub fn fill_rebate(state: &DeploymentState, fill: &FillRow) -> Result<U256, DerivedError> {
    let version = version_of(state, fill.market_id, fill.version)?;
    let settle = Settle::of(
        fill_base(fill)?,
        fill.tick,
        fill.is_bid,
        version.fee_ppm,
        version.maker_bps,
    )?;
    Ok(settle.part)
}

/// An order's unclaimed rebate (ALGORITHMS.md 6): what a claim now pays it, pool or batch; 0 for an order that is
/// not live.
pub fn unclaimed_rebate(state: &DeploymentState, order: OrderKey) -> Result<U256, DerivedError> {
    match live_order(state, order) {
        Some(found) => Ok(owed(state, &found)?.part),
        None => Ok(U256::ZERO),
    }
}

/// Which fills a 24-hour sum counts: the owner's as maker (its clones' included, by attribution), in these markets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scope {
    /// The owner.
    pub owner: Address,
    /// One market, or a pair's markets.
    pub markets: BTreeSet<MarketId>,
}

impl Scope {
    /// Whether the fill is the owner's, as maker, in the scope's markets.
    pub(crate) fn counts(&self, fill: &FillRow) -> bool {
        fill.owner == self.owner && self.markets.contains(&fill.market_id)
    }

    /// Whether the 24-hour numbers of the window `(from, now]` sum the fill: the scope counts it and its `block_time`
    /// is in the window (ALGORITHMS.md 1.2, 6).
    pub(crate) fn counts_within(&self, fill: &FillRow, from: u64, now: u64) -> bool {
        self.counts(fill) && from < fill.block_time && fill.block_time <= now
    }
}

/// The 24-hour rebate (ALGORITHMS.md 6): `Σ per fill` over the scope's fills with `block_time` in the last 24 hours,
/// self-trades included, held at `2^256 − 1`; none unless the window is covered (1.5).
pub fn rebate_24h<'a>(
    state: &DeploymentState,
    scope: &Scope,
    fills: impl IntoIterator<Item = &'a FillRow>,
    coverage: &Coverage,
) -> Result<Option<U256>, DerivedError> {
    let Some(cells) = cells_15m(state, scope, fills, coverage)? else {
        return Ok(None);
    };
    let mut total = U256::ZERO;
    for cell in &cells {
        total = held_add(total, cell.rebate);
    }
    Ok(Some(total))
}

/// One 15-minute cell (ALGORITHMS.md 6).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cell {
    /// `Σ per fill`, held at `2^256 − 1`.
    pub rebate: U256,
    /// The number of fills.
    pub fills: u32,
    /// `Σ quoteDown(f, t)`, held at `2^256 − 1`.
    pub volume: U256,
}

/// The 96 cells of the hover card's segments (ALGORITHMS.md 5, 6), oldest first: cell k holds the fills with
/// `block_time` in `(start + (k − 1) × 900, start + k × 900]`; none unless the 24 hours are covered (1.5).
pub fn cells_15m<'a>(
    state: &DeploymentState,
    scope: &Scope,
    fills: impl IntoIterator<Item = &'a FillRow>,
    coverage: &Coverage,
) -> Result<Option<Vec<Cell>>, DerivedError> {
    let (range, segments, length) = LineKind::HoverCard.shape();
    let now = now(state);
    let start = start(now, range)?;
    if !coverage.covers_from(start) {
        return Ok(None);
    }
    let mut cells = vec![
        Cell::default();
        usize::try_from(segments).map_err(|_| ArithmeticError { op: "cells" })?
    ];
    for fill in fills
        .into_iter()
        .filter(|f| scope.counts_within(f, start, now))
    {
        let op = ArithmeticError {
            op: "a cell's sums",
        };
        // The cell whose segment holds the time: k = ceil((time − start) / 900), 1 to 96.
        let offset = fill.block_time.checked_sub(start).ok_or(op)?;
        let k = offset.div_ceil(length);
        let index = usize::try_from(k)
            .ok()
            .and_then(|k| k.checked_sub(1))
            .ok_or(op)?;
        let cell = cells.get_mut(index).ok_or(op)?;
        cell.rebate = held_add(cell.rebate, fill_rebate(state, fill)?);
        cell.fills = cell.fills.checked_add(1).ok_or(op)?;
        cell.volume = held_add(cell.volume, fill_quote(fill)?);
    }
    Ok(Some(cells))
}

#[cfg(test)]
mod tests;
