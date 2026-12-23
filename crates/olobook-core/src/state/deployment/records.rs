//! A block's record as the undo record the writer stores (STATE.md 6.2) and as the rows the block wrote (SCHEMA.md 6,
//! steps 3 to 5); the records loaded back at a start (STATE.md 7, step 6), their warm range lists as the lengths the
//! journal holds (STATE.md 6.2); and the changes added to a block already applied: the balances the writer reads, in the
//! batch's last block (SYNC.md 5.1, step 4), and a token's metadata, in the block it became known with, the one that
//! registered the token or a later one (SYNC.md 5.3).

use alloy_primitives::{Address, U256};
use std::collections::BTreeMap;

use super::book_state::{SlotKey, VersionKey};
use super::entities::{self, Accounts, Change, EntityKey, RecordError, Tokens};
use super::journal::{BlockRecord, CursorPoint, OpenBlock, RowKey, WindowChange};
use super::{DeploymentState, Tables};
use crate::protocol::ids::{MarketId, TokenId};
use crate::state::error::{AmendError, UndoError};
use crate::state::hash::Terms;
use crate::state::tables::images::{PhysicalRow, batch_order_row};
use crate::state::tables::{RowWrite, Table};
use crate::state::types::{BatchOrder, Cursor};
use crate::state::undo::{RowChange, UndoRecord, WindowRecord};

/// One row a write changes: its key, and its image before and after (none: no row).
pub(super) struct RowEdit {
    key: RowKey,
    before: Option<Vec<u8>>,
    after: Option<Vec<u8>>,
}

/// The rows a write changes (STATE.md 6.1, "Database rows"): each row of the new value whose image is new or
/// differs; each row of the old value the new one has not, deleted, unless its table keeps a row per incarnation
/// (`pool_orders`, `batch_orders`: a newer record leaves the older one's row where it is).
pub(super) fn row_edits(old: Vec<PhysicalRow>, new: Vec<PhysicalRow>) -> Vec<RowEdit> {
    let mut old: BTreeMap<RowKey, Vec<u8>> = old
        .into_iter()
        .map(|row| ((row.table, row.key), row.row))
        .collect();
    let mut edits = Vec::new();
    for row in new {
        let key = (row.table, row.key);
        let before = old.remove(&key);
        if before.as_ref() != Some(&row.row) {
            edits.push(RowEdit {
                key,
                before,
                after: Some(row.row),
            });
        }
    }
    for (key, before) in old {
        if !key.0.keeps_rows() {
            edits.push(RowEdit {
                key,
                before: Some(before),
                after: None,
            });
        }
    }
    edits
}

impl OpenBlock {
    /// Records an event's row edits: a row's image before its first write in the event, and every image after.
    pub(super) fn record_rows(&mut self, edits: Vec<RowEdit>) {
        for RowEdit { key, before, after } in edits {
            if self.event_seen_rows.insert(key.clone()) {
                self.event_rows.push((key.clone(), before));
            }
            self.event_writes.push((key, after));
        }
    }
}

impl BlockRecord {
    /// Whether the block changed the entity.
    fn changed(&self, entity: EntityKey) -> bool {
        self.memory.iter().any(|change| change.entity() == entity)
    }

    /// The record as STATE.md 6.2 lays it out; `tables` are those of the state whose journal holds it. Refused when a
    /// warm range list is shorter than the length the journal holds of it.
    fn to_undo(&self, tables: &Tables) -> Result<UndoRecord, UndoError> {
        let memory = (self.memory.iter())
            .map(|change| change.to_record(tables))
            .collect::<Result<_, _>>()
            .map_err(|what| UndoError::BrokenInvariant {
                block: self.block,
                what,
            })?;
        Ok(UndoRecord {
            cursor: (self.cursor.block, self.cursor.hash, self.cursor.time),
            memory,
            rows: self
                .rows
                .iter()
                .map(|((table, key), previous)| RowChange {
                    table: table.code(),
                    key: key.clone(),
                    previous: previous.clone(),
                })
                .collect(),
            windows: self
                .windows
                .iter()
                .map(|(market, change)| WindowRecord {
                    market_id: market.0,
                    appended: change.appended,
                    dropped: change.dropped.clone(),
                    before: change.before,
                })
                .collect(),
        })
    }

    /// Block `block`'s record from its undo record. Its writes are committed already: none.
    fn from_undo(block: u64, undo: &UndoRecord) -> Result<Self, RecordError> {
        let memory = undo
            .memory
            .iter()
            .map(Change::from_record)
            .collect::<Result<_, _>>()?;
        let rows = undo
            .rows
            .iter()
            .map(|change| {
                let table = Table::from_code(change.table).ok_or(RecordError::Table {
                    table: change.table,
                })?;
                Ok(((table, change.key.clone()), change.previous.clone()))
            })
            .collect::<Result<_, RecordError>>()?;
        let mut windows: BTreeMap<MarketId, WindowChange> = BTreeMap::new();
        for window in &undo.windows {
            let change = WindowChange {
                appended: window.appended,
                dropped: window.dropped.clone(),
                before: window.before,
            };
            // One entry per market, in ascending market order (the order `to_undo` writes).
            let ascending = windows
                .last_key_value()
                .is_none_or(|(last, _)| last.0 < window.market_id);
            if !ascending {
                return Err(RecordError::Order { block });
            }
            windows.insert(MarketId(window.market_id), change);
        }
        let (cursor_block, hash, time) = undo.cursor;
        Ok(Self {
            block,
            cursor: CursorPoint {
                block: cursor_block,
                hash,
                time,
            },
            memory,
            rows,
            windows,
            writes: BTreeMap::new(),
        })
    }
}

/// A balance the writer read (SYNC.md 5.1, step 3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BalanceRead {
    /// The account.
    pub owner: Address,
    /// The token.
    pub token_id: TokenId,
    /// `balanceOf(tokenId, owner)` at the read block.
    pub balance: U256,
}

/// A token's metadata as read at a block (SYNC.md 5.3): none where the call reverted or its bytes did not decode, or
/// where nothing is read yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TokenMetadata {
    /// `symbol()`.
    pub symbol: Option<String>,
    /// `name()`.
    pub name: Option<String>,
    /// `decimals()`.
    pub decimals: Option<u8>,
    /// The block they were read at; 0 while they are not read.
    pub block: u64,
}

impl DeploymentState {
    /// Every row of the state (STATE.md 1), each position's and slot index's latest incarnation, encoded as a row
    /// write; by table code, then key.
    pub fn row_images(&self) -> Vec<RowWrite> {
        let mut rows: Vec<RowWrite> = entities::images(&self.tables)
            .into_iter()
            .map(|row| RowWrite {
                table: row.table,
                key: row.key,
                row: Some(row.row),
            })
            .collect();
        rows.sort_by(|a, b| (a.table, &a.key).cmp(&(b.table, &b.key)));
        rows
    }

    /// Block `block`'s undo record (STATE.md 6.2), as the writer stores it before compressing it: with the changes
    /// added to the block after it was applied (SYNC.md 5.1, 5.3). Refused when the journal holds no record of the
    /// block, and when a warm range list is shorter than the length the journal holds of it, which breaks an invariant
    /// (STATE.md 6.2): no record is made then, rather than a wrong one.
    pub fn undo_record(&self, block: u64) -> Result<UndoRecord, UndoError> {
        let record = (self.journal.tail.iter())
            .find(|record| record.block == block)
            .ok_or(UndoError::NotInJournal { block })?;
        record.to_undo(&self.tables)
    }

    /// The rows the journaled blocks above `after` wrote (SCHEMA.md 6, steps 3 to 5: a batch's state upserts and
    /// deletes), each with its image after the last write, none where the row was deleted; by table code, then key.
    /// Read them before `finalize` drops the batch's records: refused when a block above `after` is finalized, or its
    /// record was loaded (`load_journal`, `adopt_for_writer`) and no rollback undid it, so its rows are no longer
    /// held.
    pub fn row_writes(&self, after: u64) -> Result<Vec<RowWrite>, UndoError> {
        let through = self
            .journal
            .writes_from
            .max(self.book().cursor().finalized_block);
        if after < through {
            return Err(UndoError::WritesDropped { through });
        }
        let mut writes = BTreeMap::new();
        for record in self.journal.tail.iter().filter(|r| r.block > after) {
            writes.extend(record.writes.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        Ok(writes
            .into_iter()
            .map(|((table, key), row)| RowWrite { table, key, row })
            .collect())
    }

    /// Loads the journal from the undo records of `tail_blocks` (STATE.md 7, step 6): every block above the
    /// finalized one, oldest first, the last one the cursor's, each record's cursor the block before it (the first's
    /// the finalized block and hash, STATE.md 6.1). Refused, changing nothing, when the journal is not empty, a record
    /// does not decode, the blocks are not so, or a warm range list a record holds is empty, is no beginning of the
    /// state's list or is shorter than the one in an older record (STATE.md 7, step 6).
    pub fn load_journal(&mut self, records: &[(u64, UndoRecord)]) -> Result<(), RecordError> {
        let cursor = *self.book().cursor();
        if !self.journal.tail.is_empty() || self.journal.open.is_some() {
            return Err(RecordError::NotEmpty);
        }
        self.journal.tail = chained(&self.tables, &cursor, records)?;
        self.journal.writes_from = cursor.block;
        Ok(())
    }

    /// Writes the balances read at the batch's last block, the cursor's, as changes of that block (SYNC.md 5.1, step
    /// 4): each pair's `balance`, and its `read_block` the block. Refused, changing nothing, when the journal holds
    /// no record of the block or a pair is not in `accounts`.
    pub fn set_balances(&mut self, reads: &[BalanceRead]) -> Result<(), AmendError> {
        let block = self.book().cursor().block;
        self.amend(block, |state| {
            for read in reads {
                let key = (read.owner, read.token_id);
                let mut account = state.account(key).cloned().ok_or(AmendError::NoAccount {
                    owner: read.owner,
                    token_id: read.token_id,
                })?;
                account.balance = Some(read.balance);
                account.read_block = Some(block);
                state.set::<Accounts>(key, Some(account))?;
            }
            Ok(())
        })
    }

    /// Sets a token's metadata as a change of block `block` (SYNC.md 5.3): the block that registered the token, or a
    /// later one when the metadata became known after it. A rollback below `block` undoes it, and the token has the
    /// metadata it had before again.
    ///
    /// `block` must be one of the batch being made: applied, the cursor's or one before it, and neither committed nor
    /// published yet. A committed block's rows and undo record are written and its message is sent, so a change of it
    /// would be in this state alone. A block whose record was loaded is refused; one that this process committed since
    /// is not known here, and is the caller's to leave out.
    ///
    /// A token id names one token along one chain only: after a rollback, another listing can take it. A caller that
    /// read the metadata earlier compares the token's `address` and `registered_block` with those it read it for, right
    /// before this call.
    ///
    /// Refused, changing nothing, when the token is not registered, or was registered after `block`; when the state
    /// does not hold the rows of `block`, committed before the state was made or its journal loaded; when a block
    /// after `block` changed the token already, since that block's record holds the token as `block` left it (STATE.md
    /// 6.1); and when the journal holds no record of `block`.
    pub fn set_token_metadata(
        &mut self,
        block: u64,
        token_id: TokenId,
        metadata: TokenMetadata,
    ) -> Result<(), AmendError> {
        let mut token = self
            .book()
            .token(token_id)
            .cloned()
            .ok_or(AmendError::NoToken { token_id })?;
        if block < token.registered_block {
            return Err(AmendError::BeforeRegistration {
                token_id,
                block,
                registered: token.registered_block,
            });
        }
        let through = self.journal.writes_from;
        if block <= through {
            return Err(AmendError::Committed { block, through });
        }
        let changed = (self
            .journal
            .tail
            .iter()
            .filter(|record| record.block > block))
        .find(|record| record.changed(EntityKey::Tokens(token_id)));
        if let Some(later) = changed {
            return Err(AmendError::ChangedLater {
                token_id,
                block,
                later: later.block,
            });
        }
        token.symbol = metadata.symbol;
        token.name = metadata.name;
        token.decimals = metadata.decimals;
        token.metadata_block = metadata.block;
        self.amend(block, |state| {
            state.set::<Tokens>(token_id, Some(token))?;
            Ok(())
        })
    }

    /// Reopens block `block`'s record and applies `change` as one more event of it.
    fn amend(
        &mut self,
        block: u64,
        change: impl FnOnce(&mut Self) -> Result<(), AmendError>,
    ) -> Result<(), AmendError> {
        if self.journal.open.is_some() {
            return Err(AmendError::Applying);
        }
        let index = self
            .journal
            .tail
            .iter()
            .position(|record| record.block == block)
            .ok_or(AmendError::NotInJournal { block })?;
        let record = self.journal.tail.remove(index);
        self.journal.open = Some(OpenBlock::new(record));
        let result = self.in_event(change);
        if let Some(open) = self.journal.open.take() {
            let record = self.close(open);
            self.journal.tail.insert(index, record);
        }
        result
    }

    /// Writes the last row of a batch record a call ends and replaces in the same log (EVENTS.md 4.12, "Records":
    /// the old record ends and a new incarnation rests at its index). The slot holds the new one only, so the old
    /// record's ending is written here; its row before is the image of the record the slot held before the call.
    pub(crate) fn write_replaced(&mut self, key: SlotKey, before: &BatchOrder, after: &BatchOrder) {
        if let Some(open) = self.journal.open.as_mut() {
            open.record_rows(row_edits(
                vec![batch_order_row(key, before)],
                vec![batch_order_row(key, after)],
            ));
        }
    }
}

/// The journal `records` make at `cursor` (STATE.md 7, step 6): every block above the finalized one, oldest first, the
/// last one the cursor's, each record's cursor the block before it, the first's the finalized block and hash (STATE.md
/// 6.1). `tables` are the state's, at the same cursor. Shared by a load (`load_journal`) and a takeover
/// (`adopt_for_writer`, SYNC.md 7.3).
pub(super) fn chained(
    tables: &Tables,
    cursor: &Cursor,
    records: &[(u64, UndoRecord)],
) -> Result<Vec<BlockRecord>, RecordError> {
    let mut tail: Vec<BlockRecord> = Vec::with_capacity(records.len());
    for (block, undo) in records {
        let after = tail.last().map_or(cursor.finalized_block, |r| r.block);
        if *block <= after || *block > cursor.block {
            return Err(RecordError::Order { block: *block });
        }
        let record = BlockRecord::from_undo(*block, undo)?;
        let chained = match tail.last() {
            Some(previous) => record.cursor.block == previous.block,
            None => {
                record.cursor.block == cursor.finalized_block
                    && record.cursor.hash == cursor.finalized_hash
            }
        };
        if !chained {
            return Err(RecordError::Order { block: *block });
        }
        tail.push(record);
    }
    let last = tail.last().map_or(cursor.finalized_block, |r| r.block);
    if last != cursor.block {
        return Err(RecordError::Order {
            block: cursor.block,
        });
    }
    warm_lengths(tables, &mut tail)?;
    Ok(tail)
}

/// Turns the warm range lists of loaded records, oldest first, into the lengths the journal holds (STATE.md 6.2). Each
/// is not empty, is a beginning of the state's list and is no shorter than an older record's, `Absent` counting as the
/// list of length 0, or the records are refused (STATE.md 7, step 6).
fn warm_lengths(tables: &Tables, tail: &mut [BlockRecord]) -> Result<(), RecordError> {
    let mut lengths: BTreeMap<VersionKey, usize> = BTreeMap::new();
    for record in tail {
        let block = record.block;
        for change in &mut record.memory {
            let Change::WarmRanges(key, previous) = change else {
                continue;
            };
            let key = *key;
            let (len, terms) = match previous {
                None => (0, Terms::default()),
                Some(before)
                    if !before.value.is_empty()
                        && tables.book.warm_ranges(key).starts_with(&before.value) =>
                {
                    (before.value.len(), before.terms)
                }
                Some(_) => return Err(RecordError::WarmRanges { block }),
            };
            // Both are beginnings of the state's list, so the shorter is a beginning of the longer.
            if lengths.insert(key, len).is_some_and(|older| len < older) {
                return Err(RecordError::WarmRanges { block });
            }
            *change = Change::WarmGrown(key, len, terms);
        }
    }
    Ok(())
}
