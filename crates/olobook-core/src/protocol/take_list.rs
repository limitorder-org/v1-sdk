//! A take's list (OLO_INDEXING 3.1): segments `kind u8 | len u16 | bytes[len]`, kind 0 pool entries `pos u32 | tick
//! u32` (at most 8,191 a segment), kind 1 batch groups `maker 20 | slot u16 | mask u8 | an entry tick u32 per bit of
//! mask`. The encoder splits a pool run into segments of at most 8,191 entries; the decoder refuses every list the
//! book's walk could refuse with BadTakeList anywhere in it (the book checks a segment only when its walk reaches it;
//! a list the SDK signs is whole). [`pool_entry_offsets`] gives each pool entry's byte offset, which a router flip
//! names (OLO_ROUTER "Flips").

use alloy_primitives::Address;
use thiserror::Error;

use crate::protocol::ids::{Pos, Slot};
use crate::protocol::packed::Packed;

/// The most pool entries one segment holds (OLO_INDEXING 3.1).
pub const POOL_SEGMENT_MAX: usize = 8_191;
/// A pool entry's bytes.
pub const POOL_ENTRY_BYTES: usize = 8;
/// A batch group's bytes before its ticks.
const GROUP_HEAD_BYTES: usize = 23;
/// A segment's header: kind u8 | len u16.
const SEGMENT_HEAD_BYTES: usize = 3;
const KIND_POOL: u8 = 0;
const KIND_BATCH: u8 = 1;

/// A list the book's walk refuses (BadTakeList), or one the encoder cannot write.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum TakeListError {
    /// A segment kind other than 0 and 1.
    #[error("segment at byte {at}: unknown kind {kind}")]
    Kind {
        /// The segment's offset.
        at: usize,
        /// Its kind.
        kind: u8,
    },
    /// A segment header or body running past the list.
    #[error("segment at byte {at} runs past the list")]
    SegmentPastEnd {
        /// The segment's offset.
        at: usize,
    },
    /// A kind 0 segment whose length is not a multiple of 8.
    #[error("pool segment at byte {at}: length {len} is no multiple of 8")]
    PoolLength {
        /// The segment's offset.
        at: usize,
        /// Its length.
        len: u16,
    },
    /// A batch group with mask 0 or above 15.
    #[error("batch group at byte {at}: mask {mask}")]
    Mask {
        /// The group's offset.
        at: usize,
        /// Its mask.
        mask: u8,
    },
    /// A batch group running past its segment.
    #[error("batch group at byte {at} runs past its segment")]
    GroupPastSegment {
        /// The group's offset.
        at: usize,
    },
    /// A group whose ticks are not one per bit of its mask.
    #[error("a batch group of mask {mask} with {ticks} ticks")]
    GroupTicks {
        /// The mask.
        mask: u8,
        /// The ticks given.
        ticks: usize,
    },
    /// A segment of more than 65,535 bytes, or a pool segment of more than 8,191 entries.
    #[error("a segment of {len} bytes")]
    SegmentTooLong {
        /// Its length.
        len: usize,
    },
}

/// A pool entry: the position and the taker's bound there, any u32 (0xffffffff an unbounded buy, 0 an unbounded sell).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PoolEntry {
    /// The position.
    pub pos: Pos,
    /// The entry's tick.
    pub tick: u32,
}

/// A batch group: a maker's slot, the indices it names, and an entry tick per index, in index order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BatchGroup {
    /// The maker.
    pub maker: Address,
    /// The slot.
    pub slot: Slot,
    /// The indices named, 1 to 15.
    pub mask: u8,
    /// One entry tick per bit of the mask, lowest index first.
    pub ticks: Vec<u32>,
}

/// A segment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Segment {
    /// Kind 0: pool entries.
    Pool(Vec<PoolEntry>),
    /// Kind 1: batch groups.
    Batch(Vec<BatchGroup>),
}

/// A whole take list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TakeList {
    /// The segments, walked in order.
    pub segments: Vec<Segment>,
}

/// One item of a list in walk order, as a builder adds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ListItem {
    /// A pool entry.
    Pool(PoolEntry),
    /// A batch group.
    Batch(BatchGroup),
}

impl TakeList {
    /// The list of these items in order: consecutive items of a kind share a segment, a pool run split every 8,191
    /// entries and a batch run before a segment would pass 65,535 bytes.
    pub fn of(items: impl IntoIterator<Item = ListItem>) -> Result<Self, TakeListError> {
        let mut segments: Vec<Segment> = Vec::new();
        for item in items {
            match (item, segments.last_mut()) {
                (ListItem::Pool(entry), Some(Segment::Pool(run)))
                    if run.len() < POOL_SEGMENT_MAX =>
                {
                    run.push(entry)
                }
                (ListItem::Pool(entry), _) => segments.push(Segment::Pool(vec![entry])),
                // A segment's bytes plus a group's 39: far below usize::MAX.
                (ListItem::Batch(group), Some(Segment::Batch(run)))
                    if batch_len(run)?.saturating_add(group_len(&group)?)
                        <= usize::from(u16::MAX) =>
                {
                    run.push(group);
                }
                (ListItem::Batch(group), _) => segments.push(Segment::Batch(vec![group])),
            }
        }
        Ok(Self { segments })
    }

    /// The pool entries alone, in order.
    pub fn pool(entries: impl IntoIterator<Item = PoolEntry>) -> Result<Self, TakeListError> {
        Self::of(entries.into_iter().map(ListItem::Pool))
    }

    /// The items in walk order.
    pub fn items(&self) -> impl Iterator<Item = ListItem> + '_ {
        self.segments
            .iter()
            .flat_map(|segment| -> Box<dyn Iterator<Item = ListItem> + '_> {
                match segment {
                    Segment::Pool(run) => Box::new(run.iter().copied().map(ListItem::Pool)),
                    Segment::Batch(run) => Box::new(run.iter().cloned().map(ListItem::Batch)),
                }
            })
    }

    /// The bytes.
    pub fn encode(&self) -> Result<Vec<u8>, TakeListError> {
        let mut out = Vec::new();
        for segment in &self.segments {
            match segment {
                Segment::Pool(run) => {
                    if run.len() > POOL_SEGMENT_MAX {
                        return Err(TakeListError::SegmentTooLong {
                            len: run.len().saturating_mul(POOL_ENTRY_BYTES),
                        });
                    }
                    // At most 8,191 entries of 8 bytes: 65,528 bytes, a u16.
                    head(
                        &mut out,
                        KIND_POOL,
                        run.len().saturating_mul(POOL_ENTRY_BYTES),
                    )?;
                    for entry in run {
                        out.extend_from_slice(&entry.pos.0.to_be_bytes());
                        out.extend_from_slice(&entry.tick.to_be_bytes());
                    }
                }
                Segment::Batch(run) => {
                    head(&mut out, KIND_BATCH, batch_len(run)?)?;
                    for group in run {
                        out.extend_from_slice(group.maker.as_slice());
                        out.extend_from_slice(&group.slot.0.to_be_bytes());
                        out.push(group.mask);
                        for tick in &group.ticks {
                            out.extend_from_slice(&tick.to_be_bytes());
                        }
                    }
                }
            }
        }
        Ok(out)
    }

    /// The list of `bytes`, refused if the book's walk would refuse any part of it.
    pub fn decode(bytes: &[u8]) -> Result<Self, TakeListError> {
        let mut segments = Vec::new();
        let mut list = Packed::new(bytes);
        while !list.is_done() {
            let at = list.at();
            let past = TakeListError::SegmentPastEnd { at };
            let kind = list.u8().ok_or(past)?;
            let len = list.u16().ok_or(past)?;
            let body = list.take(usize::from(len)).ok_or(past)?;
            segments.push(match kind {
                KIND_POOL => Segment::Pool(pool_segment(at, len, body)?),
                KIND_BATCH => Segment::Batch(batch_segment(at, body)?),
                other => return Err(TakeListError::Kind { at, kind: other }),
            });
        }
        Ok(Self { segments })
    }
}

fn head(out: &mut Vec<u8>, kind: u8, len: usize) -> Result<(), TakeListError> {
    let len16 = u16::try_from(len).map_err(|_| TakeListError::SegmentTooLong { len })?;
    out.push(kind);
    out.extend_from_slice(&len16.to_be_bytes());
    Ok(())
}

fn group_len(group: &BatchGroup) -> Result<usize, TakeListError> {
    let mask_ok = (1..=15).contains(&group.mask);
    let bits = usize::try_from(group.mask.count_ones()).unwrap_or(usize::MAX);
    if !mask_ok || bits != group.ticks.len() {
        return Err(TakeListError::GroupTicks {
            mask: group.mask,
            ticks: group.ticks.len(),
        });
    }
    // At most 4 ticks: 39 bytes.
    Ok(GROUP_HEAD_BYTES.saturating_add(bits.saturating_mul(4)))
}

fn batch_len(run: &[BatchGroup]) -> Result<usize, TakeListError> {
    run.iter().try_fold(0usize, |sum, group| {
        Ok(sum.saturating_add(group_len(group)?))
    })
}

fn pool_segment(at: usize, len: u16, body: &[u8]) -> Result<Vec<PoolEntry>, TakeListError> {
    if !usize::from(len).is_multiple_of(POOL_ENTRY_BYTES) {
        return Err(TakeListError::PoolLength { at, len });
    }
    let mut entries = Packed::new(body);
    let mut run = Vec::new();
    while let (Some(pos), Some(tick)) = (entries.u32(), entries.u32()) {
        run.push(PoolEntry {
            pos: Pos(pos),
            tick,
        });
    }
    Ok(run)
}

fn batch_segment(at: usize, body: &[u8]) -> Result<Vec<BatchGroup>, TakeListError> {
    let mut groups = Packed::new(body);
    let mut run = Vec::new();
    while !groups.is_done() {
        // A group's offset in the whole list: past the segment's 3-byte header.
        let offset = at
            .saturating_add(SEGMENT_HEAD_BYTES)
            .saturating_add(groups.at());
        let past = TakeListError::GroupPastSegment { at: offset };
        let maker = groups.address().ok_or(past)?;
        let slot = Slot(groups.u16().ok_or(past)?);
        let mask = groups.u8().ok_or(past)?;
        if !(1..=15).contains(&mask) {
            return Err(TakeListError::Mask { at: offset, mask });
        }
        let ticks = (0..mask.count_ones())
            .map(|_| groups.u32().ok_or(past))
            .collect::<Result<Vec<_>, _>>()?;
        run.push(BatchGroup {
            maker,
            slot,
            mask,
            ticks,
        });
    }
    Ok(run)
}

/// The byte offset in `list` of each pool entry, in walk order (OLO_ROUTER "Flips": a flip names its entry so).
pub fn pool_entry_offsets(list: &TakeList) -> Result<Vec<usize>, TakeListError> {
    // Offsets into a list held in memory: below usize::MAX, no sum saturates.
    let mut offsets = Vec::new();
    let mut at = 0usize;
    for segment in &list.segments {
        at = at.saturating_add(SEGMENT_HEAD_BYTES);
        match segment {
            Segment::Pool(run) => {
                for _ in run {
                    offsets.push(at);
                    // An in-memory list's offset: below usize::MAX.
                    at = at.saturating_add(POOL_ENTRY_BYTES);
                }
            }
            // An in-memory list's offset: below usize::MAX.
            Segment::Batch(run) => at = at.saturating_add(batch_len(run)?),
        }
    }
    Ok(offsets)
}

#[cfg(test)]
mod tests;
