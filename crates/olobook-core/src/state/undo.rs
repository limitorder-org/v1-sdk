//! A block's undo record (STATE.md 6.2), as the writer stores it in `tail_blocks.undo` before compressing it: the
//! cursor before the block, the memory entities' values before their first change, the table rows' values before
//! their first write, and the take windows' changes; in the canonical encoding (STATE.md 8.1).

use alloy_primitives::B256;

use crate::state::encoding::{decode, encode, fields};
use crate::state::error::CanonicalError;
use crate::state::types::WindowTake;

/// One entity's value before the block's first change of it (STATE.md 6.2, `memory`): its kind, the encoding of its key,
/// the encoding of its value or none for `Absent`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemoryChange {
    /// `entity_kind`.
    pub kind: u8,
    /// The key's encoding.
    pub key: Vec<u8>,
    /// The value's encoding before the change; none: it did not exist.
    pub previous: Option<Vec<u8>>,
}

/// One table row's value before the block's first write of it (STATE.md 6.2, `rows`): its table's code, the encoding
/// of its primary key, the encoding of the whole row or none for `Absent`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowChange {
    /// `table`.
    pub table: u8,
    /// The primary key's encoding.
    pub key: Vec<u8>,
    /// The row's encoding before the write; none: it did not exist.
    pub previous: Option<Vec<u8>>,
}

/// One market's take window changes in the block (STATE.md 6.2, `windows`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowRecord {
    /// The market.
    pub market_id: u32,
    /// Takes appended.
    pub appended: u32,
    /// Takes dropped from the front, in order.
    pub dropped: Vec<WindowTake>,
    /// The `before` at the block's start.
    pub before: Option<WindowTake>,
}

/// A block's undo record (STATE.md 6.2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UndoRecord {
    /// The cursor before the block: block, hash, time.
    pub cursor: (u64, B256, u64),
    /// In the order recorded.
    pub memory: Vec<MemoryChange>,
    /// In the order recorded.
    pub rows: Vec<RowChange>,
    /// By market.
    pub windows: Vec<WindowRecord>,
}

fields!(MemoryChange {
    kind,
    key,
    previous
});
fields!(RowChange {
    table,
    key,
    previous
});
fields!(WindowRecord {
    market_id,
    appended,
    dropped,
    before
});
fields!(UndoRecord {
    cursor,
    memory,
    rows,
    windows
});

impl UndoRecord {
    /// Its canonical encoding (STATE.md 6.2: then compressed by the writer).
    pub fn to_bytes(&self) -> Vec<u8> {
        encode(self)
    }

    /// The record `bytes` encode; anything else is refused.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, CanonicalError> {
        decode(bytes)
    }
}
