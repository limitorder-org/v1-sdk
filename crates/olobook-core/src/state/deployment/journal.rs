//! The undo journal (STATE.md 6). Every write of the state goes through [`DeploymentState::set`], which records the
//! entity's value before its first change in the block (STATE.md 6.1), updates the hashes (STATE.md 9.1) and the
//! views (STATE.md 3); a take window's appends and drops go through [`DeploymentState::append_take`] and
//! [`DeploymentState::drop_takes`] (STATE.md 4.1, 6.1), and a version's new warm ranges through
//! [`DeploymentState::append_warm`]: such a list only grows (EVENTS.md 4.5), so the journal keeps its length before the
//! block, not the list (STATE.md 6.2), and its terms, which cover the whole list, are computed once, at the block's end
//! (STATE.md 9.1). Each event's first changes are also kept apart until the event succeeds, so a handler that fails is
//! undone at once and leaves the state as it was (CONTRIBUTING.md R10).
//! Each block's record holds the cursor before it (STATE.md 6.1, "The cursor"); a rollback restores entities, windows
//! and cursor, newest block first (STATE.md 6.3).

use alloy_primitives::B256;
use std::collections::{BTreeMap, BTreeSet};

use super::DeploymentState;
use super::book_state::{Entry, VersionKey};
use super::entities::{Change, Entity, EntityKey};
use super::records::row_edits;
use crate::protocol::error::UnitsError;
use crate::protocol::ids::MarketId;
use crate::state::error::UndoError;
use crate::state::hash::{self, Terms};
use crate::state::tables::Table;
use crate::state::tables::images::warm_rows;
use crate::state::types::{WarmRange, WindowTake};

/// The cursor before a block (STATE.md 6.2, the record's `cursor`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct CursorPoint {
    pub(super) block: u64,
    pub(super) hash: B256,
    pub(super) time: u64,
}

/// What a block did to one market's take window (STATE.md 6.1, "Take windows").
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct WindowChange {
    /// Takes appended.
    pub(crate) appended: u32,
    /// Takes dropped from the front, in order.
    pub(crate) dropped: Vec<WindowTake>,
    /// The window's `before` at the block's start.
    pub(crate) before: Option<WindowTake>,
}

/// One window operation of the event being applied, to undo it when the event fails.
#[derive(Clone, Debug)]
enum WindowOp {
    /// A take appended; the window's `before` then.
    Appended(MarketId, Option<WindowTake>),
    /// A take dropped from the front; the `before` it replaced.
    Dropped(MarketId, WindowTake, Option<WindowTake>),
}

/// One applied block's undo record (STATE.md 6.2).
#[derive(Clone, Debug)]
pub(super) struct BlockRecord {
    pub(super) block: u64,
    pub(super) cursor: CursorPoint,
    pub(super) memory: Vec<Change>,
    /// Each row's image before the block's first write of it, in the order recorded.
    pub(super) rows: Vec<(RowKey, Option<Vec<u8>>)>,
    pub(super) windows: BTreeMap<MarketId, WindowChange>,
    /// Each row's image after the block's last write of it: the rows the block wrote (SCHEMA.md 6, step 3).
    pub(super) writes: BTreeMap<RowKey, Option<Vec<u8>>>,
}

/// A physical row: its table and the encoding of its primary key.
pub(super) type RowKey = (Table, Vec<u8>);

/// The block being applied: its record, and the event being applied in it.
#[derive(Clone, Debug)]
pub(super) struct OpenBlock {
    pub(super) record: BlockRecord,
    pub(super) seen: BTreeSet<EntityKey>,
    pub(super) seen_rows: BTreeSet<RowKey>,
    pub(super) event: Vec<Change>,
    pub(super) event_seen: BTreeSet<EntityKey>,
    pub(super) event_rows: Vec<(RowKey, Option<Vec<u8>>)>,
    pub(super) event_seen_rows: BTreeSet<RowKey>,
    pub(super) event_writes: Vec<(RowKey, Option<Vec<u8>>)>,
    event_windows: Vec<WindowOp>,
    /// The versions whose warm range lists grew in the block: their terms are those of the block's start until
    /// `close` computes them.
    grown: BTreeSet<VersionKey>,
}

/// The records of the applied blocks above the finalized one, oldest first, and the block being applied.
#[derive(Clone, Debug, Default)]
pub(super) struct Journal {
    pub(super) tail: Vec<BlockRecord>,
    pub(super) open: Option<OpenBlock>,
    /// The block from whose end on the tail holds the rows written: the cursor at the state's making, and at a
    /// journal's load (a loaded record's rows were committed and are not held); lowered to a rollback's block when
    /// the rollback goes below it, since the blocks above that block are undone and the ones applied after it hold
    /// their rows.
    pub(super) writes_from: u64,
}

impl OpenBlock {
    /// The block `record` opens, holding the cursor before it, or an applied block's record reopened to add to it.
    pub(super) fn new(record: BlockRecord) -> Self {
        Self {
            seen: record.memory.iter().map(Change::entity).collect(),
            seen_rows: record.rows.iter().map(|(key, _)| key.clone()).collect(),
            record,
            event: Vec::new(),
            event_seen: BTreeSet::new(),
            event_rows: Vec::new(),
            event_seen_rows: BTreeSet::new(),
            event_writes: Vec::new(),
            event_windows: Vec::new(),
            grown: BTreeSet::new(),
        }
    }

    /// Keeps the event's changes: an entity's first change in the block is its value at the block's start.
    fn commit_event(&mut self) {
        for change in self.event.drain(..) {
            if self.seen.insert(change.entity()) {
                self.record.memory.push(change);
            }
        }
        self.event_seen.clear();
        for (key, previous) in self.event_rows.drain(..) {
            if self.seen_rows.insert(key.clone()) {
                self.record.rows.push((key, previous));
            }
        }
        self.event_seen_rows.clear();
        self.record.writes.extend(self.event_writes.drain(..));
        for op in self.event_windows.drain(..) {
            let (market, before) = match &op {
                WindowOp::Appended(market, before) | WindowOp::Dropped(market, _, before) => {
                    (*market, *before)
                }
            };
            // The first change of the window in the block holds its `before` as the block found it.
            let change = self
                .record
                .windows
                .entry(market)
                .or_insert_with(|| WindowChange {
                    before,
                    ..WindowChange::default()
                });
            match op {
                WindowOp::Appended(..) => {
                    // A block appends one take per Take log, far fewer than 2^32.
                    change.appended = change.appended.saturating_add(1);
                }
                WindowOp::Dropped(_, take, _) => change.dropped.push(take),
            }
        }
    }
}

impl DeploymentState {
    /// Writes an entity (`None` removes it): the one function every write of the state goes through (STATE.md 6).
    /// A value the state cannot hold (its terms cannot be computed, STATE.md 9.1) is refused before anything changes.
    pub(crate) fn set<E: Entity>(
        &mut self,
        key: E::Key,
        value: Option<E::Value>,
    ) -> Result<(), UnitsError> {
        let entry = match value {
            Some(value) => Some(Entry {
                terms: E::terms(key, &value)?,
                value,
            }),
            None => None,
        };
        if let Some(open) = self.journal.open.as_mut() {
            let old = E::table(&self.tables).get(&key);
            if open.event_seen.insert(E::entity(key)) {
                open.event.push(E::change(key, old.cloned()));
            }
            let old_rows = old.map_or_else(Vec::new, |old| E::rows(key, &old.value));
            let new_rows = entry
                .as_ref()
                .map_or_else(Vec::new, |new| E::rows(key, &new.value));
            open.record_rows(row_edits(old_rows, new_rows));
        }
        self.put::<E>(key, entry);
        Ok(())
    }

    /// Puts an entry without recording it, moving its terms into the hashes and its value into the views: a write's
    /// second half, and an undo.
    pub(super) fn put<E: Entity>(&mut self, key: E::Key, entry: Option<Entry<E::Value>>) {
        let new = entry
            .as_ref()
            .map_or_else(Terms::default, |entry| entry.terms);
        let table = E::table_mut(&mut self.tables);
        let old = match entry {
            Some(entry) => table.insert(key, entry),
            None => table.remove(&key),
        };
        self.hashes.replace(
            old.as_ref()
                .map_or_else(Terms::default, |entry| entry.terms),
            new,
        );
        E::reindex(
            &mut self.views,
            key,
            old.as_ref().map(|entry| &entry.value),
            E::table(&self.tables).get(&key).map(|entry| &entry.value),
        );
    }

    /// Appends ranges to a version's warm range list (EVENTS.md 4.5). The journal keeps the list's length before, the
    /// ranges' rows are the only ones written, and the list's terms are computed when the block closes: what an event
    /// costs does not grow with the list.
    pub(crate) fn append_warm(&mut self, key: VersionKey, ranges: &[WarmRange]) {
        let list = self
            .tables
            .book
            .warm_ranges
            .entry(key)
            .or_insert_with(|| Entry {
                value: Vec::new(),
                terms: Terms::default(),
            });
        let before = (list.value.len(), list.terms);
        list.value.extend_from_slice(ranges);
        match self.journal.open.as_mut() {
            Some(open) => {
                if open.event_seen.insert(EntityKey::WarmRanges(key)) {
                    open.event.push(Change::WarmGrown(key, before.0, before.1));
                }
                open.record_rows(row_edits(Vec::new(), warm_rows(key, ranges)));
                open.grown.insert(key);
            }
            None => self.hash_warm(key),
        }
    }

    /// Computes the terms of a version's warm range list, as it is now, into the hashes (STATE.md 9.1).
    fn hash_warm(&mut self, key: VersionKey) {
        if let Some(list) = self.tables.book.warm_ranges.get_mut(&key) {
            let terms = hash::warm_terms(key, &list.value);
            self.hashes.replace(list.terms, terms);
            list.terms = terms;
        }
    }

    /// Takes a version's warm range list back to its first `len` ranges, whose terms are `terms`: the undo of its
    /// growth (STATE.md 6.3). An empty list does not exist (STATE.md 6.1).
    pub(super) fn shorten_warm(&mut self, key: VersionKey, len: usize, terms: Terms) {
        let Some(list) = self.tables.book.warm_ranges.get_mut(&key) else {
            return;
        };
        self.hashes.replace(list.terms, terms);
        list.terms = terms;
        list.value.truncate(len);
        if list.value.is_empty() {
            self.tables.book.warm_ranges.remove(&key);
        }
    }

    /// Appends a take to a market's window (STATE.md 4.1).
    pub(crate) fn append_take(&mut self, market: MarketId, take: WindowTake) {
        self.hashes
            .replace(Terms::default(), hash::window_take_terms(market, &take));
        self.tables
            .book
            .windows
            .entry(market)
            .or_default()
            .takes
            .push_back(take);
        if let Some(open) = self.journal.open.as_mut() {
            let before = self
                .tables
                .book
                .windows
                .get(&market)
                .and_then(|window| window.before);
            open.event_windows.push(WindowOp::Appended(market, before));
        }
    }

    /// Drops the takes of a market's window at or before `until` from its front; the last one dropped becomes its
    /// `before` (STATE.md 4.1).
    pub(crate) fn drop_takes(&mut self, market: MarketId, until: u64) {
        loop {
            let Some(window) = self.tables.book.windows.get_mut(&market) else {
                return;
            };
            if !window.takes.front().is_some_and(|take| take.time <= until) {
                return;
            }
            let Some(take) = window.takes.pop_front() else {
                return;
            };
            let previous = window.before.replace(take);
            let old = previous.as_ref().map_or_else(Terms::default, |before| {
                hash::window_before_terms(market, before)
            });
            self.hashes
                .replace(hash::window_take_terms(market, &take), Terms::default());
            self.hashes
                .replace(old, hash::window_before_terms(market, &take));
            if let Some(open) = self.journal.open.as_mut() {
                open.event_windows
                    .push(WindowOp::Dropped(market, take, previous));
            }
        }
    }

    /// Undoes one window operation.
    fn undo_window(&mut self, op: WindowOp) {
        match op {
            WindowOp::Appended(market, _) => self.unappend(market),
            WindowOp::Dropped(market, take, previous) => self.undrop(market, take, previous),
        }
    }

    /// Removes a market's last take.
    fn unappend(&mut self, market: MarketId) {
        let Some(window) = self.tables.book.windows.get_mut(&market) else {
            return;
        };
        if let Some(take) = window.takes.pop_back() {
            self.hashes
                .replace(hash::window_take_terms(market, &take), Terms::default());
        }
        self.forget_empty_window(market);
    }

    /// Puts a dropped take back on a market's front, and its `before` back to `previous`.
    fn undrop(&mut self, market: MarketId, take: WindowTake, previous: Option<WindowTake>) {
        let window = self.tables.book.windows.entry(market).or_default();
        window.takes.push_front(take);
        let current = std::mem::replace(&mut window.before, previous);
        self.hashes
            .replace(Terms::default(), hash::window_take_terms(market, &take));
        let old = current.map_or_else(Terms::default, |before| {
            hash::window_before_terms(market, &before)
        });
        let new = previous.map_or_else(Terms::default, |before| {
            hash::window_before_terms(market, &before)
        });
        self.hashes.replace(old, new);
        self.forget_empty_window(market);
    }

    /// A window with no take and no `before` is no window: removed, so a state has one form (STATE.md 8.1).
    fn forget_empty_window(&mut self, market: MarketId) {
        if self
            .tables
            .book
            .windows
            .get(&market)
            .is_some_and(|window| window.takes.is_empty() && window.before.is_none())
        {
            self.tables.book.windows.remove(&market);
        }
    }

    /// Undoes a block's window changes (STATE.md 6.3): its appends removed, its drops put back in reverse order, its
    /// `before` set back.
    fn undo_block_windows(&mut self, windows: BTreeMap<MarketId, WindowChange>) {
        for (market, change) in windows.into_iter().rev() {
            for _ in 0..change.appended {
                self.unappend(market);
            }
            for take in change.dropped.into_iter().rev() {
                let before = self
                    .tables
                    .book
                    .windows
                    .get(&market)
                    .and_then(|window| window.before);
                self.undrop(market, take, before);
            }
            let current = self
                .tables
                .book
                .windows
                .get(&market)
                .and_then(|window| window.before);
            if current != change.before {
                let window = self.tables.book.windows.entry(market).or_default();
                window.before = change.before;
                let old = current.map_or_else(Terms::default, |before| {
                    hash::window_before_terms(market, &before)
                });
                let new = change.before.map_or_else(Terms::default, |before| {
                    hash::window_before_terms(market, &before)
                });
                self.hashes.replace(old, new);
                self.forget_empty_window(market);
            }
        }
    }

    /// Opens block `block`'s record, holding the cursor before it.
    pub(crate) fn begin_block(&mut self, block: u64) {
        let cursor = CursorPoint {
            block: self.tables.book.cursor.block,
            hash: self.tables.book.cursor.hash,
            time: self.tables.book.cursor.time,
        };
        self.journal.open = Some(OpenBlock::new(BlockRecord {
            block,
            cursor,
            memory: Vec::new(),
            rows: Vec::new(),
            windows: BTreeMap::new(),
            writes: BTreeMap::new(),
        }));
    }

    /// Closes the open block's record and moves the cursor to the block.
    pub(crate) fn end_block(&mut self, block: u64, hash: B256, time: u64) {
        if let Some(open) = self.journal.open.take() {
            let record = self.close(open);
            self.journal.tail.push(record);
        }
        self.tables.book.cursor.block = block;
        self.tables.book.cursor.hash = hash;
        self.tables.book.cursor.time = time;
    }

    /// A block's record once nothing more is applied in it: its last event's changes kept, and the terms of the warm
    /// range lists that grew in it computed.
    pub(super) fn close(&mut self, mut open: OpenBlock) -> BlockRecord {
        open.commit_event();
        for key in open.grown {
            self.hash_warm(key);
        }
        open.record
    }

    /// Undoes everything the open block changed and drops its record: a block that failed leaves no trace.
    pub(crate) fn discard_block(&mut self) {
        let Some(mut open) = self.journal.open.take() else {
            return;
        };
        self.undo_event(&mut open);
        for change in open.record.memory.into_iter().rev() {
            change.restore(self);
        }
        self.undo_block_windows(open.record.windows);
    }

    /// Undoes the event being applied in `open`.
    pub(super) fn undo_event(&mut self, open: &mut OpenBlock) {
        open.event_seen.clear();
        open.event_rows.clear();
        open.event_seen_rows.clear();
        open.event_writes.clear();
        for op in std::mem::take(&mut open.event_windows).into_iter().rev() {
            self.undo_window(op);
        }
        for change in std::mem::take(&mut open.event).into_iter().rev() {
            change.restore(self);
        }
    }

    /// Runs one event's handler: its changes are kept when it succeeds and undone when it fails (R10).
    pub(crate) fn in_event<T, E>(
        &mut self,
        handler: impl FnOnce(&mut Self) -> Result<T, E>,
    ) -> Result<T, E> {
        self.commit_event();
        let result = handler(self);
        match &result {
            Ok(_) => self.commit_event(),
            Err(_) => {
                if let Some(mut open) = self.journal.open.take() {
                    self.undo_event(&mut open);
                    self.journal.open = Some(open);
                }
            }
        }
        result
    }

    fn commit_event(&mut self) {
        if let Some(open) = self.journal.open.as_mut() {
            open.commit_event();
        }
    }

    /// Rolls the state back to the end of block `block` (STATE.md 6.3): every block above it undone, newest first,
    /// and the cursor set back; the rows of the blocks applied after it are held from `block` on, below a loaded
    /// journal's block too (SCHEMA.md 6). Refused, changing nothing, below the finalized block or past the journal.
    pub fn rollback_to(&mut self, block: u64) -> Result<(), UndoError> {
        let finalized = self.tables.book.cursor.finalized_block;
        if block < finalized {
            return Err(UndoError::BelowFinalized { block, finalized });
        }
        // Every block above `block` must have its record: find them all before undoing any.
        let mut at = self.tables.book.cursor.block;
        let mut keep = self.journal.tail.len();
        while at > block {
            let index = keep
                .checked_sub(1)
                .ok_or(UndoError::NotInJournal { block: at })?;
            let record = self
                .journal
                .tail
                .get(index)
                .ok_or(UndoError::NotInJournal { block: at })?;
            if record.block != at {
                return Err(UndoError::NotInJournal { block: at });
            }
            at = record.cursor.block;
            keep = index;
        }
        while self.journal.tail.len() > keep {
            let Some(record) = self.journal.tail.pop() else {
                break;
            };
            for change in record.memory.into_iter().rev() {
                change.restore(self);
            }
            self.undo_block_windows(record.windows);
            self.tables.book.cursor.block = record.cursor.block;
            self.tables.book.cursor.hash = record.cursor.hash;
            self.tables.book.cursor.time = record.cursor.time;
        }
        self.journal.writes_from = self.journal.writes_from.min(block);
        Ok(())
    }

    /// Moves the finalized block forward to `block` and drops the records at or below it (STATE.md 6.1, "The
    /// cursor"). A block at or below the finalized one changes nothing: it never moves back.
    pub fn finalize(&mut self, block: u64, hash: B256) -> Result<(), UndoError> {
        let cursor = self.tables.book.cursor.block;
        if block > cursor {
            return Err(UndoError::FinalizeAhead { block, cursor });
        }
        if block <= self.tables.book.cursor.finalized_block {
            return Ok(());
        }
        self.tables.book.cursor.finalized_block = block;
        self.tables.book.cursor.finalized_hash = hash;
        self.journal.tail.retain(|record| record.block > block);
        Ok(())
    }

    /// The changes the journal holds that have a warm range list itself, not its length (STATE.md 6.2).
    #[cfg(test)]
    pub(crate) fn lists_held(&self) -> usize {
        let changes = self.journal.tail.iter().flat_map(|record| &record.memory);
        changes
            .filter(|change| matches!(change, Change::WarmRanges(..)))
            .count()
    }

    /// The kinds of the entities the last applied block changed, in the order recorded (STATE.md 6.1, 6.2).
    #[cfg(test)]
    pub(crate) fn last_record_kinds(&self) -> Vec<u8> {
        self.journal
            .tail
            .last()
            .map(|record| record.memory.iter().map(Change::kind).collect())
            .unwrap_or_default()
    }
}
