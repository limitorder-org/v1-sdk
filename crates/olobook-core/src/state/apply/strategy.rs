//! A strategy's pair events (EVENTS.md 5.6; ALGORITHMS.md 11.4; SCHEMA.md 4.9): `PairSet` upserts a pair, keeping
//! its flip counts, and binds the positions where the strategy rested its legs in the transaction; `PairCancelled`
//! retires a pair, its counts going to the strategy's retired counts; each writes its `flip_pair_events` row, its kind
//! (hosted, updated, moved, cancelled) and its legs' amounts (after a `PairSet`, just before their cancels for a
//! `PairCancelled`). `Flipped` checks the leg against the live pair and the clone's record, writes its `flips` row
//! (`grown_by` against the leg's open just before the flip changed it, `round_trip` when it raised the pair's
//! `min(bid flips, ask flips)`), counts it on the leg's side and binds the leg's position when a flip rested it
//! there. A failed check is an anomaly: the state and the rows are not changed.

use alloy_primitives::{Address, U256};

use crate::protocol::events::{FlipLeg, PairWord};
use crate::protocol::ids::{Pos, Tick};
use crate::state::apply::context::{EventOut, LogAt, TxState};
use crate::state::apply::periphery::anomaly;
use crate::state::deployment::{Bindings, DeploymentState, FlipPairs, PositionKey, Strategies};
use crate::state::error::ApplyError;
use crate::state::rows::{AnomalyKind, FlipPairEventRow, FlipRow, PairEventKind};
use crate::state::types::{FlipPair, FlipStrategy};

/// An anomaly of a pair log (EVENTS.md 1.5, 5.6).
fn mismatch(
    out: &mut EventOut,
    at: &LogAt,
    strategy: Address,
    kind: AnomalyKind,
    (pair_id, what): (u32, &'static str),
) {
    let detail = vec![("pairId", pair_id.to_string()), ("check", what.to_owned())];
    out.rows.anomalies.push(anomaly(at, strategy, kind, detail));
}

/// The pair's position and tick on `is_bid`'s side.
fn side(pair: &FlipPair, is_bid: bool) -> (Pos, Tick) {
    if is_bid {
        (pair.bid_pos, pair.bid_tick)
    } else {
        (pair.ask_pos, pair.ask_tick)
    }
}

/// The position of the pair's leg on `is_bid`'s side, with its tick, when that position is bound to the pair (EVENTS.md
/// 5.6, "Pairs and legs"); none when it is bound to no pair or another.
fn bound_side(
    state: &DeploymentState,
    strategy: &FlipStrategy,
    pair: &FlipPair,
    is_bid: bool,
) -> Option<(PositionKey, Tick)> {
    let (pos, tick) = side(pair, is_bid);
    let binding = (strategy.strategy, pair.market_id, pair.version, pos);
    (state.book().binding(binding) == Some(pair.pair_id))
        .then_some(((pair.market_id, pair.version, pos), tick))
}

/// The `open` of the pair's leg on `is_bid`'s side right after a `PairSet` (EVENTS.md 5.6): the clone's live record at
/// the pair's position for that side, bound to the pair, on that side at the pair's tick for it, in the pair's version;
/// 0 for an empty or reserved leg.
fn open_after_set(
    state: &DeploymentState,
    strategy: &FlipStrategy,
    pair: &FlipPair,
    is_bid: bool,
) -> U256 {
    let Some((key, tick)) = bound_side(state, strategy, pair, is_bid) else {
        return U256::ZERO;
    };
    state
        .book()
        .position(key)
        .filter(|record| {
            record.is_live()
                && record.maker == strategy.broker
                && record.is_bid == is_bid
                && record.tick == tick
        })
        .map_or(U256::ZERO, |record| record.open)
}

/// The `open` of the pair's leg on `is_bid`'s side just before its cancel in this transaction (EVENTS.md 5.6): the
/// record of the clone at the pair's position for that side, bound to the pair, that a `Cancelled` or an Ops CANCEL of
/// this transaction ended on that side at the pair's tick for it; 0 when the leg was empty.
fn open_before_cancel(
    state: &DeploymentState,
    tx: &TxState,
    strategy: &FlipStrategy,
    pair: &FlipPair,
    is_bid: bool,
) -> U256 {
    let Some((key, tick)) = bound_side(state, strategy, pair, is_bid) else {
        return U256::ZERO;
    };
    tx.ended
        .get(&key)
        .filter(|ended| {
            ended.maker == strategy.broker && ended.is_bid == is_bid && ended.tick == tick
        })
        .map_or(U256::ZERO, |ended| ended.open)
}

/// The pair's `flip_pair_events` row (SCHEMA.md 4.9; EVENTS.md 5.6): its event's kind, the pair as its word gives it,
/// and its legs' amounts.
fn pair_row(
    at: &LogAt,
    strategy: &FlipStrategy,
    pair: &FlipPair,
    kind: PairEventKind,
    (bid_amount, ask_amount): (U256, U256),
) -> FlipPairEventRow {
    FlipPairEventRow {
        block_number: at.ordinal.block,
        log_index: at.ordinal.log_index,
        block_time: at.time,
        tx_hash: at.tx,
        strategy: strategy.strategy,
        clone: strategy.broker,
        owner: strategy.owner,
        pair_id: pair.pair_id,
        kind,
        market_id: pair.market_id,
        version: pair.version,
        bid_pos: pair.bid_pos,
        ask_pos: pair.ask_pos,
        bid_tick: pair.bid_tick,
        ask_tick: pair.ask_tick,
        bid_amount,
        ask_amount,
    }
}

/// Binds `pos` to `pair_id` when the strategy's clone has a record there that a `Placed` or an Ops PLACE created in
/// this transaction, still unbound, on the leg's side at the leg's tick; the record leaves the list (EVENTS.md 5.6).
fn bind(
    state: &mut DeploymentState,
    at: &LogAt,
    tx: &mut TxState,
    strategy: &FlipStrategy,
    (key, pair_id, is_bid, tick): (PositionKey, u32, bool, Tick),
) -> Result<(), ApplyError> {
    let Some(&(maker, incarnation)) = tx.unbound.get(&key) else {
        return Ok(());
    };
    let rested = state.book().position(key).is_some_and(|record| {
        maker == strategy.broker
            && record.incarnation == incarnation
            && record.is_bid == is_bid
            && record.tick == tick
    });
    if !rested {
        return Ok(());
    }
    tx.unbound.remove(&key);
    state
        .set::<Bindings>((strategy.strategy, key.0, key.1, key.2), Some(pair_id))
        .map_err(|e| at.invariant(e))
}

/// `PairSet(pairId, pair)`.
pub(crate) fn pair_set(
    state: &mut DeploymentState,
    at: &LogAt,
    tx: &mut TxState,
    out: &mut EventOut,
    (strategy, pair_id, word): (&FlipStrategy, u32, PairWord),
) -> Result<(), ApplyError> {
    let fail = |out: &mut EventOut, what| {
        mismatch(
            out,
            at,
            strategy.strategy,
            AnomalyKind::PairMismatch,
            (pair_id, what),
        );
    };
    if word.bid_tick >= word.ask_tick {
        fail(out, "bidTick < askTick");
        return Ok(());
    }
    if word.bid_pos == word.ask_pos {
        fail(out, "bidPos ≠ askPos");
        return Ok(());
    }
    if state
        .book()
        .version((word.market_id, word.version))
        .is_none()
    {
        fail(out, "the market listed and version one of its versions");
        return Ok(());
    }
    let key = (strategy.strategy, pair_id);
    // A pair amended, relocated or moved keeps its counts; a new one starts at 0. Its row's kind: hosted when the id is
    // not live before (ids are never reused), moved into a newer version, else updated.
    let live = state.book().flip_pair(key).copied();
    let (bid_flips, ask_flips) = live.map_or((0, 0), |pair| (pair.bid_flips, pair.ask_flips));
    let kind = match live {
        None => PairEventKind::Hosted,
        Some(pair) if word.version > pair.version => PairEventKind::Moved,
        Some(_) => PairEventKind::Updated,
    };
    let pair = FlipPair {
        strategy: strategy.strategy,
        pair_id,
        market_id: word.market_id,
        version: word.version,
        bid_pos: word.bid_pos,
        ask_pos: word.ask_pos,
        bid_tick: word.bid_tick,
        ask_tick: word.ask_tick,
        bid_flips,
        ask_flips,
    };
    state
        .set::<FlipPairs>(key, Some(pair))
        .map_err(|e| at.invariant(e))?;
    let legs = [
        (word.bid_pos, true, word.bid_tick),
        (word.ask_pos, false, word.ask_tick),
    ];
    for (pos, is_bid, tick) in legs {
        let position = (word.market_id, word.version, pos);
        bind(state, at, tx, strategy, (position, pair_id, is_bid, tick))?;
    }
    let amounts = (
        open_after_set(state, strategy, &pair, true),
        open_after_set(state, strategy, &pair, false),
    );
    let row = pair_row(at, strategy, &pair, kind, amounts);
    out.rows.flip_pair_events.push(row);
    Ok(())
}

/// `PairCancelled(pairId, pair)`.
pub(crate) fn pair_cancelled(
    state: &mut DeploymentState,
    at: &LogAt,
    tx: &TxState,
    out: &mut EventOut,
    (strategy, pair_id, word): (&FlipStrategy, u32, PairWord),
) -> Result<(), ApplyError> {
    let key = (strategy.strategy, pair_id);
    let Some(pair) = state.book().flip_pair(key).copied() else {
        let what = (pair_id, "the pair is live");
        mismatch(out, at, strategy.strategy, AnomalyKind::PairMismatch, what);
        return Ok(());
    };
    let logged = PairWord {
        bid_pos: pair.bid_pos,
        ask_pos: pair.ask_pos,
        bid_tick: pair.bid_tick,
        ask_tick: pair.ask_tick,
        market_id: pair.market_id,
        version: pair.version,
    };
    if word != logged {
        let what = (pair_id, "the word equals the pair");
        mismatch(out, at, strategy.strategy, AnomalyKind::PairMismatch, what);
        return Ok(());
    }
    // Its only retirement: its counts go to the strategy's (ALGORITHMS.md 11.4).
    let flips = pair.bid_flips.checked_add(pair.ask_flips);
    let mut retired = strategy.clone();
    retired.retired_flips = flips
        .and_then(|flips| retired.retired_flips.checked_add(flips))
        .ok_or(at.state("a strategy's flips past 2^64 − 1"))?;
    retired.retired_round_trips = retired
        .retired_round_trips
        .checked_add(pair.bid_flips.min(pair.ask_flips))
        .ok_or(at.state("a strategy's round trips past 2^64 − 1"))?;
    state
        .set::<Strategies>(strategy.strategy, Some(retired))
        .map_err(|e| at.invariant(e))?;
    state
        .set::<FlipPairs>(key, None)
        .map_err(|e| at.invariant(e))?;
    let amounts = (
        open_before_cancel(state, tx, strategy, &pair, true),
        open_before_cancel(state, tx, strategy, &pair, false),
    );
    let row = pair_row(at, strategy, &pair, PairEventKind::Cancelled, amounts);
    out.rows.flip_pair_events.push(row);
    Ok(())
}

/// In a move, the `open` of the pair's leg on `is_bid`'s side in the pair's version (`fromVersion`) just before its
/// `Cancelled` in this transaction, 0 when that side had no live leg there (EVENTS.md 5.6, `grown_by`). None when the
/// leg is still live there: a move cancels both live legs (FlipStrategy `_movePair`), and EVENTS.md 5.6 gives no
/// `before` for a leg it left: a `flip_leg_mismatch` anomaly, no row.
fn open_before_move(
    state: &DeploymentState,
    tx: &TxState,
    strategy: &FlipStrategy,
    pair: &FlipPair,
    is_bid: bool,
) -> Option<U256> {
    let Some((key, tick)) = bound_side(state, strategy, pair, is_bid) else {
        return Some(U256::ZERO);
    };
    let leg = |maker: Address, side: bool, at: Tick| {
        maker == strategy.broker && side == is_bid && at == tick
    };
    if let Some(ended) = tx.cancelled.get(&key)
        && leg(ended.maker, ended.is_bid, ended.tick)
    {
        return Some(ended.open);
    }
    let live = state
        .book()
        .position(key)
        .is_some_and(|record| record.is_live() && leg(record.maker, record.is_bid, record.tick));
    (!live).then_some(U256::ZERO)
}

/// Flipped's checks (EVENTS.md 5.6): the pair, the incarnation of the leg's record and `grown_by`, or the check that
/// failed.
fn flip_checked(
    state: &DeploymentState,
    tx: &TxState,
    strategy: &FlipStrategy,
    (pair_id, leg): (u32, FlipLeg),
) -> Result<(FlipPair, u32, U256), &'static str> {
    if !(leg.from_version.0 >= 1 && leg.from_version <= leg.version) {
        return Err("1 ≤ fromVersion ≤ version");
    }
    let current = state
        .book()
        .market(leg.market_id)
        .map(|market| market.current_version);
    if current != Some(leg.version) {
        return Err("version is the market's current version");
    }
    let Some(pair) = state
        .book()
        .flip_pair((strategy.strategy, pair_id))
        .copied()
    else {
        return Err("the pair is live");
    };
    let tick = if leg.is_bid {
        pair.bid_tick
    } else {
        pair.ask_tick
    };
    // A move logs each leg it grew before the `PairSet` that moves the pair into `version`, so its `Flipped` meets the
    // pair still in `fromVersion` (FlipStrategy `_movePair`).
    if (pair.market_id, pair.version) != (leg.market_id, leg.from_version) || tick != leg.tick {
        return Err("the pair is live at the leg's tick, in fromVersion");
    }
    let key = (leg.market_id, leg.version, leg.pos);
    let Some(record) = state.book().position(key) else {
        return Err("the clone's live record at the leg's position");
    };
    // The open the last `Modified` of the record in this transaction replaced, 0 when a `Placed` made it.
    let replaced = tx.logged.get(&(key, record.incarnation)).copied();
    let matches = record.is_live()
        && record.maker == strategy.broker
        && record.is_bid == leg.is_bid
        && record.tick == leg.tick
        && record.open == leg.stored;
    let Some(replaced) = replaced.filter(|_| matches) else {
        return Err("the clone's live record at the leg's position");
    };
    // `before`: the leg's open just before this flip changed it (FlipStrategy `_flipPair`, `_restMoved`).
    let before = if leg.from_version == leg.version {
        replaced
    } else {
        let Some(open) = open_before_move(state, tx, strategy, &pair, leg.is_bid) else {
            return Err("the move cancelled the pair's live leg in fromVersion");
        };
        open
    };
    let Some(grown_by) = leg
        .stored
        .checked_sub(before)
        .filter(|grown| !grown.is_zero())
    else {
        return Err("grown_by above 0");
    };
    Ok((pair, record.incarnation, grown_by))
}

/// `Flipped(caller, pairId, leg)`.
pub(crate) fn flipped(
    state: &mut DeploymentState,
    at: &LogAt,
    tx: &mut TxState,
    out: &mut EventOut,
    (strategy, caller, pair_id, leg): (&FlipStrategy, Address, u32, FlipLeg),
) -> Result<(), ApplyError> {
    let (mut pair, incarnation, grown_by) = match flip_checked(state, tx, strategy, (pair_id, leg))
    {
        Ok(checked) => checked,
        Err(what) => {
            let kind = AnomalyKind::FlipLegMismatch;
            mismatch(out, at, strategy.strategy, kind, (pair_id, what));
            return Ok(());
        }
    };
    let min_before = pair.bid_flips.min(pair.ask_flips);
    let count = if leg.is_bid {
        &mut pair.bid_flips
    } else {
        &mut pair.ask_flips
    };
    *count = count
        .checked_add(1)
        .ok_or(at.state("a pair's flips past 2^64 − 1"))?;
    let round_trip = pair.bid_flips.min(pair.ask_flips) > min_before;
    out.rows.flips.push(FlipRow {
        block_number: at.ordinal.block,
        log_index: at.ordinal.log_index,
        block_time: at.time,
        tx_hash: at.tx,
        strategy: strategy.strategy,
        caller,
        pair_id,
        market_id: leg.market_id,
        version: leg.version,
        from_version: leg.from_version,
        leg_pos: leg.pos,
        leg_incarnation: incarnation,
        leg_tick: leg.tick,
        leg_is_bid: leg.is_bid,
        leg_amount: leg.stored,
        grown_by,
        round_trip,
    });
    state
        .set::<FlipPairs>((strategy.strategy, pair_id), Some(pair))
        .map_err(|e| at.invariant(e))?;
    let key = (leg.market_id, leg.version, leg.pos);
    bind(
        state,
        at,
        tx,
        strategy,
        (key, pair_id, leg.is_bid, leg.tick),
    )
}
