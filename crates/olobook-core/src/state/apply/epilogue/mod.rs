//! The transaction epilogue (EVENTS.md 7): after a transaction's last fetched log, its takes' owners and self-trades
//! (7.2), its router takes' flows (7.3), its broker transfers and their Hosting totals (7.4, 7.5), and the book
//! checks over the transaction (7.6).

pub(crate) mod calls;
mod flows;
mod transfers;

use alloy_primitives::{Address, B256};
use std::collections::BTreeMap;

use crate::state::apply::context::{LogAt, TxEntry, TxState};
use crate::state::config::DeploymentConfig;
use crate::state::deployment::DeploymentState;
use crate::state::error::{ApplyError, Check, InputFault};

/// Runs the epilogue of `tx`, `last` its last log.
pub(crate) fn epilogue(
    state: &mut DeploymentState,
    config: &DeploymentConfig,
    senders: &BTreeMap<B256, Address>,
    tx: &mut TxState,
    last: &LogAt,
) -> Result<(), ApplyError> {
    proprietary_announced(tx, last)?;
    take_owners(config, senders, tx, last)?;
    router_flows(config, tx);
    transfers::broker_transfers(state, last, tx, config.book)
}

/// EVENTS.md 7.6: every market the transaction listed with C's bit 170 had its `ProprietaryMarketListed`.
fn proprietary_announced(tx: &TxState, last: &LogAt) -> Result<(), ApplyError> {
    match tx.proprietary.iter().find(|(_, announced)| !**announced) {
        Some((market_id, _)) => Err(last.check(Check::ProprietaryUnannounced {
            market_id: *market_id,
        })),
        None => Ok(()),
    }
}

/// EVENTS.md 7.2: a take by the router is its transaction's sender's, any other its taker's attribution (set when it
/// was applied); each fill is a self-trade when its owner is the take's.
fn take_owners(
    config: &DeploymentConfig,
    senders: &BTreeMap<B256, Address>,
    tx: &mut TxState,
    last: &LogAt,
) -> Result<(), ApplyError> {
    let by_contract = |taker: Address| Some(taker) == config.router;
    if !tx.rows.takes.iter().any(|take| by_contract(take.taker)) {
        return Ok(());
    }
    let sender = *senders.get(&tx.hash).ok_or(ApplyError::Input {
        block: last.ordinal.block,
        fault: InputFault::MissingSender { tx: tx.hash },
    })?;
    for take in tx
        .rows
        .takes
        .iter_mut()
        .filter(|take| by_contract(take.taker))
    {
        take.owner = sender;
        for fill in tx
            .rows
            .fills
            .iter_mut()
            .filter(|fill| fill.log_index == take.log_index)
        {
            fill.self_trade = fill.owner == sender;
        }
    }
    Ok(())
}

/// EVENTS.md 7.3: each router take's `in_from`, `out_to`, `flows_known`.
fn router_flows(config: &DeploymentConfig, tx: &mut TxState) {
    let Some(router) = config.router else {
        return;
    };
    for take in tx.rows.takes.iter_mut().filter(|take| take.taker == router) {
        let at = tx.entries.iter().position(
            |entry| matches!(entry, TxEntry::Book(call) if call.log_index == take.log_index),
        );
        if let Some(flows) = at.and_then(|at| flows::flows(&tx.entries, config.book, at)) {
            take.in_from = flows.in_from;
            take.out_to = flows.out_to;
            take.flows_known = Some(flows.known);
        }
    }
}
