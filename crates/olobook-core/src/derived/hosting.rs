//! Hosting numbers (ALGORITHMS.md 11): a registered Broker clone with a FlipStrategy, valued in its home market's
//! quote token. Value (11.1) and PnL (11.3) from the state; the deposits' and withdrawals' values (11.2) are the
//! reducer's (`state::formulas::hosting`), kept in the clone's Hosting totals; flips and round trips (11.4) from the
//! strategy's retired counts and its live pairs' counts, all of them state.

use alloy_primitives::{Address, U256};
use num_bigint::BigInt;

use crate::derived::balances::current_balance;
use crate::derived::error::DerivedError;
use crate::derived::owed::{live_order, owed};
use crate::derived::rational::Rational;
use crate::protocol::error::ArithmeticError;
use crate::protocol::grid::quote_down;
use crate::state::DeploymentState;
use crate::state::formulas::price::{big, mid};

/// A Hosting's value (ALGORITHMS.md 11.1), home market quote wei, over the clone's own address and its records in
/// the home market `m`, with `M` its mid:
/// `balance(quote) + floor(balance(base) × M) + claimable in quote + floor(claimable in base × M)
///  + Σ open asks floor(open × M) + Σ open bids quoteDown(open, tick)`, flip-pending records' claimables included.
///
/// None without a home market or a mid, or when a book balance row of the clone is not current.
pub fn hosting_value(
    state: &DeploymentState,
    clone: Address,
) -> Result<Option<U256>, DerivedError> {
    let Some(broker) = state.book().broker(clone) else {
        return Ok(None);
    };
    let Some(home) = broker.home_market_id else {
        return Ok(None);
    };
    let market = state
        .book()
        .market(home)
        .ok_or(DerivedError::UnknownMarket(home))?;
    let Some(m) = mid(state, home)?.map(|r| Rational::of_ratio(&r)) else {
        return Ok(None);
    };
    let (Some(base_balance), Some(quote_balance)) = (
        current_balance(state, clone, market.base_id),
        current_balance(state, clone, market.quote_id),
    ) else {
        return Ok(None);
    };
    let op = ArithmeticError {
        op: "a Hosting's value",
    };
    let (mut claim_base, mut claim_quote, mut asks, mut bids) =
        (U256::ZERO, U256::ZERO, U256::ZERO, U256::ZERO);
    for key in state.owned(broker.owner) {
        let Some(order) = live_order(state, *key).filter(|o| o.maker == clone && o.market == home)
        else {
            continue;
        };
        let paid = owed(state, &order)?;
        if order.is_bid {
            claim_base = claim_base.checked_add(paid.proceeds).ok_or(op)?;
            bids = bids
                .checked_add(quote_down(order.open, order.tick)?)
                .ok_or(op)?;
        } else {
            claim_quote = claim_quote.checked_add(paid.proceeds).ok_or(op)?;
            asks = asks.checked_add(times(order.open, &m)?).ok_or(op)?;
        }
        claim_quote = claim_quote.checked_add(paid.part).ok_or(op)?;
    }
    let value = [
        quote_balance,
        times(base_balance, &m)?,
        claim_quote,
        times(claim_base, &m)?,
        asks,
        bids,
    ]
    .into_iter()
    .try_fold(U256::ZERO, |sum, part| sum.checked_add(part))
    .ok_or(op)?;
    Ok(Some(value))
}

/// `floor(amount × M)`.
fn times(amount: U256, m: &Rational) -> Result<U256, DerivedError> {
    Ok(Rational::amount(amount).mul(m)?.floor_amount()?)
}

/// A Hosting's PnL (ALGORITHMS.md 11.3): `value + Σ withdrawn_value − Σ deposited_value` over the clone's Hosting
/// totals. None when the value is none, when a totals row with a non-zero amount has a null value, when the clone has
/// unknown transfers, or when its money failed to add up in some batch (`mismatched`: an `account_mismatches` row or
/// a `mismatch_carry` row, which the caller reads).
pub fn hosting_pnl(
    state: &DeploymentState,
    clone: Address,
    value: Option<U256>,
    mismatched: bool,
) -> Result<Option<BigInt>, DerivedError> {
    let Some(broker) = state.book().broker(clone) else {
        return Ok(None);
    };
    let Some(value) = value else {
        return Ok(None);
    };
    if broker.unknown_transfers > 0 || mismatched {
        return Ok(None);
    }
    let op = ArithmeticError {
        op: "a Hosting's PnL",
    };
    let mut pnl = BigInt::from(big(value));
    for ((who, _), total) in state.book().hosting() {
        if *who != clone {
            continue;
        }
        let parts = [
            (total.withdrawn, total.withdrawn_value, true),
            (total.deposited, total.deposited_value, false),
        ];
        for (amount, valued, adds) in parts {
            let worth = match valued {
                Some(worth) => BigInt::from(big(worth)),
                None if amount.is_zero() => BigInt::ZERO,
                None => return Ok(None),
            };
            pnl = if adds {
                pnl.checked_add(&worth)
            } else {
                pnl.checked_sub(&worth)
            }
            .ok_or(op)?;
        }
    }
    Ok(Some(pnl))
}

/// A strategy's flips and round trips (ALGORITHMS.md 11.4): `flips` = `retired_flips` + Σ over its live pairs of
/// `bid_flips + ask_flips`; `roundTrips` = `retired_round_trips` + Σ over them of `min(bid_flips, ask_flips)`. None
/// for an address that is no registered strategy.
pub fn flip_counts(
    state: &DeploymentState,
    strategy: Address,
) -> Result<Option<(u64, u64)>, DerivedError> {
    let Some(registered) = state.book().strategy(strategy) else {
        return Ok(None);
    };
    let op = ArithmeticError { op: "a flip count" };
    let (mut flips, mut round_trips) = (registered.retired_flips, registered.retired_round_trips);
    for pair in state.book().strategy_pairs(strategy) {
        let both = pair.bid_flips.checked_add(pair.ask_flips).ok_or(op)?;
        flips = flips.checked_add(both).ok_or(op)?;
        round_trips = round_trips
            .checked_add(pair.bid_flips.min(pair.ask_flips))
            .ok_or(op)?;
    }
    Ok(Some((flips, round_trips)))
}

#[cfg(test)]
mod tests;
