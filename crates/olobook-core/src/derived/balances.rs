//! Claimable, internal balance and locked amounts (ALGORITHMS.md 7), per owner and token, the owner's Broker clones
//! included (attribution, EVENTS.md 1.4), and the flip-pending legs (7.3), which never count as claimable: per token,
//! what a claim of each would pay, counted as 7.1 counts claimable (7.2; API.md 6.1 `flipPending`). A leg is a pair's
//! (EVENTS.md 5.6): the clone's live record at a position bound to the pair, on its side, at its tick, in its version.
//! Which legs are flip-pending is the state layer's rule (`state::formulas::flip`), which the reducer's hourly values
//! count too (9.2); this layer reuses it.

use alloy_primitives::{Address, U256};
use std::collections::{BTreeMap, BTreeSet};

use crate::derived::error::DerivedError;
use crate::derived::owed::{LiveOrder, live_order, owed};
use crate::derived::window::now;
use crate::protocol::error::ArithmeticError;
use crate::protocol::grid::quote_down;
use crate::protocol::ids::{TokenId, VersionNo};
use crate::state::formulas::flip;
pub use crate::state::formulas::flip::{AMEND, CANCEL, CLAIM, FlipJit, PLACE, pair_leg};
use crate::state::types::Market;
use crate::state::{DeploymentState, OrderKey, PositionKey};

/// An owner's figures in one token (ALGORITHMS.md 7.1, 7.2; API.md 6.1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Balance {
    /// The token.
    pub token: TokenId,
    /// `Σ book_accounts.balance` over the owner and its clones; none unless every one of those rows is current.
    pub book: Option<U256>,
    /// What claims of the owner's records would pay now, flip-pending records left out (7.1).
    pub claimable: U256,
    /// `book + claimable`; none when `book` is.
    pub internal: Option<U256>,
    /// What cancels would return: an ask's `open` (base), a bid's `quoteDown(open, tick)` (quote).
    pub locked: U256,
    /// What claims of the owner's flip-pending records would pay (7.3), counted as `claimable` counts.
    pub flip_pending: U256,
}

/// The addresses whose accounts and records are the owner's: itself and its registered clones (ALGORITHMS.md 7).
pub fn owner_accounts(state: &DeploymentState, owner: Address) -> Vec<Address> {
    let mut accounts = vec![owner];
    accounts.extend(
        state
            .book()
            .brokers()
            .filter(|(_, broker)| broker.owner == owner)
            .map(|(clone, _)| *clone),
    );
    accounts
}

/// An account's book balance when its row is current (`read_block ≥ touched_block`, SCHEMA.md 3.7), 0 when it has
/// no row, none when it is not current.
pub(crate) fn current_balance(
    state: &DeploymentState,
    account: Address,
    token: TokenId,
) -> Option<U256> {
    match state.account((account, token)) {
        None => Some(U256::ZERO),
        Some(row) => match (row.balance, row.read_block) {
            (Some(balance), Some(read)) if read >= row.touched_block => Some(balance),
            _ => None,
        },
    }
}

/// The owner's figures in every token it has a book account, an order or a claimable in (API.md 6.1), by token id.
pub fn balances(state: &DeploymentState, owner: Address) -> Result<Vec<Balance>, DerivedError> {
    let accounts = owner_accounts(state, owner);
    let mut tokens: BTreeSet<TokenId> = state
        .accounts()
        .filter(|((address, _), _)| accounts.contains(address))
        .map(|((_, token), _)| *token)
        .collect();
    let mut claimable: BTreeMap<TokenId, U256> = BTreeMap::new();
    let mut locked: BTreeMap<TokenId, U256> = BTreeMap::new();
    let mut flipping: BTreeMap<TokenId, U256> = BTreeMap::new();
    for key in state.owned(owner) {
        let Some(order) = live_order(state, *key) else {
            continue;
        };
        let market = market_of(state, &order)?;
        tokens.extend([market.base_id, market.quote_id]);
        // Locked (7.2): what a cancel would return.
        let (token, amount) = if order.is_bid {
            (market.quote_id, quote_down(order.open, order.tick)?)
        } else {
            (market.base_id, order.open)
        };
        add_to(&mut locked, token, amount)?;
        // Claimable (7.1): what a claim would pay; a flip-pending record's goes to flip-pending instead (7.2, 7.3).
        if order.unclaimed.is_zero() {
            continue;
        }
        let into = if is_flip_pending(state, &order)? {
            &mut flipping
        } else {
            &mut claimable
        };
        let paid = owed(state, &order)?;
        let proceeds_token = if order.is_bid {
            market.base_id
        } else {
            market.quote_id
        };
        add_to(into, proceeds_token, paid.proceeds)?;
        add_to(into, market.quote_id, paid.part)?;
    }
    let mut out = Vec::new();
    for token in tokens {
        let mut book = Some(U256::ZERO);
        for account in &accounts {
            book = match (book, current_balance(state, *account, token)) {
                (Some(sum), Some(balance)) => {
                    Some(sum.checked_add(balance).ok_or(ArithmeticError {
                        op: "a book balance",
                    })?)
                }
                _ => None,
            };
        }
        let claim = claimable.get(&token).copied().unwrap_or_default();
        let internal = book
            .map(|b| {
                b.checked_add(claim).ok_or(ArithmeticError {
                    op: "an internal balance",
                })
            })
            .transpose()?;
        out.push(Balance {
            token,
            book,
            claimable: claim,
            internal,
            locked: locked.get(&token).copied().unwrap_or_default(),
            flip_pending: flipping.get(&token).copied().unwrap_or_default(),
        });
    }
    Ok(out)
}

fn add_to(
    map: &mut BTreeMap<TokenId, U256>,
    token: TokenId,
    amount: U256,
) -> Result<(), DerivedError> {
    let sum = map.entry(token).or_default();
    *sum = sum.checked_add(amount).ok_or(ArithmeticError {
        op: "a per-token sum",
    })?;
    Ok(())
}

fn market_of<'a>(
    state: &'a DeploymentState,
    order: &LiveOrder,
) -> Result<&'a Market, DerivedError> {
    state
        .book()
        .market(order.market)
        .ok_or(DerivedError::UnknownMarket(order.market))
}

/// The flip of a flip-pending leg, or none when any condition of ALGORITHMS.md 7.3 fails, "now" the block time of the
/// state's cursor (1.2). Batch sub-orders are never flip-pending (a pair's legs are pool orders).
pub fn flip_pending(
    state: &DeploymentState,
    key: PositionKey,
) -> Result<Option<FlipJit>, DerivedError> {
    Ok(flip::flip_pending(state, key, now(state))?)
}

fn is_flip_pending(state: &DeploymentState, order: &LiveOrder) -> Result<bool, DerivedError> {
    match order.key {
        OrderKey::Pool(key) => Ok(flip_pending(state, key)?.is_some()),
        OrderKey::Batch(..) => Ok(false),
    }
}

/// A flip-pending leg `r` (ALGORITHMS.md 7.3): its record, what a claim of it pays, counted as 7.1 counts claimable
/// (7.2: the maker part included, at the fee of the record's version), and the JIT order its flip shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlipPendingLeg {
    /// `r`'s position: its market, version and position.
    pub key: PositionKey,
    /// Its record's incarnation.
    pub incarnation: u32,
    /// Its side.
    pub is_bid: bool,
    /// Its unclaimed fill, base wei.
    pub unclaimed: U256,
    /// What a claim of it pays in base wei: a bid's fill; 0 for an ask.
    pub base: U256,
    /// And in quote wei: an ask's `quoteDown(unclaimed, tick)`, plus the maker part either way.
    pub quote: U256,
    /// The JIT order: on `O`'s side at `O`'s tick, `n` its `stored` and `o` its `open`, of size `n − o`.
    pub jit: FlipJit,
    /// The version the JIT order rests in: the market's current one.
    pub jit_version: VersionNo,
}

/// The flip-pending leg at `key`, or none when it is not one (ALGORITHMS.md 7.3).
pub fn flip_pending_leg(
    state: &DeploymentState,
    key: PositionKey,
) -> Result<Option<FlipPendingLeg>, DerivedError> {
    let Some(jit) = flip_pending(state, key)? else {
        return Ok(None);
    };
    let (Some(record), Some(order)) = (
        state.book().position(key),
        live_order(state, OrderKey::Pool(key)),
    ) else {
        return Ok(None);
    };
    let market = market_of(state, &order)?;
    let paid = owed(state, &order)?;
    let (base, quote) = if order.is_bid {
        (paid.proceeds, paid.part)
    } else {
        let quote = paid
            .proceeds
            .checked_add(paid.part)
            .ok_or(ArithmeticError {
                op: "a flip-pending claim",
            })?;
        (U256::ZERO, quote)
    };
    Ok(Some(FlipPendingLeg {
        key,
        incarnation: record.incarnation,
        is_bid: order.is_bid,
        unclaimed: order.unclaimed,
        base,
        quote,
        jit,
        jit_version: market.current_version,
    }))
}

/// The owner's flip-pending legs and their flips (ALGORITHMS.md 7.3), by position.
pub fn flip_pending_records(
    state: &DeploymentState,
    owner: Address,
) -> Result<Vec<(PositionKey, FlipJit)>, DerivedError> {
    let mut out = Vec::new();
    for key in state.owned(owner) {
        if let OrderKey::Pool(position) = key
            && let Some(rest) = flip_pending(state, *position)?
        {
            out.push((*position, rest));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
