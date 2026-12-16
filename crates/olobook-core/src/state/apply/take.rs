//! `Take` (EVENTS.md 4.11; OLO_INDEXING 3, 4.4, 5.2, 5.6): each fill record in order, in the version the market key
//! names, then the exact sum's checks; its `takes` and `fills` rows, and the take appended to its market's window
//! (STATE.md 4.1).

use alloy_primitives::{Address, U256};

use crate::protocol::amount::{mul, pow10, units_of};
use crate::protocol::batch_word::{MainWord, SubOrder};
use crate::protocol::error::ArithmeticError;
use crate::protocol::events::Take;
use crate::protocol::fills::FillRecord;
use crate::protocol::ids::{Pos, Slot, Tick};
use crate::protocol::take_sum::take_sum;
use crate::state::apply::context::{EventOut, LogAt};
use crate::state::apply::pool::{Terms, attr};
use crate::state::apply::records::{add, batch_status, pool_status, sub};
use crate::state::deployment::{DeploymentState, Positions, Slots};
use crate::state::error::{ApplyError, Check};
use crate::state::rows::{FillRow, RowOrder, TakeRow};
use crate::state::types::{FillRef, PoolOrder, WindowTake};

/// One record's fill, as its row and the take's sum need it.
struct Filled {
    tick: Tick,
    units: u32,
    q: u8,
}

/// `Take` (EVENTS.md 4.11).
pub(crate) fn take(
    state: &mut DeploymentState,
    at: &LogAt,
    out: &mut EventOut,
    event: &Take,
) -> Result<(), ApplyError> {
    let terms = Terms::of(state, at, event.market_id, event.version)?;
    let owner = attr(state, event.taker);
    let mut filled = Vec::with_capacity(event.fills.len());
    for (index, record) in event.fills.iter().enumerate() {
        let sub_index = u32::try_from(index).map_err(|_| at.state("a take past 2^32 records"))?;
        let at = at.part(sub_index);
        let (row, fill) = match *record {
            FillRecord::Pool { pos, q, units } => {
                fill_pool(state, &at, &terms, event.buy_base, (pos, q, units))?
            }
            FillRecord::Batch {
                maker,
                slot,
                index,
                q,
                units,
            } => fill_batch(
                state,
                &at,
                &terms,
                event.buy_base,
                (maker, slot, index, q, units),
            )?,
        };
        out.rows.fills.push(FillRow {
            self_trade: row.owner == owner,
            ..row
        });
        filled.push(fill);
    }
    let (first_tick, last_tick) = check_sum(at, &terms, event, &filled)?;
    let fill_count =
        u32::try_from(filled.len()).map_err(|_| at.state("a take past 2^32 records"))?;
    out.rows.takes.push(TakeRow {
        fill_count,
        first_tick,
        last_tick,
        ..take_row(at, &terms, event, owner)
    });
    state.append_take(
        terms.market_id,
        WindowTake {
            ordinal: at.ordinal,
            time: at.time,
            version: terms.version,
            is_buy: event.buy_base,
            base: event.base_amount,
            quote: event.quote,
            fee: event.fee,
            first_tick,
            last_tick,
        },
    );
    terms.touch(out, event.taker);
    out.changed(terms.market_id);
    Ok(())
}

/// EVENTS.md 4.11's checks over the take: `Σ units × 10^q = baseAmount`, and the quote and fee the exact sum's.
/// Returns the ticks of its first and last record's orders.
fn check_sum(
    at: &LogAt,
    terms: &Terms,
    event: &Take,
    filled: &[Filled],
) -> Result<(Tick, Tick), ApplyError> {
    let sum = take_sum(
        filled.iter().map(|fill| (fill.units, fill.q, fill.tick)),
        event.buy_base,
        terms.fee_ppm,
    )
    .map_err(|e| at.arithmetic(e))?;
    for (what, logged, expected) in [
        ("base", event.base_amount, sum.base),
        ("quote", event.quote, sum.quote),
        ("fee", event.fee, sum.fee),
    ] {
        if logged != expected {
            return Err(at.check(Check::TakeSum {
                what,
                logged,
                expected,
            }));
        }
    }
    match (filled.first(), filled.last()) {
        (Some(first), Some(last)) => Ok((first.tick, last.tick)),
        // A take of no record does not decode (EVENTS.md 3.1.4).
        (None, _) | (_, None) => Err(at.state("a decoded take without fill records")),
    }
}

/// The take's `takes` row (SCHEMA.md 4.1), its fill count and ticks aside; the router columns are the epilogue's
/// (EVENTS.md 7.3).
fn take_row(at: &LogAt, terms: &Terms, event: &Take, owner: Address) -> TakeRow {
    TakeRow {
        block_number: at.ordinal.block,
        log_index: at.ordinal.log_index,
        block_time: at.time,
        tx_hash: at.tx,
        market_id: terms.market_id,
        version: terms.version,
        taker: event.taker,
        owner,
        is_buy: event.buy_base,
        base: event.base_amount,
        quote: event.quote,
        fee: event.fee,
        fill_count: 0,
        first_tick: Tick(0),
        last_tick: Tick(0),
        in_from: None,
        out_to: None,
        flows_known: None,
    }
}

/// The record's latest fill: this record of this take (EVENTS.md 4.11).
fn fill_ref(at: &LogAt) -> FillRef {
    FillRef {
        ordinal: at.ordinal,
        time: at.time,
        tx: at.tx,
    }
}

fn fill_check(at: &LogAt, what: &'static str) -> ApplyError {
    at.check(Check::Fill {
        sub_index: at.ordinal.sub_index,
        what,
    })
}

/// A pool record `(pos, q, units)`: the position live, on the side consumed, of the record's q, with the units open.
fn fill_pool(
    state: &mut DeploymentState,
    at: &LogAt,
    terms: &Terms,
    buy_base: bool,
    (pos, q, units): (Pos, u8, u32),
) -> Result<(FillRow, Filled), ApplyError> {
    let key = terms.position(pos);
    let mut record = state
        .book()
        .position(key)
        .filter(|record| record.is_live())
        .ok_or(fill_check(at, "the position is not live"))?
        .clone();
    if record.is_bid == buy_base {
        return Err(fill_check(
            at,
            "the order is on the side the take does not consume",
        ));
    }
    if record.q != q {
        return Err(fill_check(at, "the record's q is not the order's"));
    }
    let open_units = units_of(record.open, record.q).map_err(|e| at.invariant(e))?;
    if units > open_units {
        return Err(fill_check(at, "more units than the order has open"));
    }
    let amount = mul(
        U256::from(units),
        pow10(u32::from(q)).map_err(|e| at.arithmetic(e))?,
    )
    .map_err(|e| at.arithmetic(e))?;
    fill(&mut record, amount).map_err(|e| at.arithmetic(e))?;
    record.last_fill = Some(fill_ref(at));
    record.status = pool_status(&record).ok_or(at.state("a filled record with nothing left"))?;
    let row = FillRow {
        block_number: at.ordinal.block,
        log_index: at.ordinal.log_index,
        sub_index: at.ordinal.sub_index,
        block_time: at.time,
        market_id: terms.market_id,
        version: terms.version,
        order: RowOrder::Pool { pos },
        incarnation: record.incarnation,
        maker: record.maker,
        owner: record.owner,
        is_bid: record.is_bid,
        tick: record.tick,
        q,
        units,
        open_after: record.open,
        unclaimed_after: record.unclaimed,
        self_trade: false,
    };
    let fill = Filled {
        tick: record.tick,
        units,
        q,
    };
    state
        .set::<Positions>(key, Some(record))
        .map_err(|e| at.invariant(e))?;
    Ok((row, fill))
}

/// A batch record's fill in its slot's main word (EVENTS.md 4.11; OLO_INDEXING 5.2): the sub-order live, on the side
/// consumed, of the record's q, with the units open; returns the word with `open_i −= units` and the sub-order before.
fn take_from_word(
    at: &LogAt,
    word: U256,
    buy_base: bool,
    (index, q, units): (u8, u8, u32),
) -> Result<(U256, SubOrder), ApplyError> {
    let mut word =
        MainWord::decode(word, "BatchUpdated").map_err(|_| at.state("a slot's main word"))?;
    let i = usize::from(index);
    let (sub, side) = match (word.subs.get(i), word.sides.get(i)) {
        (Some(sub), Some(side)) => (*sub, *side),
        (None, _) | (_, None) => return Err(fill_check(at, "no such sub-order")),
    };
    if sub.is_empty() {
        return Err(fill_check(at, "the sub-order is not live"));
    }
    if side == buy_base {
        return Err(fill_check(
            at,
            "the sub-order is on the side the take does not consume",
        ));
    }
    if sub.q != q {
        return Err(fill_check(at, "the record's q is not the sub-order's"));
    }
    let open_units = sub
        .open_units
        .checked_sub(units)
        .ok_or(fill_check(at, "more units than the sub-order has open"))?;
    if let Some(sub) = word.subs.get_mut(i) {
        sub.open_units = open_units;
    }
    Ok((word.encode().map_err(|e| at.invariant(e))?, sub))
}

/// A batch record `(maker, slot, index, q, units)` (EVENTS.md 4.11): `open_i −= units` in the main word only, and on
/// the record open to unclaimed.
fn fill_batch(
    state: &mut DeploymentState,
    at: &LogAt,
    terms: &Terms,
    buy_base: bool,
    (maker, slot, index, q, units): (Address, Slot, u8, u8, u32),
) -> Result<(FillRow, Filled), ApplyError> {
    let key = (terms.market_id, terms.version, maker, slot);
    let mut value = state
        .book()
        .slot(key)
        .ok_or(fill_check(at, "the slot holds nothing"))?
        .clone();
    let (word, sub) = take_from_word(at, value.word, buy_base, (index, q, units))?;
    value.word = word;
    let amount = mul(
        U256::from(units),
        pow10(u32::from(q)).map_err(|e| at.arithmetic(e))?,
    )
    .map_err(|e| at.arithmetic(e))?;
    let record = value
        .orders
        .get_mut(usize::from(index))
        .and_then(Option::as_mut)
        .filter(|record| record.is_live())
        .ok_or(at.state("a live sub-order without its record"))?;
    record.open = sub_amount(at, record.open, amount)?;
    record.unclaimed = add(record.unclaimed, amount, "unclaimed").map_err(|e| at.arithmetic(e))?;
    record.filled_total =
        add(record.filled_total, amount, "filled").map_err(|e| at.arithmetic(e))?;
    record.last_fill = Some(fill_ref(at));
    record.status = batch_status(record).ok_or(at.state("a filled record with nothing left"))?;
    let row = FillRow {
        block_number: at.ordinal.block,
        log_index: at.ordinal.log_index,
        sub_index: at.ordinal.sub_index,
        block_time: at.time,
        market_id: terms.market_id,
        version: terms.version,
        order: RowOrder::Batch { slot, idx: index },
        incarnation: record.incarnation,
        maker,
        owner: record.owner,
        is_bid: record.is_bid,
        tick: record.tick,
        q,
        units,
        open_after: record.open,
        unclaimed_after: record.unclaimed,
        self_trade: false,
    };
    let fill = Filled {
        tick: sub.tick,
        units,
        q,
    };
    state
        .set::<Slots>(key, Some(value))
        .map_err(|e| at.invariant(e))?;
    Ok((row, fill))
}

fn sub_amount(at: &LogAt, a: U256, b: U256) -> Result<U256, ApplyError> {
    sub(a, b, "open").map_err(|e| at.arithmetic(e))
}

/// Fills `units × 10^q` of a pool record (EVENTS.md 4.11): moved from open to unclaimed.
fn fill(record: &mut PoolOrder, amount: U256) -> Result<(), ArithmeticError> {
    record.open = sub(record.open, amount, "open")?;
    record.unclaimed = add(record.unclaimed, amount, "unclaimed")?;
    record.filled_total = add(record.filled_total, amount, "filled")?;
    Ok(())
}
