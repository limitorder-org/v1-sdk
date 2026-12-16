//! A stream's state in its second form (STATE.md 1, 6, 7): a database kept by each block's row writes holds, before
//! every block, exactly the rows the block's undo record names as their previous images; the record survives its
//! encoding; and the state loaded back from that database at the end is the replayed one.

use std::collections::{BTreeMap, BTreeSet};

use olobook_conformance::{blocks, initial_state, meta};
use olobook_core::state::tables::{StateRows, Table};
use olobook_core::state::types::{BatchStatus, PoolStatus};
use olobook_core::state::undo::UndoRecord;
use olobook_core::state::{BlockInput, DeploymentState};

/// The current-state tables, by table and primary key.
type Database = BTreeMap<(u8, Vec<u8>), Vec<u8>>;

/// Replays a stream, keeping a database of its rows; checks every block's undo record against it, and the state
/// the database loads at the end against the replayed one. Returns the number of rows written.
pub(crate) fn table_rows(name: &str) -> usize {
    let meta = meta(name).unwrap();
    let mut state = initial_state(&meta);
    // The rows of the state before the first block: the book's constructor settings (EVENTS.md 4.16).
    let mut database: Database = state
        .row_images()
        .into_iter()
        .filter_map(|image| Some(((image.table.code(), image.key), image.row?)))
        .collect();
    let mut written = 0;
    for block in blocks(name, "blocks.jsonl").unwrap() {
        let previous = state.book().cursor().block;
        let input = BlockInput {
            number: block.number,
            hash: block.hash,
            time: block.time,
            logs: &block.logs,
            senders: &block.senders,
        };
        state.apply_block(&input).unwrap();
        let undo = state.undo_record(block.number).unwrap();
        assert_eq!(UndoRecord::from_bytes(&undo.to_bytes()).unwrap(), undo);
        let recorded: BTreeSet<(u8, Vec<u8>)> = undo
            .rows
            .iter()
            .map(|change| (change.table, change.key.clone()))
            .collect();
        assert_eq!(
            recorded.len(),
            undo.rows.len(),
            "{name}: a row recorded twice"
        );
        for change in &undo.rows {
            assert_eq!(
                database.get(&(change.table, change.key.clone())),
                change.previous.as_ref(),
                "{name}: block {}: a previous row is the database's",
                block.number
            );
        }
        let writes = state.row_writes(previous).unwrap();
        let keys: BTreeSet<(u8, Vec<u8>)> = writes
            .iter()
            .map(|write| (write.table.code(), write.key.clone()))
            .collect();
        assert_eq!(keys, recorded, "{name}: block {}", block.number);
        written += writes.len();
        for write in writes {
            let key = (write.table.code(), write.key);
            match write.row {
                Some(row) => database.insert(key, row),
                None => database.remove(&key),
            };
        }
    }
    let mut rows = StateRows::default();
    for ((table, _), row) in &database {
        rows.push_encoded(Table::from_code(*table).unwrap(), row)
            .unwrap();
    }
    older_incarnations_ended(name, &rows);
    let windows = state
        .book()
        .windows()
        .map(|(market, window)| (*market, window.clone()))
        .collect();
    let cursor = *state.book().cursor();
    let loaded = DeploymentState::from_rows(*state.config(), cursor, &rows, windows).unwrap();
    assert_eq!(loaded.hashes(), state.hashes(), "{name}: the loaded hashes");
    assert_eq!(loaded.to_rows(), state.to_rows(), "{name}: the loaded rows");
    written
}

/// Every row of an older incarnation in the database is of an ended record (STATE.md 2: a position or batch index
/// holds at most one live record, its latest incarnation); an ended batch record has no queue place (EVENTS.md 1.8).
fn older_incarnations_ended(name: &str, rows: &StateRows) {
    let mut latest = BTreeMap::new();
    for row in &rows.pool_orders {
        let key = (row.market_id, row.version, row.pos);
        let top = latest.entry(key).or_insert(row.incarnation);
        *top = (*top).max(row.incarnation);
    }
    for row in &rows.pool_orders {
        if latest.get(&(row.market_id, row.version, row.pos)) != Some(&row.incarnation) {
            assert!(
                matches!(row.status, PoolStatus::Claimed | PoolStatus::Cancelled),
                "{name}: an older pool record live: {row:?}"
            );
        }
    }
    let mut latest = BTreeMap::new();
    for row in &rows.batch_orders {
        let key = (row.market_id, row.version, row.maker, row.slot, row.idx);
        let top = latest.entry(key).or_insert(row.incarnation);
        *top = (*top).max(row.incarnation);
    }
    for row in &rows.batch_orders {
        let key = (row.market_id, row.version, row.maker, row.slot, row.idx);
        if latest.get(&key) != Some(&row.incarnation) {
            assert!(
                matches!(row.status, BatchStatus::Settled | BatchStatus::Cancelled),
                "{name}: an older batch record live: {row:?}"
            );
        }
        if matches!(row.status, BatchStatus::Settled | BatchStatus::Cancelled) {
            assert_eq!(
                row.queue_block, None,
                "{name}: an ended batch record queued: {row:?}"
            );
        }
    }
}
