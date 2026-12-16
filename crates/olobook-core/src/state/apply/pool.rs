//! Pool order events (EVENTS.md 4.6 to 4.9; 1.7 statuses; 1.8 settle, end, reopen; 4.13 their rows). Each
//! operation checks every condition of its section before it writes (CONTRIBUTING.md R10); Ops (4.10) applies the
//! same operations op by op.

use alloy_primitives::{Address, U256};

use crate::protocol::events::{Claimed, MakerLog};
use crate::protocol::grid::quote_up;
use crate::protocol::ids::{Ordinal, Tick};
use crate::state::apply::context::{CancelledRecord, EventOut, LogAt, NewOrder, PreviousBookLog};
use crate::state::apply::records::{Totals, add_to_pot, pool_status, sub};
use crate::state::apply::rows::{RowSide, order_event};
pub(crate) use crate::state::apply::terms::{Terms, attr};
use crate::state::apply::{clone, flows};
use crate::state::deployment::{DeploymentState, OrderKey, PositionKey, Positions};
use crate::state::error::{ApplyError, Check};
use crate::state::formulas::settle::{Settle, refund_of};
use crate::state::rows::OrderEventKind;
use crate::state::types::{PoolOrder, PoolStatus, SvtReference};

/// A log's own position, as an order's `closed` holds it: the log's block and index (EVENTS.md 1.8, end).
fn log_position(at: &LogAt) -> Ordinal {
    Ordinal {
        sub_index: 0,
        ..at.ordinal
    }
}

/// end(r, status, L) (EVENTS.md 1.8).
fn end(record: &mut PoolOrder, status: PoolStatus, at: &LogAt) {
    record.status = status;
    record.closed = Some((log_position(at), at.time));
    record.crossing = None;
}

/// Whether the record is just claimed at the current log (EVENTS.md 1.8): ended `claimed` by a `Claimed` of the
/// same order that is the log's previous book log.
fn just_claimed(
    record: &PoolOrder,
    key: PositionKey,
    previous: Option<PreviousBookLog>,
    at: &LogAt,
) -> bool {
    previous.is_some_and(|previous| {
        previous.claimed == Some(key)
            && record.status == PoolStatus::Claimed
            && record.closed.map(|(ordinal, _)| ordinal)
                == Some(Ordinal {
                    block: at.ordinal.block,
                    log_index: previous.log_index,
                    sub_index: 0,
                })
    })
}

/// The log index a row of a cancel or a modify groups under (EVENTS.md 4.13): the `Claimed`'s when it is the
/// log's previous book log and settled the same order, else the log's own.
fn call_log_index(key: PositionKey, previous: Option<PreviousBookLog>, at: &LogAt) -> u32 {
    previous
        .filter(|previous| previous.claimed == Some(key))
        .map_or(at.ordinal.log_index, |previous| previous.log_index)
}

/// The live (or just claimed) record at a position, for an event that acts on it.
fn record_at(
    state: &DeploymentState,
    at: &LogAt,
    key: PositionKey,
    previous: Option<PreviousBookLog>,
) -> Result<(PoolOrder, bool), ApplyError> {
    let record = state
        .book()
        .position(key)
        .ok_or(at.check(Check::PositionNotLive { pos: key.2 }))?;
    let just = just_claimed(record, key, previous, at);
    if !record.is_live() && !just {
        return Err(at.check(Check::PositionNotLive { pos: key.2 }));
    }
    Ok((record.clone(), just))
}

/// settle(r) (EVENTS.md 1.8): pays the record's unclaimed fills at its tick, its version's fee and share, and feeds
/// the pot. Returns what it paid.
fn settle(
    state: &mut DeploymentState,
    at: &LogAt,
    terms: &Terms,
    record: &mut PoolOrder,
) -> Result<Settle, ApplyError> {
    let paid = Settle::of(
        record.unclaimed,
        record.tick,
        record.is_bid,
        terms.fee_ppm,
        terms.maker_bps,
    )
    .map_err(|e| at.arithmetic(e))?;
    record
        .pay(paid.filled, paid.proceeds, paid.part)
        .map_err(|e| at.arithmetic(e))?;
    let protocol = sub(paid.fee, paid.part, "pot share").map_err(|e| at.arithmetic(e))?;
    add_to_pot(state, at, terms.quote_id, protocol)?;
    Ok(paid)
}

fn write(
    state: &mut DeploymentState,
    at: &LogAt,
    key: PositionKey,
    record: PoolOrder,
) -> Result<(), ApplyError> {
    state
        .set::<Positions>(key, Some(record))
        .map_err(|e| at.invariant(e))
}

/// A new order at a position (EVENTS.md 4.6; Ops PLACE, 4.10): checks, then the new record.
pub(crate) fn place(
    state: &mut DeploymentState,
    at: &LogAt,
    out: &mut EventOut,
    order: NewOrder,
    svt: Option<SvtReference>,
) -> Result<(), ApplyError> {
    let terms = Terms::of_current(state, at, order.market_id, order.version)?;
    let key = terms.position(order.pos);
    let previous = state.book().position(key).cloned();
    if previous.as_ref().is_some_and(PoolOrder::is_live) {
        return Err(at.check(Check::PositionLive { pos: order.pos }));
    }
    terms.require_rests(at, order.tick, order.stored)?;
    // The incarnation after the position's previous one (OLO_INDEXING 1.4).
    let incarnation = match &previous {
        None => 1,
        Some(record) => record
            .incarnation
            .checked_add(1)
            .ok_or(at.state("a position's incarnation past 2^32 − 1"))?,
    };
    let record = PoolOrder {
        pos: order.pos,
        incarnation,
        maker: order.maker,
        owner: attr(state, order.maker),
        is_bid: order.is_bid,
        tick: order.tick,
        q: order.q,
        placed_tick: order.tick,
        placed_amount: order.stored,
        open: order.stored,
        unclaimed: U256::ZERO,
        filled_total: U256::ZERO,
        claimed_total: U256::ZERO,
        proceeds_base_total: U256::ZERO,
        proceeds_quote_total: U256::ZERO,
        refunded_base_total: U256::ZERO,
        refunded_quote_total: U256::ZERO,
        maker_part_total: U256::ZERO,
        status: PoolStatus::Open,
        modifications: 0,
        queue: Some(at.ordinal),
        // Classified when the event ends (STATE.md 5.2).
        crossing: None,
        svt,
        last_fill: None,
        created: at.ordinal,
        created_tx: at.tx,
        created_time: at.time,
        closed: None,
    };
    write(state, at, key, record)?;
    flows::escrowed(state, at, out, &order)?;
    out.placed.push((key, order.maker, incarnation));
    clone::set_home(state, at, out, order.maker, (order.market_id, order.tick))?;
    out.arrived(OrderKey::Pool(key));
    terms.touch(out, order.maker);
    Ok(())
}

/// What a claim must match: a `Claimed`'s packed amount and data amount; an Ops CLAIM has none (EVENTS.md 4.10).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct ClaimLogged {
    pub(crate) amount: Option<U256>,
    pub(crate) proceeds: Option<U256>,
}

/// A claim (EVENTS.md 4.7; Ops CLAIM, 4.10): settle, then end when nothing is open.
pub(crate) fn claim(
    state: &mut DeploymentState,
    at: &LogAt,
    out: &mut EventOut,
    (maker, key): (Address, PositionKey),
    logged: ClaimLogged,
) -> Result<(), ApplyError> {
    let terms = Terms::of(state, at, key.0, key.1)?;
    let (mut record, _) = record_at(state, at, key, None)?;
    if record.unclaimed.is_zero() {
        return Err(at.check(Check::NothingUnclaimed { pos: key.2 }));
    }
    if let Some(amount) = logged.amount
        && amount != record.unclaimed
    {
        return Err(at.check(Check::Amount {
            what: "claimed amount",
            logged: amount,
            expected: record.unclaimed,
        }));
    }
    let before = RowSide::of(&record);
    let expected = Settle::of(
        record.unclaimed,
        record.tick,
        record.is_bid,
        terms.fee_ppm,
        terms.maker_bps,
    )
    .map_err(|e| at.arithmetic(e))?;
    if let Some(proceeds) = logged.proceeds
        && proceeds != expected.proceeds
    {
        return Err(at.check(Check::Amount {
            what: "claim proceeds",
            logged: proceeds,
            expected: expected.proceeds,
        }));
    }
    let paid = settle(state, at, &terms, &mut record)?;
    let after = if record.open.is_zero() {
        end(&mut record, PoolStatus::Claimed, at);
        None
    } else {
        record.status = pool_status(&record).ok_or(at.state("a live record with nothing left"))?;
        Some(RowSide::of(&record))
    };
    let row = order_event(at, &terms, key, &record, OrderEventKind::Claim)
        .seq(0, at.ordinal.log_index)
        .before(before)
        .after(after, record.open)
        .settled(&paid);
    out.rows.order_events.push(row.build());
    terms.touch(out, maker);
    out.changed(key.0);
    write(state, at, key, record)
}

/// A cancel (EVENTS.md 4.8; Ops CANCEL, 4.10). `logged_open` is the `Cancelled`'s packed amount; an Ops CANCEL has
/// none, and writes its settle as a row of its own (`split_settle`). Either gives out the record it ended with its
/// `open` just before, for the transaction's list of ended records (EVENTS.md 5.6).
pub(crate) fn cancel(
    state: &mut DeploymentState,
    at: &LogAt,
    out: &mut EventOut,
    (maker, key): (Address, PositionKey),
    logged_open: Option<U256>,
    previous: Option<PreviousBookLog>,
) -> Result<(), ApplyError> {
    let terms = Terms::of(state, at, key.0, key.1)?;
    let (mut record, just) = record_at(state, at, key, previous)?;
    if let Some(amount) = logged_open
        && amount != record.open
    {
        return Err(at.check(Check::Amount {
            what: "cancelled amount",
            logged: amount,
            expected: record.open,
        }));
    }
    let split_settle = logged_open.is_none();
    let call = call_log_index(key, previous, at);
    if just {
        reopen(&mut record);
    }
    let before = RowSide::of(&record);
    let paid = if record.unclaimed.is_zero() {
        Settle::default()
    } else {
        let paid = settle(state, at, &terms, &mut record)?;
        if split_settle {
            let claim = order_event(at, &terms, key, &record, OrderEventKind::Claim)
                .seq(0, call)
                .before(before)
                .after(Some(RowSide::of(&record)), record.open)
                .settled(&paid);
            out.rows.order_events.push(claim.build());
        }
        paid
    };
    let refund =
        refund_of(record.open, record.tick, record.is_bid).map_err(|e| at.arithmetic(e))?;
    record.add_refund(refund).map_err(|e| at.arithmetic(e))?;
    let ended = CancelledRecord {
        maker: record.maker,
        is_bid: record.is_bid,
        tick: record.tick,
        open: record.open,
    };
    out.ended.push((key, ended));
    record.open = U256::ZERO;
    end(&mut record, PoolStatus::Cancelled, at);
    let mut row = order_event(at, &terms, key, &record, OrderEventKind::Cancel)
        .before(before)
        .after(None, U256::ZERO)
        .refund(refund);
    row = if split_settle && !paid.filled.is_zero() {
        row.seq(1, call)
    } else {
        row.seq(0, call).settled(&paid)
    };
    out.rows.order_events.push(row.build());
    terms.touch(out, maker);
    out.changed(key.0);
    write(state, at, key, record)
}

/// reopen(r) (EVENTS.md 1.8): a record a `Claimed` just ended continues; its status is set by the caller.
fn reopen(record: &mut PoolOrder) {
    record.closed = None;
    record.status = PoolStatus::Filled;
}

/// A modify's new order: from a `Modified` word or an Ops MODIFY.
#[derive(Clone, Copy, Debug)]
pub(crate) struct NewTerms {
    pub(crate) tick: Tick,
    pub(crate) q: u8,
    pub(crate) stored: U256,
    /// The `Modified`'s old tick; an Ops MODIFY has none.
    pub(crate) old_tick: Option<Tick>,
}

/// A modify (EVENTS.md 4.9; Ops MODIFY, 4.10).
pub(crate) fn modify(
    state: &mut DeploymentState,
    at: &LogAt,
    out: &mut EventOut,
    (maker, key): (Address, PositionKey),
    new: NewTerms,
    previous: Option<PreviousBookLog>,
) -> Result<U256, ApplyError> {
    let terms = Terms::of_current(state, at, key.0, key.1)?;
    let (mut record, just) = record_at(state, at, key, previous)?;
    if let Some(old) = new.old_tick
        && old != record.tick
    {
        return Err(at.check(Check::OldTick {
            logged: old,
            tick: record.tick,
        }));
    }
    let ops = new.old_tick.is_none();
    let (o, t) = (record.open, record.tick);
    let kept = new.tick == t && new.stored == o;
    // A kept order need not meet minQuote (EVENTS.md 4.9; since v1-core 8ae05c4).
    if kept {
        terms.require_kept(at, new.tick, new.stored)?;
    } else {
        terms.require_rests(at, new.tick, new.stored)?;
    }
    if ops && kept && record.unclaimed.is_zero() {
        return Err(at.check(Check::KeptWithoutFills { pos: key.2 }));
    }
    let call = call_log_index(key, previous, at);
    if just {
        reopen(&mut record);
    }
    let before = RowSide::of(&record);
    let paid = if record.unclaimed.is_zero() {
        Settle::default()
    } else {
        let paid = settle(state, at, &terms, &mut record)?;
        if ops {
            let claim = order_event(at, &terms, key, &record, OrderEventKind::Claim)
                .seq(0, call)
                .before(before)
                .after(Some(RowSide::of(&record)), record.open)
                .settled(&paid);
            out.rows.order_events.push(claim.build());
        }
        paid
    };
    let (refund, escrow) = if kept {
        (U256::ZERO, U256::ZERO)
    } else {
        let refund = refund_of(o, t, record.is_bid).map_err(|e| at.arithmetic(e))?;
        let escrow = if record.is_bid {
            quote_up(new.stored, new.tick).map_err(|e| at.arithmetic(e))?
        } else {
            new.stored
        };
        (refund, escrow)
    };
    record.add_refund(refund).map_err(|e| at.arithmetic(e))?;
    record.tick = new.tick;
    record.q = new.q;
    record.open = new.stored;
    record.modifications = record
        .modifications
        .checked_add(1)
        .ok_or(at.state("a record's modifications past 2^32 − 1"))?;
    record.svt = None;
    record.status = pool_status(&record).ok_or(at.state("a modified record with nothing open"))?;
    // A new place in the queue when the order moves or grows (OLO_INDEXING 7, last paragraph).
    if new.tick != t || new.stored > o {
        record.queue = Some(at.ordinal);
        record.crossing = None;
        out.arrived(OrderKey::Pool(key));
    }
    let mut row = order_event(at, &terms, key, &record, OrderEventKind::Modify)
        .before(before)
        .after(Some(RowSide::of(&record)), record.open)
        .refund(refund)
        .escrow(escrow);
    row = if ops && !paid.filled.is_zero() {
        row.seq(1, call)
    } else {
        row.seq(0, call).settled(&paid)
    };
    out.rows.order_events.push(row.build());
    terms.touch(out, maker);
    out.changed(key.0);
    write(state, at, key, record).map(|()| o)
}

/// `Placed` (EVENTS.md 4.6).
pub(crate) fn placed(
    state: &mut DeploymentState,
    at: &LogAt,
    out: &mut EventOut,
    event: &MakerLog,
    svt: Option<SvtReference>,
) -> Result<(), ApplyError> {
    let word = &event.word;
    let order = NewOrder {
        market_id: word.market_id,
        version: word.version,
        pos: word.pos,
        maker: event.maker,
        is_bid: word.is_bid,
        tick: word.tick,
        q: word.q,
        stored: word.amount,
    };
    place(state, at, out, order, svt)?;
    logged(
        state,
        out,
        (word.market_id, word.version, word.pos),
        U256::ZERO,
    );
    Ok(())
}

/// The record at `key` a `Placed` or a `Modified` made or changed, with the `open` a `Modified` replaced, 0 for a
/// `Placed` (EVENTS.md 4.9, 5.6).
fn logged(state: &DeploymentState, out: &mut EventOut, key: PositionKey, replaced: U256) {
    out.logged = state
        .book()
        .position(key)
        .map(|record| ((key, record.incarnation), replaced));
}

/// `Claimed` (EVENTS.md 4.7).
pub(crate) fn claimed(
    state: &mut DeploymentState,
    at: &LogAt,
    out: &mut EventOut,
    event: &Claimed,
) -> Result<(), ApplyError> {
    let word = &event.word;
    let logged = ClaimLogged {
        amount: Some(word.amount),
        proceeds: Some(event.amount),
    };
    let key = (word.market_id, word.version, word.pos);
    claim(state, at, out, (event.maker, key), logged)
}

/// `Cancelled` (EVENTS.md 4.8).
pub(crate) fn cancelled(
    state: &mut DeploymentState,
    at: &LogAt,
    out: &mut EventOut,
    event: &MakerLog,
    previous: Option<PreviousBookLog>,
) -> Result<(), ApplyError> {
    let word = &event.word;
    let key = (word.market_id, word.version, word.pos);
    cancel(
        state,
        at,
        out,
        (event.maker, key),
        Some(word.amount),
        previous,
    )?;
    // The logged amount is the record's open just before, which `cancel` checked.
    out.cancelled = state.book().position(key).map(|record| {
        let ended = CancelledRecord {
            maker: record.maker,
            is_bid: record.is_bid,
            tick: record.tick,
            open: word.amount,
        };
        (key, ended)
    });
    Ok(())
}

/// `Modified` (EVENTS.md 4.9).
pub(crate) fn modified(
    state: &mut DeploymentState,
    at: &LogAt,
    out: &mut EventOut,
    event: &MakerLog,
    previous: Option<PreviousBookLog>,
) -> Result<(), ApplyError> {
    let word = &event.word;
    let key = (word.market_id, word.version, word.pos);
    let new = NewTerms {
        tick: word.tick,
        q: word.q,
        stored: word.amount,
        old_tick: word.old_tick,
    };
    let o = modify(state, at, out, (event.maker, key), new, previous)?;
    logged(state, out, key, o);
    Ok(())
}
