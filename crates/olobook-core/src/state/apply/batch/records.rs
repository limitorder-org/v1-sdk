//! A `BatchUpdated`'s records and rows, index by index (EVENTS.md 4.12, "Records" and "Rows"; OLO_INDEXING 5.3, 7).

use alloy_primitives::{Address, U256};

use crate::protocol::batch_word::{BatchKind, MainWord, SubOrder};
use crate::protocol::ids::Ordinal;
use crate::state::apply::batch::amounts::{IndexAmounts, Sets, amount};
use crate::state::apply::context::{EventOut, LogAt};
use crate::state::apply::pool::Terms;
use crate::state::apply::records::{Totals, batch_status};
use crate::state::apply::rows::{RowSide, row};
use crate::state::deployment::{OrderKey, SlotKey};
use crate::state::error::ApplyError;
use crate::state::formulas::settle::Settle;
use crate::state::rows::{OrderEventKind, RowOrder};
use crate::state::types::{BatchOrder, BatchStatus};

/// The call being applied.
pub(crate) struct Call<'a> {
    pub(crate) at: &'a LogAt,
    pub(crate) terms: &'a Terms,
    pub(crate) kind: BatchKind,
    pub(crate) key: SlotKey,
    pub(crate) owner: Address,
    pub(crate) sets: Sets,
    pub(crate) w: &'a MainWord,
    pub(crate) logged: &'a MainWord,
}

/// end for a batch record (EVENTS.md 1.7): its ending status and log; no queue place (OLO_INDEXING 7, rule 1) and no
/// class (STATE.md 5.2).
fn end(record: &mut BatchOrder, status: BatchStatus, at: &LogAt) {
    record.status = status;
    record.closed = Some((
        Ordinal {
            sub_index: 0,
            ..at.ordinal
        },
        at.time,
    ));
    record.queue = None;
    record.crossing = None;
}

/// Whether a rested sub-order keeps its queue place (OLO_INDEXING 7, rule 3): the sub-order before was live, on the
/// same side, at the same tick, and the new stored amount is at most its open amount before.
fn keeps_place(
    at: &LogAt,
    (old, old_bid): (SubOrder, bool),
    (new, new_bid): (SubOrder, bool),
) -> Result<bool, ApplyError> {
    if old.is_empty() || old_bid != new_bid || old.tick != new.tick {
        return Ok(false);
    }
    let before = amount(old.open_units, old.q).map_err(|e| at.arithmetic(e))?;
    let after = amount(new.open_units, new.q).map_err(|e| at.arithmetic(e))?;
    Ok(after <= before)
}

/// Index `i` of a main word: its sub-order and side.
fn at_index(at: &LogAt, word: &MainWord, i: usize) -> Result<(SubOrder, bool), ApplyError> {
    match (word.subs.get(i), word.sides.get(i)) {
        (Some(sub), Some(side)) => Ok((*sub, *side)),
        (None, _) | (_, None) => Err(at.state("a sub-order index above 3")),
    }
}

impl Call<'_> {
    fn row(&self, at: &LogAt, record: &BatchOrder) -> crate::state::apply::rows::RowBuilder {
        row(
            at,
            self.terms,
            RowOrder::Batch {
                slot: self.key.3,
                idx: record.idx,
            },
            record.incarnation,
            (self.key.2, record.owner),
            OrderEventKind::Batch(self.kind),
        )
    }

    /// Index `i`: its record after the call and, when the call ended its record and rested a new incarnation there,
    /// the old record as it ended; and their rows.
    pub(crate) fn index(
        &self,
        out: &mut EventOut,
        i: u8,
        old: Option<&BatchOrder>,
        amounts: &IndexAmounts,
    ) -> Result<(Option<BatchOrder>, Option<BatchOrder>), ApplyError> {
        let at = self.at.part(u32::from(i));
        let (settled, claimed, rested) = (
            Sets::has(self.sets.settled, i),
            Sets::has(self.sets.claimed, i),
            Sets::has(self.sets.rested, i),
        );
        if !(settled || claimed || rested) {
            return Ok((old.cloned(), None));
        }
        let index = Index {
            i,
            at,
            before: at_index(&at, self.w, usize::from(i))?,
            after: at_index(&at, self.logged, usize::from(i))?,
            settled,
            continued: self.kind == BatchKind::Modify && settled && rested,
        };
        let mut current = None;
        if settled || claimed {
            current = Some(self.pay(out, &index, old, amounts)?);
        }
        if rested && !index.continued {
            let ended = current.take();
            return Ok((Some(self.rest(out, &index, old, amounts)?), ended));
        }
        Ok((current, None))
    }

    /// The index's current record, paid (K, S), and ended or continued (EVENTS.md 4.12, "Records": the first three
    /// cases); its row, seq 0.
    fn pay(
        &self,
        out: &mut EventOut,
        index: &Index,
        old: Option<&BatchOrder>,
        amounts: &IndexAmounts,
    ) -> Result<BatchOrder, ApplyError> {
        let at = &index.at;
        let mut record = old
            .filter(|record| record.is_live())
            .ok_or(at.state("a live sub-order without its record"))?
            .clone();
        let before = RowSide::of_batch(&record);
        record
            .pay(amounts.fills, amounts.proceeds, amounts.part)
            .map_err(|e| at.arithmetic(e))?;
        record
            .add_refund(amounts.refund)
            .map_err(|e| at.arithmetic(e))?;
        let paid = Settle {
            filled: amounts.fills,
            fee: amounts.fee,
            part: amounts.part,
            proceeds: amounts.proceeds,
        };
        let mut builder = self
            .row(at, &record)
            .seq(0, at.ordinal.log_index)
            .before(before)
            .settled(&paid)
            .refund(amounts.refund)
            .give_back(amounts.give_back);
        let ((old_sub, old_bid), (new_sub, new_bid)) = (index.before, index.after);
        if index.continued {
            record.tick = new_sub.tick;
            record.q = new_sub.q;
            record.is_bid = new_bid;
            record.open = amounts.stored;
            record.modifications = record
                .modifications
                .checked_add(1)
                .ok_or(at.state("a record's modifications past 2^32 − 1"))?;
            record.status =
                batch_status(&record).ok_or(at.state("a modified sub-order with nothing open"))?;
            if !keeps_place(at, (old_sub, old_bid), (new_sub, new_bid))? {
                record.queue = Some(at.ordinal);
                record.crossing = None;
                out.arrived(OrderKey::Batch(self.key, index.i));
            }
            builder = builder
                .after(Some(RowSide::of_batch(&record)), record.open)
                .escrow(amounts.escrow);
        } else if index.settled || old_sub.open_units == 0 {
            record.open = U256::ZERO;
            let status = if index.settled && record.filled_total.is_zero() {
                BatchStatus::Cancelled
            } else {
                BatchStatus::Settled
            };
            end(&mut record, status, at);
            builder = builder.after(None, U256::ZERO);
        } else {
            record.status =
                batch_status(&record).ok_or(at.state("a paid sub-order with nothing left"))?;
            builder = builder.after(Some(RowSide::of_batch(&record)), record.open);
        }
        out.rows.order_events.push(builder.build());
        Ok(record)
    }

    /// A new incarnation at the index (EVENTS.md 4.12, "Records": the last case), its queue ordinal per OLO_INDEXING 7
    /// (a kept place inherits the old record's ordinal and class); its row, seq 1.
    fn rest(
        &self,
        out: &mut EventOut,
        index: &Index,
        old: Option<&BatchOrder>,
        amounts: &IndexAmounts,
    ) -> Result<BatchOrder, ApplyError> {
        let at = &index.at;
        let incarnation = match old {
            None => 1,
            Some(record) => record
                .incarnation
                .checked_add(1)
                .ok_or(at.state("a sub-order's incarnation past 2^32 − 1"))?,
        };
        let (new_sub, new_bid) = index.after;
        let keep = keeps_place(at, index.before, index.after)?;
        let (queue, crossing) = match (keep, old) {
            (true, Some(old)) => (old.queue, old.crossing),
            (true, None) | (false, _) => (Some(at.ordinal), None),
        };
        let record = BatchOrder {
            idx: index.i,
            incarnation,
            owner: self.owner,
            is_bid: new_bid,
            tick: new_sub.tick,
            q: new_sub.q,
            placed_tick: new_sub.tick,
            placed_amount: amounts.stored,
            open: amounts.stored,
            unclaimed: U256::ZERO,
            filled_total: U256::ZERO,
            claimed_total: U256::ZERO,
            proceeds_base_total: U256::ZERO,
            proceeds_quote_total: U256::ZERO,
            refunded_base_total: U256::ZERO,
            refunded_quote_total: U256::ZERO,
            maker_part_total: U256::ZERO,
            status: BatchStatus::Open,
            modifications: 0,
            queue,
            crossing,
            last_fill: None,
            created: at.ordinal,
            created_tx: at.tx,
            created_time: at.time,
            closed: None,
        };
        if crossing.is_none() {
            out.arrived(OrderKey::Batch(self.key, index.i));
        }
        let builder = self
            .row(at, &record)
            .seq(1, at.ordinal.log_index)
            .after(Some(RowSide::of_batch(&record)), record.open)
            .escrow(amounts.escrow);
        out.rows.order_events.push(builder.build());
        Ok(record)
    }
}

/// One index of a call: its part of the log, its sub-order and side in W and in W', and what the call does to it.
struct Index {
    i: u8,
    at: LogAt,
    before: (SubOrder, bool),
    after: (SubOrder, bool),
    settled: bool,
    continued: bool,
}
