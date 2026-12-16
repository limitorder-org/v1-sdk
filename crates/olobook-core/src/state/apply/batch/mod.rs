//! `BatchUpdated` (EVENTS.md 4.12; OLO_INDEXING 2, 3, 5.2 to 5.4, 7; ALGORITHMS.md 6.1): a call on a maker's slot,
//! checked against the words it must have logged, then its records, its rows and the slot's new words.

mod amounts;
mod records;

use alloy_primitives::U256;

use crate::protocol::batch_word::{BatchKind, MainWord, SettlementWord};
use crate::protocol::events::BatchUpdated;
use crate::state::apply::context::{EventOut, LogAt};
use crate::state::apply::pool::{Terms, attr};
use crate::state::apply::records::{add_to_pot, sub};
use crate::state::deployment::{DeploymentState, Slots};
use crate::state::error::{ApplyError, Check};
use crate::state::formulas::settle::{call_part, split};
use crate::state::rows::BatchUpdateRow;
use crate::state::types::BatchSlot;
use amounts::{IndexAmounts, IndexFault, IndexWords, Sets, expected_words, index_amounts};
use records::Call;

/// `BatchUpdated` (EVENTS.md 4.12).
pub(crate) fn batch_updated(
    state: &mut DeploymentState,
    at: &LogAt,
    out: &mut EventOut,
    event: &BatchUpdated,
) -> Result<(), ApplyError> {
    let packed = &event.packed;
    let terms = match packed.kind {
        BatchKind::Post | BatchKind::Replace | BatchKind::Modify => {
            Terms::of_current(state, at, packed.market_id, packed.version)?
        }
        BatchKind::Cancel | BatchKind::Claim => {
            Terms::of(state, at, packed.market_id, packed.version)?
        }
    };
    let key = (packed.market_id, packed.version, event.maker, packed.slot);
    let before = state.book().slot(key).cloned();
    let (word, set) = before
        .as_ref()
        .map_or((U256::ZERO, U256::ZERO), |slot| (slot.word, slot.set));
    let w = MainWord::decode(word, "BatchUpdated").map_err(|_| at.state("a slot's main word"))?;
    let b = SettlementWord::decode(set, "BatchUpdated")
        .map_err(|_| at.state("a slot's settlement word"))?;
    let logged = &event.main;
    let sets = Sets::of(packed.kind, packed.acted, &w, &b).map_err(|fault| {
        at.check(Check::BatchActed {
            acted: packed.acted,
            live: fault.live,
            filled: fault.filled,
        })
    })?;
    let (amounts, total, part) = call_amounts(at, &terms, packed.kind, &sets, (&w, &b, logged))?;
    check_words(at, packed.kind, &sets, (&w, &b), event)?;
    let protocol = sub(total, part, "pot share").map_err(|e| at.arithmetic(e))?;
    add_to_pot(state, at, terms.quote_id, protocol)?;
    let owner = attr(state, event.maker);
    let call = Call {
        at,
        terms: &terms,
        kind: packed.kind,
        key,
        owner,
        sets,
        w: &w,
        logged,
    };
    let old_orders = before
        .as_ref()
        .map(|slot| slot.orders.clone())
        .unwrap_or_default();
    let mut orders: [Option<crate::state::types::BatchOrder>; 4] = Default::default();
    let mut replaced = Vec::new();
    for ((i, new), (old, amounts)) in (0u8..4)
        .zip(orders.iter_mut())
        .zip(old_orders.iter().zip(amounts.iter()))
    {
        let (record, ended) = call.index(out, i, old.as_ref(), amounts)?;
        *new = record;
        if let (Some(old), Some(ended)) = (old, ended) {
            replaced.push((old.clone(), ended));
        }
    }
    let update_count = before
        .as_ref()
        .map_or(Some(1), |slot| slot.update_count.checked_add(1))
        .ok_or(at.state("a slot's updates past 2^32 − 1"))?;
    out.rows
        .batch_updates
        .push(update_row(at, event, owner, (word, set), (total, part)));
    let slot = BatchSlot {
        maker: event.maker,
        slot: packed.slot,
        word: event.word,
        set: event.set,
        update_count,
        orders,
    };
    for (before, ended) in &replaced {
        state.write_replaced(key, before, ended);
    }
    state
        .set::<Slots>(key, Some(slot))
        .map_err(|e| at.invariant(e))?;
    terms.touch(out, event.maker);
    out.changed(packed.market_id);
    Ok(())
}

/// The call's `batch_updates` row (SCHEMA.md 4.7): the slot, the words before as the state held them and after as
/// logged, and the call's exact fee and part.
fn update_row(
    at: &LogAt,
    event: &BatchUpdated,
    owner: alloy_primitives::Address,
    (word, set): (U256, U256),
    (fee, maker_part): (U256, U256),
) -> BatchUpdateRow {
    let packed = &event.packed;
    BatchUpdateRow {
        block_number: at.ordinal.block,
        log_index: at.ordinal.log_index,
        block_time: at.time,
        tx_hash: at.tx,
        market_id: packed.market_id,
        version: packed.version,
        maker: event.maker,
        owner,
        slot: packed.slot,
        kind: packed.kind,
        acted: packed.acted,
        word_before: word,
        set_before: set,
        word_after: event.word,
        set_after: event.set,
        fee,
        maker_part,
    }
}

/// Each index's amounts and the call's maker part split over them (EVENTS.md 4.12; ALGORITHMS.md 6.1), with the
/// rest checks of every index and the call-level checks of the split. Returns them, `F` and `part`.
fn call_amounts(
    at: &LogAt,
    terms: &Terms,
    kind: BatchKind,
    sets: &Sets,
    (w, b, logged): (&MainWord, &SettlementWord, &MainWord),
) -> Result<([IndexAmounts; 4], U256, U256), ApplyError> {
    let mut amounts = [IndexAmounts::default(); 4];
    for (i, slot) in (0u8..4).zip(amounts.iter_mut()) {
        let words = index_words(at, w, b, logged, i)?;
        *slot =
            index_amounts(kind, sets, i, &words, terms.fee_ppm).map_err(|fault| match fault {
                IndexFault::BaseBelowOpen => at.check(Check::BaseBelowOpen { index: i }),
                IndexFault::Arithmetic(e) => at.arithmetic(e),
            })?;
        check_rested(at, terms, kind, sets, i, &words, slot)?;
    }
    let fees = amounts.map(|a| a.fee);
    let (total, part) = call_part(fees, terms.maker_bps).map_err(|e| at.arithmetic(e))?;
    let parts = split(part, fees).map_err(|e| at.arithmetic(e))?;
    check_split(at, total, part, fees, parts)?;
    for (slot, share) in amounts.iter_mut().zip(parts) {
        slot.part = share;
    }
    Ok((amounts, total, part))
}

/// Index `i` of W, B and W'.
fn index_words(
    at: &LogAt,
    w: &MainWord,
    b: &SettlementWord,
    logged: &MainWord,
    i: u8,
) -> Result<IndexWords, ApplyError> {
    let at_i = usize::from(i);
    match (
        w.subs.get(at_i),
        w.sides.get(at_i),
        b.bases.get(at_i),
        logged.subs.get(at_i),
        logged.sides.get(at_i),
    ) {
        (Some(old), Some(old_bid), Some(base), Some(new), Some(new_bid)) => Ok(IndexWords {
            old: *old,
            old_bid: *old_bid,
            base: *base,
            new: *new,
            new_bid: *new_bid,
        }),
        _ => Err(at.state("a sub-order index above 3")),
    }
}

/// Every rested sub-order is on a maker tick and meets minQuote, but a kept one (`kept_i`), whose stored amount need
/// only be above 0 (since v1-core 8ae05c4); a modify's rested sub-order differs from W's in tick, stored amount
/// or side unless it had fills (EVENTS.md 4.12, "Checks").
fn check_rested(
    at: &LogAt,
    terms: &Terms,
    kind: BatchKind,
    sets: &Sets,
    i: u8,
    words: &IndexWords,
    amounts: &IndexAmounts,
) -> Result<(), ApplyError> {
    if !Sets::has(sets.rested, i) {
        return Ok(());
    }
    if amounts.kept {
        terms.require_kept(at, words.new.tick, amounts.stored)?;
    } else {
        terms.require_rests(at, words.new.tick, amounts.stored)?;
    }
    if kind == BatchKind::Modify && !words.old.is_empty() && words.base == words.old.open_units {
        let open =
            amounts::amount(words.old.open_units, words.old.q).map_err(|e| at.arithmetic(e))?;
        if words.new.tick == words.old.tick
            && amounts.stored == open
            && words.new_bid == words.old_bid
        {
            return Err(at.check(Check::BatchUnchanged { index: i }));
        }
    }
    Ok(())
}

/// EVENTS.md 4.12's call-level checks: `Σ part_i = part`; every `part_i ≤ fee_i`; `Σ (fee_i − part_i) = F − part`.
fn check_split(
    at: &LogAt,
    total: U256,
    part: U256,
    fees: [U256; 4],
    parts: [U256; 4],
) -> Result<(), ApplyError> {
    let mut given = U256::ZERO;
    let mut protocol = U256::ZERO;
    for (fee, share) in fees.into_iter().zip(parts) {
        if share > fee {
            return Err(at.check(Check::SplitSums));
        }
        given = given.checked_add(share).ok_or(at.check(Check::SplitSums))?;
        protocol = protocol
            .checked_add(fee.checked_sub(share).ok_or(at.check(Check::SplitSums))?)
            .ok_or(at.check(Check::SplitSums))?;
    }
    let expected = total.checked_sub(part).ok_or(at.check(Check::SplitSums))?;
    if given != part || protocol != expected {
        return Err(at.check(Check::SplitSums));
    }
    Ok(())
}

/// The expected words MUST equal W', and B' at the indices live in W'; W' has USED set (EVENTS.md 4.12; OLO_INDEXING
/// 5.2).
fn check_words(
    at: &LogAt,
    kind: BatchKind,
    sets: &Sets,
    (w, b): (&MainWord, &SettlementWord),
    event: &BatchUpdated,
) -> Result<(), ApplyError> {
    let (main, set) = expected_words(kind, sets, w, b, &event.main);
    let expected = main.encode().map_err(|e| at.invariant(e))?;
    if !event.main.used || expected != event.word {
        return Err(at.check(Check::BatchWord {
            what: "main",
            logged: event.word,
            expected,
        }));
    }
    let live = main.live_mask();
    let differs = (0u8..4)
        .zip(set.bases.iter().zip(event.settlement.bases.iter()))
        .any(|(i, (expected, logged))| Sets::has(live, i) && expected != logged);
    if differs {
        let expected = set.encode().map_err(|e| at.invariant(e))?;
        return Err(at.check(Check::BatchWord {
            what: "settlement",
            logged: event.set,
            expected,
        }));
    }
    Ok(())
}
