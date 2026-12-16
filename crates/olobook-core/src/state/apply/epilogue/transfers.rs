//! Broker transfers (EVENTS.md 7.4) and the Hosting totals they feed (ALGORITHMS.md 11.2), valued at the end of the
//! transaction, with the clones whose home market it set (EVENTS.md 7.5) valued first. A registered clone's call moves
//! money only with its owner (VERIFICATION.md 1, A8), and a clone's call and the router's pull each token once (A11).
//! A Transfer of value 0 is no book call's (EVENTS.md 7.3): it has no candidate and no rule counts it.

use alloy_primitives::{Address, U256};
use std::collections::BTreeSet;

use crate::protocol::events::Transfer;
use crate::protocol::ids::TokenId;
use crate::state::apply::context::{BookCall, LogAt, Moves, Settle, TxEntry, TxState};
use crate::state::deployment::{Brokers, DeploymentState, Hosting};
use crate::state::error::ApplyError;
use crate::state::formulas::hosting::Valuation;
use crate::state::rows::{BrokerTransferRow, TransferDirection};
use crate::state::types::HostingTotal;

/// A Transfer's counterparty `o` (EVENTS.md 7.4): its `from` into the book, its `to` out of it.
fn counterparty(t: &Transfer, into: bool) -> Address {
    if into { t.from } else { t.to }
}

/// Whether `call` may move money with `o`: a registered clone's call moves it only between the book and its owner's
/// wallet (EVENTS.md 7.4; VERIFICATION.md 1, A8), any other caller's with anyone.
fn with_owner(state: &DeploymentState, call: &BookCall, o: Address) -> bool {
    call.caller
        .and_then(|caller| state.book().broker(caller))
        .is_none_or(|broker| broker.owner == o)
}

/// Whether `call` can have moved `t` (EVENTS.md 7.4, "Can move"), what its log names alone.
fn can_move(call: &BookCall, t: &Transfer, into: bool) -> bool {
    let out = !into;
    match call.moves {
        Moves::Nothing => false,
        Moves::Any => true,
        Moves::Market {
            base,
            quote,
            into: i,
            out: o,
        } => (t.token == base || t.token == quote) && ((into && i) || (out && o)),
        Moves::Take {
            input, output, got, ..
        } => (into && t.token == input) || (out && t.token == output && t.value == got),
        Moves::Deposit { .. } | Moves::Out { .. } => exactly(call, t, into),
    }
}

/// Whether `t` is exactly what a Deposit, a Withdraw, a FeesCollected or a Take's output names (EVENTS.md 7.4).
fn exactly(call: &BookCall, t: &Transfer, into: bool) -> bool {
    match call.moves {
        Moves::Deposit {
            token,
            user,
            amount,
        } => into && t.token == token && t.from == user && t.value == amount,
        Moves::Out { token, to, amount } => {
            !into && t.token == token && t.to == to && t.value == amount
        }
        Moves::Take { output, got, .. } => !into && t.token == output && t.value == got,
        Moves::Nothing | Moves::Any | Moves::Market { .. } => false,
    }
}

/// Whether `span`, the entries between a candidate and `t`, holds another pull of `t` (EVENTS.md 7.4, "One pull per
/// token"): a Transfer into the book of t's token, of a value above 0, from t's `from`, or from `also` (the router
/// itself, for the router, which pays native ETH in from its own WETH).
fn another_pull(span: &[TxEntry], book: Address, t: &Transfer, also: Option<Address>) -> bool {
    span.iter().any(|entry| match entry {
        TxEntry::Transfer {
            transfer: other, ..
        } => {
            other.to == book
                && other.token == t.token
                && !other.value.is_zero()
                && (other.from == t.from || Some(other.from) == also)
        }
        TxEntry::Book(_) => false,
    })
}

/// A Transfer's candidate calls (EVENTS.md 7.4, "The call that moved a Transfer"): each kept only when it can have
/// moved `t`, by what its log names and, for a registered clone's call, by its owner; and, for a Transfer into the
/// book, a clone's or the router's only when no other pull of its token from its sender lies between (one pull per
/// token).
fn candidates<'a>(
    state: &DeploymentState,
    entries: &'a [TxEntry],
    at: usize,
    t: &Transfer,
    into: bool,
    book: Address,
) -> Vec<&'a BookCall> {
    let call_of = |entry: &'a TxEntry| match entry {
        TxEntry::Book(call) => Some(call),
        TxEntry::Transfer { .. } => None,
    };
    let Some((before, rest)) = entries.split_at_checked(at) else {
        return Vec::new();
    };
    let after = rest.get(1..).unwrap_or_default();
    let b_at = before.iter().rposition(|entry| call_of(entry).is_some());
    let a_at = after.iter().position(|entry| call_of(entry).is_some());
    let b = b_at.and_then(|i| before.get(i)).and_then(call_of);
    let a = a_at.and_then(|i| after.get(i)).and_then(call_of);
    // The Transfers between `b` and T, and between T and `a`.
    let since_b = b_at
        .and_then(|i| i.checked_add(1))
        .and_then(|i| before.get(i..))
        .unwrap_or_default();
    let until_a = a_at.and_then(|i| after.get(..i)).unwrap_or(after);
    let o = counterparty(t, into);
    let movable = |call: &BookCall| with_owner(state, call, o) && can_move(call, t, into);
    // `a` moves its own last Transfer just before it logs: when that is T (of the Transfers above 0), and `a` can move
    // it, `a` alone moved it.
    if let Some(a) = a {
        let last_before_a = !until_a.iter().any(
            |entry| matches!(entry, TxEntry::Transfer { transfer, .. } if !transfer.value.is_zero()),
        );
        if last_before_a && with_owner(state, a, o) && exactly(a, t, into) {
            return vec![a];
        }
    }
    let router = state.config().router;
    let routers = |call: &BookCall| call.caller.is_some() && call.caller == router;
    let clone = |call: &BookCall| {
        call.caller
            .is_some_and(|caller| state.book().broker(caller).is_some())
    };
    let mut out = Vec::new();
    // `b` when post-settle, or a Take or Placed not the router's, which a multicall TAKE op settles after (EVENTS.md
    // 7.3, 7.4); a clone's pull of T's token is the first such Transfer after it.
    if let Some(b) = b.filter(|b| {
        (b.settle == Settle::Post || (b.deferrable && !routers(b)))
            && movable(b)
            && !(into && clone(b) && another_pull(since_b, book, t, None))
    }) {
        out.push(b);
    }
    // `a` when pre-settle; a clone's or the router's pull of T's token is the last such Transfer before it.
    if let Some(a) = a.filter(|a| {
        let also = if routers(a) { router } else { None };
        a.settle == Settle::Pre
            && movable(a)
            && !(into && (clone(a) || routers(a)) && another_pull(until_a, book, t, also))
    }) {
        out.push(a);
    }
    out
}

/// The transaction's `broker_transfers` rows, unvalued (EVENTS.md 7.4, "Rows").
fn rows(
    state: &DeploymentState,
    at: &LogAt,
    entries: &[TxEntry],
    book: Address,
) -> Vec<BrokerTransferRow> {
    let mut rows = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        let TxEntry::Transfer {
            log_index,
            transfer: t,
        } = entry
        else {
            continue;
        };
        // A Transfer of value 0 is no book call's: anyone can log one (EVENTS.md 7.3, "Transfers of value 0").
        let Some(token_id) = state.token_id(t.token).filter(|_| !t.value.is_zero()) else {
            continue;
        };
        let into = t.to == book;
        if !into && t.from != book {
            continue;
        }
        let o = counterparty(t, into);
        let found = candidates(state, entries, index, t, into, book);
        let clones: BTreeSet<Address> = found
            .iter()
            .filter_map(|call| call.caller)
            .filter(|caller| state.book().broker(*caller).is_some_and(|b| b.owner == o))
            .collect();
        for clone in clones {
            rows.push(BrokerTransferRow {
                block_number: at.ordinal.block,
                log_index: *log_index,
                block_time: at.time,
                tx_hash: at.tx,
                clone,
                owner: o,
                token_id,
                direction: if into {
                    TransferDirection::Deposit
                } else {
                    TransferDirection::Withdrawal
                },
                amount: t.value,
                attributed: found.iter().all(|call| call.caller == Some(clone)),
                value_quote: None,
            });
        }
    }
    rows
}

/// `a + b` of two values, none when either is none (ALGORITHMS.md 11.2: a null value stays null).
fn add_value(a: Option<U256>, b: Option<U256>, at: &LogAt) -> Result<Option<U256>, ApplyError> {
    match (a, b) {
        (Some(a), Some(b)) => a
            .checked_add(b)
            .map(Some)
            .ok_or(at.state("a Hosting total's value")),
        (None, _) | (_, None) => Ok(None),
    }
}

/// Every Hosting total of a clone whose home market the transaction set, valued at its `V` (ALGORITHMS.md 11.2).
fn value_totals(state: &mut DeploymentState, at: &LogAt, clone: Address) -> Result<(), ApplyError> {
    let Some(broker) = state.book().broker(clone).cloned() else {
        return Ok(());
    };
    let Some(valuation) = Valuation::of(state, &broker).map_err(|e| at.arithmetic(e))? else {
        return Ok(());
    };
    let totals: Vec<((Address, TokenId), HostingTotal)> = state
        .book()
        .hosting()
        .filter(|((c, _), _)| *c == clone)
        .map(|(key, total)| (*key, *total))
        .collect();
    for (key, mut total) in totals {
        total.deposited_value = valuation
            .value(key.1, total.deposited)
            .map_err(|e| at.arithmetic(e))?;
        total.withdrawn_value = valuation
            .value(key.1, total.withdrawn)
            .map_err(|e| at.arithmetic(e))?;
        state
            .set::<Hosting>(key, Some(total))
            .map_err(|e| at.invariant(e))?;
    }
    Ok(())
}

/// One row's effect on its clone's totals (EVENTS.md 7.4, "Totals"), valuing it when the clone has a home market.
fn count(
    state: &mut DeploymentState,
    at: &LogAt,
    row: &mut BrokerTransferRow,
) -> Result<(), ApplyError> {
    let Some(mut broker) = state.book().broker(row.clone).cloned() else {
        return Ok(());
    };
    if !row.attributed {
        broker.unknown_transfers = broker
            .unknown_transfers
            .checked_add(1)
            .ok_or(at.state("a clone's unknown transfers past 2^32 − 1"))?;
        return state
            .set::<Brokers>(row.clone, Some(broker))
            .map_err(|e| at.invariant(e));
    }
    let valuation = Valuation::of(state, &broker).map_err(|e| at.arithmetic(e))?;
    let value = |amount| match &valuation {
        Some(v) => v.value(row.token_id, amount).map_err(|e| at.arithmetic(e)),
        None => Ok(None),
    };
    row.value_quote = value(row.amount)?;
    let key = (row.clone, row.token_id);
    let mut total = match state.book().hosting_total(key) {
        Some(total) => *total,
        None => HostingTotal {
            deposited: U256::ZERO,
            withdrawn: U256::ZERO,
            deposited_value: value(U256::ZERO)?,
            withdrawn_value: value(U256::ZERO)?,
        },
    };
    let overflow = || at.state("a Hosting total");
    match row.direction {
        TransferDirection::Deposit => {
            total.deposited = total
                .deposited
                .checked_add(row.amount)
                .ok_or_else(overflow)?;
            total.deposited_value = add_value(total.deposited_value, row.value_quote, at)?;
        }
        TransferDirection::Withdrawal => {
            total.withdrawn = total
                .withdrawn
                .checked_add(row.amount)
                .ok_or_else(overflow)?;
            total.withdrawn_value = add_value(total.withdrawn_value, row.value_quote, at)?;
        }
    }
    state
        .set::<Hosting>(key, Some(total))
        .map_err(|e| at.invariant(e))
}

/// The transaction's broker transfers and their totals (EVENTS.md 7.4, 7.5; ALGORITHMS.md 11.2).
pub(crate) fn broker_transfers(
    state: &mut DeploymentState,
    at: &LogAt,
    tx: &mut TxState,
    book: Address,
) -> Result<(), ApplyError> {
    let mut found = rows(state, at, &tx.entries, book);
    for clone in &tx.homes {
        value_totals(state, at, *clone)?;
    }
    for row in &mut found {
        count(state, at, row)?;
    }
    tx.rows.broker_transfers.extend(found);
    Ok(())
}
