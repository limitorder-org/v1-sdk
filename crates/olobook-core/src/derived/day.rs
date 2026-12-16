//! 24-hour numbers of a market or a pair (ALGORITHMS.md 3), from the take windows (STATE.md 4.1): the takes with
//! `time` in `(now − 86,400, now]`. A pair sums its markets' trades, volumes and fees and takes its change from its
//! latest take and the latest take before the window, over all its markets.

use alloy_primitives::U256;

use crate::derived::error::DerivedError;
use crate::derived::rational::Rational;
use crate::derived::usd::{UsdPrices, decimals};
use crate::derived::window::{DAY_SECS, latest_at_or_before, now, start, takes};
use crate::protocol::error::ArithmeticError;
use crate::protocol::ids::MarketId;
use crate::state::DeploymentState;
use crate::state::formulas::price::price;
use crate::state::types::WindowTake;

/// A market's or a pair's 24-hour numbers (ALGORITHMS.md 3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Day {
    /// The number of takes.
    pub trades: u64,
    /// `Σ quote`, before the fee, quote wei.
    pub volume: U256,
    /// The volume in USD, when every market's quote token has a USD price (4); else none.
    pub volume_usd: Option<Rational>,
    /// `Σ fee` of the takes, the maker's and the protocol's parts together, quote wei.
    pub fee: U256,
    /// `(last price − ref) / ref`; none when the window has no take.
    pub change: Option<Rational>,
}

/// The 24-hour numbers of `markets` together (one market, or a pair's markets).
pub fn day(
    state: &DeploymentState,
    markets: &[MarketId],
    usd: &UsdPrices,
) -> Result<Day, DerivedError> {
    let now = now(state);
    let from = start(now, DAY_SECS)?;
    let in_day = |take: &&&WindowTake| take.time > from && take.time <= now;
    let (mut trades, mut volume, mut fee) = (0u64, U256::ZERO, U256::ZERO);
    let mut volume_usd = Some(Rational::integer(0u8));
    for market in markets {
        let quote_id = state
            .book()
            .market(*market)
            .ok_or(DerivedError::UnknownMarket(*market))?
            .quote_id;
        let mut quote = U256::ZERO;
        for take in takes(state, &[*market]).iter().filter(in_day) {
            trades = trades
                .checked_add(1)
                .ok_or(ArithmeticError { op: "a take count" })?;
            quote = quote
                .checked_add(take.quote)
                .ok_or(ArithmeticError { op: "a 24h volume" })?;
            fee = fee
                .checked_add(take.fee)
                .ok_or(ArithmeticError { op: "24h fees" })?;
        }
        volume = volume
            .checked_add(quote)
            .ok_or(ArithmeticError { op: "a 24h volume" })?;
        // Σ quote × usd(per whole token) / 10^decimals(quote) = Σ quote × usd(per wei); none without a USD price or
        // with the quote token's decimals unknown (ALGORITHMS.md 4).
        let known = decimals(state, quote_id)?.is_some();
        volume_usd = match (volume_usd, usd.get(&quote_id)) {
            (Some(total), Some(found)) if known => {
                Some(total.add(&Rational::amount(quote).mul(&found.per_wei)?)?)
            }
            _ => None,
        };
    }
    Ok(Day {
        trades,
        volume,
        volume_usd,
        fee,
        change: change(state, markets, from, now)?,
    })
}

/// `(last price − ref) / ref` (ALGORITHMS.md 3): the last price of the latest take of the window; `ref` the latest
/// take at or before `now − 86,400`, or, without one, the first take of the window. None when the window has no take.
fn change(
    state: &DeploymentState,
    markets: &[MarketId],
    from: u64,
    now: u64,
) -> Result<Option<Rational>, DerivedError> {
    let all = takes(state, markets);
    let in_day: Vec<_> = all
        .iter()
        .filter(|take| take.time > from && take.time <= now)
        .collect();
    let (Some(first), Some(last)) = (in_day.first(), in_day.last()) else {
        return Ok(None);
    };
    let reference = latest_at_or_before(&all, from).unwrap_or(first);
    let r = Rational::of_ratio(&price(reference.last_tick)?);
    let p = Rational::of_ratio(&price(last.last_tick)?);
    Ok(Some(p.sub(&r)?.div(&r)?))
}

#[cfg(test)]
mod tests;
