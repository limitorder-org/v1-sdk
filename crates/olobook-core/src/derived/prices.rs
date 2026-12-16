//! Prices of a market (ALGORITHMS.md 2): the best bid and ask (crossing orders included), the resting tops, the mid,
//! the last price, a take's prices and average prices (a `takes` row's, a window's, or an engine's take's: BACKEND_API
//! 3.4 and 3.6, `averagePrice`), the spread. A pair's are the same numbers over the union of its markets' books (2;
//! 1.3: every version's orders at their ticks before fees; proprietary markets left out unless asked). The mid and the
//! resting tops are `state::formulas::price`'s (ARCHITECTURE.md: the derived layer reuses them).

use alloy_primitives::U256;

use crate::derived::error::DerivedError;
use crate::derived::rational::Rational;
use crate::protocol::ids::{MarketId, Tick, TokenId};
use crate::state::DeploymentState;
use crate::state::formulas::price::{last_take_over, mid_over, price, resting_tops_over};
use crate::state::rows::TakeRow;
use crate::state::types::WindowTake;

/// `P(t)` (ALGORITHMS.md 1.1), exactly.
pub fn tick_price(t: Tick) -> Result<Rational, DerivedError> {
    Ok(Rational::of_ratio(&price(t)?))
}

/// The prices of a market or a pair (ALGORITHMS.md 2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarketPrices {
    /// The highest bid tick of the book, crossing orders included.
    pub best_bid: Option<Tick>,
    /// The lowest ask tick of the book, crossing orders included.
    pub best_ask: Option<Tick>,
    /// The highest tick of a resting bid.
    pub resting_bid: Option<Tick>,
    /// The lowest tick of a resting ask.
    pub resting_ask: Option<Tick>,
    /// The mid, quote wei per base wei.
    pub mid: Option<Rational>,
    /// `P(last_tick)` of the latest take, any version.
    pub last: Option<Rational>,
    /// `(P(bestAsk) − P(bestBid)) / mid`: negative on a crossed book.
    pub spread: Option<Rational>,
}

/// A pair's markets (ALGORITHMS.md 1.3): those whose base and quote are these tokens in this order, in ascending
/// id, the proprietary ones only when `include_proprietary`.
pub fn pair_markets(
    state: &DeploymentState,
    base: TokenId,
    quote: TokenId,
    include_proprietary: bool,
) -> Vec<MarketId> {
    state
        .book()
        .markets()
        .filter(|(_, m)| m.base_id == base && m.quote_id == quote)
        .filter(|(_, m)| include_proprietary || !m.proprietary)
        .map(|(id, _)| *id)
        .collect()
}

/// A market's prices (ALGORITHMS.md 2).
pub fn market_prices(
    state: &DeploymentState,
    market: MarketId,
) -> Result<MarketPrices, DerivedError> {
    if state.book().market(market).is_none() {
        return Err(DerivedError::UnknownMarket(market));
    }
    pair_prices(state, &[market])
}

/// A pair's prices: every number of ALGORITHMS.md 2 over the union of `markets`' books.
pub fn pair_prices(
    state: &DeploymentState,
    markets: &[MarketId],
) -> Result<MarketPrices, DerivedError> {
    let best_bid = markets.iter().filter_map(|m| best(state, *m, true)).max();
    let best_ask = markets.iter().filter_map(|m| best(state, *m, false)).min();
    let (resting_bid, resting_ask) = resting_tops_over(state, markets);
    let mid = mid_over(state, markets)?.map(|r| Rational::of_ratio(&r));
    let last = last_take_over(state, markets)
        .map(|take| tick_price(take.last_tick))
        .transpose()?;
    let spread = match (best_bid, best_ask, &mid) {
        (Some(bid), Some(ask), Some(mid)) => {
            Some(tick_price(ask)?.sub(&tick_price(bid)?)?.div(mid)?)
        }
        _ => None,
    };
    Ok(MarketPrices {
        best_bid,
        best_ask,
        resting_bid,
        resting_ask,
        mid,
        last,
        spread,
    })
}

/// The best tick of a market's side, crossing orders included: its first level (STATE.md 3: a level holds orders
/// with something open).
fn best(state: &DeploymentState, market: MarketId, is_bid: bool) -> Option<Tick> {
    state
        .levels(market, is_bid)
        .next()
        .map(|((_, _, tick), _)| *tick)
}

/// A take's prices (ALGORITHMS.md 2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TakePrices {
    /// `P(first_tick)`: the first fill's.
    pub first: Rational,
    /// `P(last_tick)`: the last fill's.
    pub last: Rational,
    /// `quote / base`, before the fee.
    pub average: Rational,
    /// `(quote + fee) / base` for a buy, `(quote − fee) / base` for a sell.
    pub average_with_fee: Rational,
}

/// A take of a market's window's prices.
pub fn window_take_prices(take: &WindowTake) -> Result<TakePrices, DerivedError> {
    take_prices(
        take.is_buy,
        take.base,
        take.quote,
        take.fee,
        take.first_tick,
        take.last_tick,
    )
}

/// A `takes` row's prices.
pub fn take_row_prices(take: &TakeRow) -> Result<TakePrices, DerivedError> {
    take_prices(
        take.is_buy,
        take.base,
        take.quote,
        take.fee,
        take.first_tick,
        take.last_tick,
    )
}

/// A take's prices from its totals as its `Take` logs them (the base filled, the quote before the fee, the fee) and
/// its first and last fills' ticks: the one computation behind a `takes` row's, a window's and an engine's take's
/// (`engine::walk::take_prices`; BACKEND_API 3.4 and 3.6, `averagePrice`). A take of no base has no price.
pub fn take_prices(
    is_buy: bool,
    base: U256,
    quote: U256,
    fee: U256,
    first: Tick,
    last: Tick,
) -> Result<TakePrices, DerivedError> {
    if base.is_zero() {
        return Err(DerivedError::TakeOfNoBase);
    }
    let base = Rational::amount(base);
    let (quote, fee) = (Rational::amount(quote), Rational::amount(fee));
    let with_fee = if is_buy {
        quote.add(&fee)?
    } else {
        quote.sub(&fee)?
    };
    Ok(TakePrices {
        first: tick_price(first)?,
        last: tick_price(last)?,
        average: quote.div(&base)?,
        average_with_fee: with_fee.div(&base)?,
    })
}

#[cfg(test)]
mod tests;
