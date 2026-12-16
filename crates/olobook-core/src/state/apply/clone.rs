//! A Broker clone's events (EVENTS.md 5.4): its pause, its delegates' seats, their markets and inflow caps; a failed
//! check is an anomaly, and the row it names is not changed. And a clone's home market (EVENTS.md 7.5).

use alloy_primitives::Address;

use crate::protocol::events::{CloneEvent, CloneFlow};
use crate::protocol::ids::{MarketId, Tick};
use crate::state::apply::context::{EventOut, LogAt};
use crate::state::apply::periphery::anomaly;
use crate::state::deployment::{Brokers, Delegates, DeploymentState};
use crate::state::error::ApplyError;
use crate::state::rows::AnomalyKind;
use crate::state::types::{Delegate, Inflow};

fn hex(address: Address) -> String {
    format!("{address:#x}")
}

/// A clone's event (EVENTS.md 5.4).
pub(crate) fn clone_event(
    state: &mut DeploymentState,
    at: &LogAt,
    out: &mut EventOut,
    clone: Address,
    event: CloneEvent,
) -> Result<(), ApplyError> {
    let Some(mut broker) = state.book().broker(clone).cloned() else {
        return Ok(());
    };
    let report = |out: &mut EventOut, kind, detail| {
        out.rows.anomalies.push(anomaly(at, clone, kind, detail))
    };
    match event {
        CloneEvent::Initialized { owner } => {
            if owner != broker.owner {
                report(
                    out,
                    AnomalyKind::RegistrationMismatch,
                    vec![("owner", hex(owner))],
                );
            }
        }
        CloneEvent::PausedSet { paused } => {
            broker.paused = paused;
            state
                .set::<Brokers>(clone, Some(broker))
                .map_err(|e| at.invariant(e))?;
        }
        CloneEvent::DelegateAdded { .. }
        | CloneEvent::DelegateUpdated { .. }
        | CloneEvent::DelegateRetired { .. }
        | CloneEvent::MarketPermission(_)
        | CloneEvent::DelegateInflowSet(_)
        | CloneEvent::Deposited(_) => delegate_event(state, at, out, clone, event)?,
        CloneEvent::Withdrew(_) | CloneEvent::Rescued(_) | CloneEvent::NoncesInvalidated { .. } => {
        }
    }
    Ok(())
}

/// A clone's delegate event (EVENTS.md 5.4: the seats, their markets and inflow caps).
fn delegate_event(
    state: &mut DeploymentState,
    at: &LogAt,
    out: &mut EventOut,
    clone: Address,
    event: CloneEvent,
) -> Result<(), ApplyError> {
    let report = |out: &mut EventOut, kind, detail| {
        out.rows.anomalies.push(anomaly(at, clone, kind, detail))
    };
    let seat = |state: &DeploymentState, who: Address| state.book().delegate((clone, who)).cloned();
    let write = |state: &mut DeploymentState, who: Address, delegate: Delegate| {
        state
            .set::<Delegates>((clone, who), Some(delegate))
            .map_err(|e| at.invariant(e))
    };
    match event {
        CloneEvent::DelegateAdded { who, seat: s } => {
            let delegate = Delegate {
                generation: s.generation,
                expiry: s.expiry,
                actions: s.actions,
                all_markets: s.all_markets,
                retired: false,
                market_permissions: Default::default(),
                inflow: Default::default(),
            };
            write(state, who, delegate)?;
        }
        CloneEvent::DelegateUpdated {
            who,
            all_markets,
            actions,
            expiry,
        } => match seat(state, who) {
            Some(mut delegate) => {
                delegate.all_markets = all_markets;
                delegate.actions = actions;
                delegate.expiry = expiry;
                write(state, who, delegate)?;
            }
            None => report(out, AnomalyKind::SeatMissing, vec![("who", hex(who))]),
        },
        CloneEvent::DelegateRetired { who, generation } => match seat(state, who) {
            Some(mut delegate) if delegate.generation == generation => {
                delegate.retired = true;
                write(state, who, delegate)?;
            }
            Some(delegate) => {
                let detail = vec![
                    ("who", hex(who)),
                    ("generation", generation.to_string()),
                    ("seat", delegate.generation.to_string()),
                ];
                report(out, AnomalyKind::GenerationMismatch, detail);
            }
            None => report(out, AnomalyKind::SeatMissing, vec![("who", hex(who))]),
        },
        CloneEvent::MarketPermission(p) => {
            if let Some(mut delegate) = seat(state, p.who).filter(|d| d.generation == p.generation)
            {
                delegate.market_permissions.insert(p.market_id, p.allowed);
                write(state, p.who, delegate)?;
            }
        }
        CloneEvent::DelegateInflowSet(i) => {
            if let Some(mut delegate) = seat(state, i.who).filter(|d| d.generation == i.generation)
            {
                delegate.inflow.insert(
                    i.token,
                    Inflow {
                        remaining: i.remaining,
                        set: i.set,
                    },
                );
                write(state, i.who, delegate)?;
            }
        }
        CloneEvent::Deposited(flow) => deposited(state, at, out, clone, flow)?,
        CloneEvent::Initialized { .. }
        | CloneEvent::PausedSet { .. }
        | CloneEvent::Withdrew(_)
        | CloneEvent::Rescued(_)
        | CloneEvent::NoncesInvalidated { .. } => {}
    }
    Ok(())
}

/// `Deposited(actor, token, amount)` (EVENTS.md 5.4): the actor's seat spends its inflow cap of the token when one is
/// set; an amount above what is left is an anomaly, and the seat is not changed.
fn deposited(
    state: &mut DeploymentState,
    at: &LogAt,
    out: &mut EventOut,
    clone: Address,
    flow: CloneFlow,
) -> Result<(), ApplyError> {
    let Some(mut delegate) = state.book().delegate((clone, flow.by)).cloned() else {
        return Ok(());
    };
    let Some(inflow) = delegate
        .inflow
        .get_mut(&flow.token)
        .filter(|inflow| inflow.set)
    else {
        return Ok(());
    };
    match inflow.remaining.checked_sub(flow.amount) {
        Some(remaining) => {
            inflow.remaining = remaining;
            state
                .set::<Delegates>((clone, flow.by), Some(delegate))
                .map_err(|e| at.invariant(e))
        }
        None => {
            let detail = vec![
                ("actor", hex(flow.by)),
                ("amount", flow.amount.to_string()),
                ("remaining", inflow.remaining.to_string()),
            ];
            out.rows.anomalies.push(anomaly(
                at,
                clone,
                AnomalyKind::InflowAboveRemaining,
                detail,
            ));
            Ok(())
        }
    }
}

/// A registered clone's home market: the market of its first pool order record, and that record's placed tick (EVENTS.md
/// 7.5). Set once.
pub(crate) fn set_home(
    state: &mut DeploymentState,
    at: &LogAt,
    out: &mut EventOut,
    maker: Address,
    (market, tick): (MarketId, Tick),
) -> Result<(), ApplyError> {
    let Some(broker) = state.book().broker(maker) else {
        return Ok(());
    };
    if broker.home_market_id.is_some() {
        return Ok(());
    }
    let mut broker = broker.clone();
    broker.home_market_id = Some(market);
    broker.home_tick = Some(tick);
    state
        .set::<Brokers>(maker, Some(broker))
        .map_err(|e| at.invariant(e))?;
    out.homes.insert(maker);
    Ok(())
}
