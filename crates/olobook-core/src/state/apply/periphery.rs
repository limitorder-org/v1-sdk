//! Periphery and token logs (EVENTS.md 2, 2.1, 5, 6): each log's source by its emitter, the transaction prologue's
//! registrations of clones and strategies, and the effects of the router's, the factories', the clones' and the
//! strategies' events (Uncross is not a source: EVENTS.md 2, 3.3, 5.2); a token's Transfer, kept for the
//! epilogue and given out when it is to or from the book (EVENTS.md 3.6, 6). A periphery log that fails to decode or a
//! check writes an anomaly row and changes nothing; it never stops the block (EVENTS.md 1.5).

use alloy_primitives::{Address, U256};

use crate::protocol::events::{
    BrokerCreated, RawLog, StrategyCreated, StrategyEvent, decode_broker_factory, decode_clone,
    decode_flip_factory, decode_router, decode_strategy, decode_transfer,
};
use crate::protocol::topics;
use crate::state::apply::block::BookTransfer;
use crate::state::apply::clone;
use crate::state::apply::context::{EventOut, LogAt, TxEntry, TxState};
use crate::state::apply::strategy;
use crate::state::config::DeploymentConfig;
use crate::state::deployment::{Brokers, DeploymentState, Strategies};
use crate::state::error::ApplyError;
use crate::state::rows::{AnomalyKind, AnomalyRow};
use crate::state::types::{Broker, FlipStrategy};

/// The source a log comes from (EVENTS.md 2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    Book,
    Router,
    BrokerFactory,
    FlipFactory,
    Clone,
    Strategy,
    Token,
}

/// The source of a log by its emitter: a configured address, a registered clone or strategy, or a token's Transfer
/// (F8, F9). None for any other log, which no filter fetches.
pub(crate) fn source(
    state: &DeploymentState,
    config: &DeploymentConfig,
    log: &RawLog,
) -> Option<Source> {
    let at = log.address;
    let is = |address: Option<Address>| address == Some(at);
    if at == config.book {
        Some(Source::Book)
    } else if is(config.router) {
        Some(Source::Router)
    } else if is(config.broker_factory) {
        Some(Source::BrokerFactory)
    } else if is(config.flip_factory) {
        Some(Source::FlipFactory)
    } else if state.book().broker(at).is_some() {
        Some(Source::Clone)
    } else if state.book().strategy(at).is_some() {
        Some(Source::Strategy)
    } else if log.topics.first() == Some(&topics::TRANSFER) {
        Some(Source::Token)
    } else {
        None
    }
}

/// An anomaly row of the log (SCHEMA.md 4.6).
pub(crate) fn anomaly(
    at: &LogAt,
    emitter: Address,
    kind: AnomalyKind,
    detail: Vec<(&'static str, String)>,
) -> AnomalyRow {
    AnomalyRow {
        block_number: at.ordinal.block,
        log_index: at.ordinal.log_index,
        block_time: at.time,
        tx_hash: at.tx,
        emitter,
        kind,
        detail,
    }
}

/// The transaction prologue (EVENTS.md 2.1): the transaction's creations by the configured factories registered in
/// log order, every `BrokerCreated` first. A creation log that does not decode registers nothing (it is an anomaly when
/// applied).
pub(crate) fn register_creations(
    state: &mut DeploymentState,
    config: &DeploymentConfig,
    at: &LogAt,
    tx_logs: &[RawLog],
) -> Result<(), ApplyError> {
    let from = |log: &RawLog, factory: Option<Address>| Some(log.address) == factory;
    for log in tx_logs
        .iter()
        .filter(|log| from(log, config.broker_factory))
    {
        if let Ok(BrokerCreated { owner, clone }) = decode_broker_factory(log)
            && state.book().broker(clone).is_none()
        {
            let broker = Broker {
                clone,
                owner,
                paused: false,
                strategy: None,
                home_market_id: None,
                home_tick: None,
                unknown_transfers: 0,
                created_block: at.ordinal.block,
                created_time: at.time,
            };
            state
                .set::<Brokers>(clone, Some(broker))
                .map_err(|e| at.invariant(e))?;
        }
    }
    for log in tx_logs.iter().filter(|log| from(log, config.flip_factory)) {
        // Only a registered clone's: one of another broker registers nothing (EVENTS.md 2.1, 5.5).
        if let Ok(created) = decode_flip_factory(log)
            && state.book().strategy(created.strategy).is_none()
            && let Some(broker) = state.book().broker(created.broker).cloned()
        {
            register_strategy(state, at, created, broker)?;
        }
    }
    Ok(())
}

fn register_strategy(
    state: &mut DeploymentState,
    at: &LogAt,
    created: StrategyCreated,
    mut broker: Broker,
) -> Result<(), ApplyError> {
    let strategy = FlipStrategy {
        strategy: created.strategy,
        broker: created.broker,
        owner: created.owner,
        enabled: false,
        min_eligible_filled: U256::ZERO,
        retired_flips: 0,
        retired_round_trips: 0,
        created_block: at.ordinal.block,
    };
    state
        .set::<Strategies>(created.strategy, Some(strategy))
        .map_err(|e| at.invariant(e))?;
    // The clone's strategy; a clone that has one keeps it, and the creation's check reports the second (5.5).
    if broker.strategy.is_none() {
        broker.strategy = Some(created.strategy);
        state
            .set::<Brokers>(created.broker, Some(broker))
            .map_err(|e| at.invariant(e))?;
    }
    Ok(())
}

fn hex(address: Address) -> String {
    format!("{address:#x}")
}

/// A periphery or token log (EVENTS.md 5, 6).
pub(crate) fn apply(
    state: &mut DeploymentState,
    at: &LogAt,
    tx: &mut TxState,
    out: &mut EventOut,
    (source, log): (Source, &RawLog),
) -> Result<(), ApplyError> {
    let decode_error = |error: &dyn std::fmt::Display| {
        anomaly(
            at,
            log.address,
            AnomalyKind::Decode,
            vec![("error", error.to_string())],
        )
    };
    match source {
        Source::Book => Ok(()),
        Source::Router => {
            if let Err(error) = decode_router(log) {
                out.rows.anomalies.push(decode_error(&error));
            }
            Ok(())
        }
        Source::BrokerFactory => {
            match decode_broker_factory(log) {
                Ok(created) => broker_created(state, at, out, log.address, created),
                Err(error) => out.rows.anomalies.push(decode_error(&error)),
            }
            Ok(())
        }
        Source::FlipFactory => {
            match decode_flip_factory(log) {
                Ok(created) => strategy_created(state, at, out, log.address, created),
                Err(error) => out.rows.anomalies.push(decode_error(&error)),
            }
            Ok(())
        }
        Source::Clone => match decode_clone(log) {
            Ok(event) => clone::clone_event(state, at, out, log.address, event),
            Err(error) => {
                out.rows.anomalies.push(decode_error(&error));
                Ok(())
            }
        },
        Source::Strategy => match decode_strategy(log) {
            Ok(event) => strategy_event(state, at, tx, out, log.address, event),
            Err(error) => {
                out.rows.anomalies.push(decode_error(&error));
                Ok(())
            }
        },
        Source::Token => {
            // A Transfer that does not decode is dropped (EVENTS.md 3.6).
            if let Some(transfer) = decode_transfer(log) {
                let book = state.config().book;
                if transfer.from == book || transfer.to == book {
                    out.transfers.push(BookTransfer {
                        token: transfer.token,
                        from: transfer.from,
                        to: transfer.to,
                    });
                }
                tx.entries.push(TxEntry::Transfer {
                    log_index: at.ordinal.log_index,
                    transfer,
                });
            }
            Ok(())
        }
    }
}

/// `BrokerCreated` (EVENTS.md 5.3): the registration's owner is the event's.
fn broker_created(
    state: &DeploymentState,
    at: &LogAt,
    out: &mut EventOut,
    emitter: Address,
    created: BrokerCreated,
) {
    let registered = state
        .book()
        .broker(created.clone)
        .map(|broker| broker.owner);
    if registered != Some(created.owner) {
        let detail = vec![("clone", hex(created.clone)), ("owner", hex(created.owner))];
        out.rows.anomalies.push(anomaly(
            at,
            emitter,
            AnomalyKind::RegistrationMismatch,
            detail,
        ));
    }
}

/// `StrategyCreated` (EVENTS.md 5.5): the registration's owner and broker are the event's, the clone's owner is the
/// owner, and the strategy is its only one. One whose broker is not a registered clone registered nothing: an anomaly.
fn strategy_created(
    state: &DeploymentState,
    at: &LogAt,
    out: &mut EventOut,
    emitter: Address,
    c: StrategyCreated,
) {
    let registered = state.book().strategy(c.strategy);
    let matches = registered.is_some_and(|s| s.owner == c.owner && s.broker == c.broker)
        && state
            .book()
            .broker(c.broker)
            .is_some_and(|b| b.owner == c.owner && b.strategy == Some(c.strategy));
    if !matches {
        let detail = vec![
            ("strategy", hex(c.strategy)),
            ("broker", hex(c.broker)),
            ("owner", hex(c.owner)),
        ];
        out.rows.anomalies.push(anomaly(
            at,
            emitter,
            AnomalyKind::RegistrationMismatch,
            detail,
        ));
    }
}

/// A strategy's event (EVENTS.md 5.6).
fn strategy_event(
    state: &mut DeploymentState,
    at: &LogAt,
    tx: &mut TxState,
    out: &mut EventOut,
    emitter: Address,
    event: StrategyEvent,
) -> Result<(), ApplyError> {
    let Some(mut strategy) = state.book().strategy(emitter).cloned() else {
        return Ok(());
    };
    match event {
        StrategyEvent::Initialized { owner, broker } => {
            if (owner, broker) != (strategy.owner, strategy.broker) {
                let detail = vec![("owner", hex(owner)), ("broker", hex(broker))];
                out.rows.anomalies.push(anomaly(
                    at,
                    emitter,
                    AnomalyKind::RegistrationMismatch,
                    detail,
                ));
            }
            Ok(())
        }
        StrategyEvent::PolicySet(policy) => {
            strategy.enabled = policy.enabled;
            strategy.min_eligible_filled = policy.min_eligible_filled;
            state
                .set::<Strategies>(emitter, Some(strategy))
                .map_err(|e| at.invariant(e))
        }
        StrategyEvent::PairSet { pair_id, pair } => {
            strategy::pair_set(state, at, tx, out, (&strategy, pair_id, pair))
        }
        StrategyEvent::PairCancelled { pair_id, pair } => {
            strategy::pair_cancelled(state, at, tx, out, (&strategy, pair_id, pair))
        }
        StrategyEvent::Flipped {
            caller,
            pair_id,
            leg,
        } => strategy::flipped(state, at, tx, out, (&strategy, caller, pair_id, leg)),
    }
}
