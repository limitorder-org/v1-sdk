//! A block's record as the undo record the writer stores (STATE.md 6.2) and as the rows the block wrote (SCHEMA.md 6,
//! steps 3 to 5); the records loaded back at a start (STATE.md 7, step 6); and the changes the writer adds to a block
//! it has applied: the balances it reads, in the batch's last block (SYNC.md 5.1, step 4), and a token's metadata, in
//! the block that registered it (SYNC.md 5.3).

use alloy_primitives::{Address, U256};
use std::collections::BTreeMap;

use super::DeploymentState;
use super::book_state::SlotKey;
use super::entities::{self, Accounts, Change, RecordError, Tokens};
use super::journal::{BlockRecord, CursorPoint, OpenBlock, RowKey, WindowChange};
use crate::protocol::ids::{MarketId, TokenId};
use crate::state::error::{AmendError, UndoError};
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
    /// The record as STATE.md 6.2 lays it out.
    fn to_undo(&self) -> UndoRecord {
        UndoRecord {
            cursor: (self.cursor.block, self.cursor.hash, self.cursor.time),
            memory: self.memory.iter().map(Change::to_record).collect(),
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
        }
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

/// A token's metadata as read at the head of the round that registered it (SYNC.md 5.3): none where the call reverted
/// or its bytes did not decode.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TokenMetadata {
    /// `symbol()`.
    pub symbol: Option<String>,
    /// `name()`.
    pub name: Option<String>,
    /// `decimals()`.
    pub decimals: Option<u8>,
    /// The head they were read at.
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

    /// Block `block`'s undo record (STATE.md 6.2), while the journal holds it, as the writer stores it before
    /// compressing it: with the changes added to the block after it was applied (SYNC.md 5.1, 5.3).
    pub fn undo_record(&self, block: u64) -> Option<UndoRecord> {
        self.journal
            .tail
            .iter()
            .find(|record| record.block == block)
            .map(BlockRecord::to_undo)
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
    /// does not decode, or the blocks are not so.
    pub fn load_journal(&mut self, records: &[(u64, UndoRecord)]) -> Result<(), RecordError> {
        let cursor = *self.book().cursor();
        if !self.journal.tail.is_empty() || self.journal.open.is_some() {
            return Err(RecordError::NotEmpty);
        }
        self.journal.tail = chained(&cursor, records)?;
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

    /// Sets a token's metadata as a change of the block that registered it (SYNC.md 5.3). Refused, changing nothing,
    /// when the token is not registered or the journal holds no record of its block.
    pub fn set_token_metadata(
        &mut self,
        token_id: TokenId,
        metadata: TokenMetadata,
    ) -> Result<(), AmendError> {
        let mut token = self
            .book()
            .token(token_id)
            .cloned()
            .ok_or(AmendError::NoToken { token_id })?;
        token.symbol = metadata.symbol;
        token.name = metadata.name;
        token.decimals = metadata.decimals;
        token.metadata_block = metadata.block;
        self.amend(token.registered_block, |state| {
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
            self.journal.tail.insert(index, open.record);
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
/// 6.1). Shared by a load (`load_journal`) and a takeover (`take_over`, SYNC.md 7.3).
pub(super) fn chained(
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
    Ok(tail)
}
