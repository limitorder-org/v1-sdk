//! A `Take`'s fills (EVENTS.md 3.1.4; OLO_INDEXING 4.4): segments `kind u8 | len u24 | records[len]`; kind 0 holds
//! pool records `pos u32 | q u8 | units u32`, kind 1 batch groups `maker 20 | slot u16 | n u8 | n × (index u8 | q u8
//! | units u32)`. They end exactly at the fills' end, with as many records as the packed word's `count`.

use alloy_primitives::{Address, U256};

use crate::protocol::amount::MAX_Q;
use crate::protocol::error::FillsError;
use crate::protocol::ids::{Pos, Slot};
use crate::protocol::packed::Packed;

/// A pool record's bytes.
const POOL_RECORD: usize = 9;

/// One fill record, in the order of the fills: its index is its `sub_index` (EVENTS.md 1.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FillRecord {
    /// A pool order's fill.
    Pool {
        /// The position.
        pos: Pos,
        /// The order's q.
        q: u8,
        /// The units of `10^q` filled, at least 1.
        units: u32,
    },
    /// A batch sub-order's fill.
    Batch {
        /// The slot's maker.
        maker: Address,
        /// The slot.
        slot: Slot,
        /// The sub-order's index, 0 to 3.
        index: u8,
        /// The sub-order's q.
        q: u8,
        /// The units of `10^q` filled, at least 1.
        units: u32,
    },
}

/// Parses a take's fills (EVENTS.md 3.1.4). Errors: a kind other than 0 and 1; a segment of length 0; a segment
/// running past the fills; a batch group running past its segment (a segment's records are exactly its `len` bytes); a
/// pool segment whose length is not a multiple of 9; a group with `n = 0` or an index above 3; a record of 0 units or
/// with `q > 25`; a record count other than `count`; a `count` of 0.
pub fn parse_fills(fills: &[u8], count: U256) -> Result<Vec<FillRecord>, FillsError> {
    if count.is_zero() {
        return Err(FillsError::NoRecords);
    }
    let mut input = Packed::new(fills);
    let mut records = Vec::new();
    while !input.is_done() {
        let at = input.at();
        let (kind, len) = match (input.u8(), input.u24()) {
            (Some(kind), Some(len)) => (
                kind,
                usize::try_from(len).map_err(|_| FillsError::SegmentPastEnd { at })?,
            ),
            (None, _) | (_, None) => return Err(FillsError::HeaderPastEnd { at }),
        };
        if len == 0 {
            return Err(FillsError::EmptySegment { at });
        }
        let body_at = input.at();
        let body = input.take(len).ok_or(FillsError::SegmentPastEnd { at })?;
        match kind {
            0 => pool_segment(body, at, body_at, &mut records)?,
            1 => batch_segment(body, body_at, &mut records)?,
            kind => return Err(FillsError::UnknownKind { at, kind }),
        }
    }
    if U256::from(records.len()) != count {
        return Err(FillsError::CountMismatch {
            count,
            records: records.len(),
        });
    }
    Ok(records)
}

fn pool_segment(
    body: &[u8],
    at: usize,
    body_at: usize,
    records: &mut Vec<FillRecord>,
) -> Result<(), FillsError> {
    if !body.len().is_multiple_of(POOL_RECORD) {
        return Err(FillsError::PoolLength {
            at,
            len: body.len(),
        });
    }
    let mut input = Packed::new(body);
    while !input.is_done() {
        let at = offset(body_at, input.at());
        let short = FillsError::SegmentPastEnd { at };
        let pos = Pos(input.u32().ok_or(short)?);
        let q = input.u8().ok_or(short)?;
        let units = input.u32().ok_or(short)?;
        check_record(at, q, units)?;
        records.push(FillRecord::Pool { pos, q, units });
    }
    Ok(())
}

fn batch_segment(
    body: &[u8],
    body_at: usize,
    records: &mut Vec<FillRecord>,
) -> Result<(), FillsError> {
    let mut input = Packed::new(body);
    while !input.is_done() {
        let at = offset(body_at, input.at());
        let past = FillsError::GroupPastSegment { at };
        let maker = input.address().ok_or(past)?;
        let slot = Slot(input.u16().ok_or(past)?);
        let n = input.u8().ok_or(past)?;
        if n == 0 {
            return Err(FillsError::EmptyGroup { at });
        }
        for _ in 0..n {
            let at = offset(body_at, input.at());
            let (index, q, units) = match (input.u8(), input.u8(), input.u32()) {
                (Some(index), Some(q), Some(units)) => (index, q, units),
                (None, _, _) | (_, None, _) | (_, _, None) => return Err(past),
            };
            if index > 3 {
                return Err(FillsError::IndexAbove3 { at, index });
            }
            check_record(at, q, units)?;
            records.push(FillRecord::Batch {
                maker,
                slot,
                index,
                q,
                units,
            });
        }
    }
    Ok(())
}

/// Every record fills at least one unit, at `q ≤ 25` (EVENTS.md 3.1.4).
fn check_record(at: usize, q: u8, units: u32) -> Result<(), FillsError> {
    if units == 0 {
        return Err(FillsError::ZeroUnits { at });
    }
    if q > MAX_Q {
        return Err(FillsError::QAbove25 { at, q });
    }
    Ok(())
}

/// An offset in the fills, for an error: the body's offset plus one inside it, both within the fills' length.
fn offset(body_at: usize, inside: usize) -> usize {
    // The error's field only: both are offsets within one byte slice.
    body_at.saturating_add(inside)
}

#[cfg(test)]
mod tests;
