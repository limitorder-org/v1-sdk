//! The state's rows, worked by hand (STATE.md 6.1, 6.2; SCHEMA.md 3, 6): what a block's undo record and row writes
//! hold for a position reused (STATE.md 6.1's example), a batch replace that ends its old record (EVENTS.md 4.12,
//! 1.8) and a pair default lifted (EVENTS.md 4.16); an undo record's bytes (STATE.md 8.1); a journal loaded back from
//! its records (STATE.md 7, step 6).

use alloy_primitives::{Address, B256, U256};

use super::batch::{call, key as slot_key, two_filled_asks};
use super::logs::*;
use super::market::listed;
use super::pool::P1;
use crate::protocol::ids::{MarketId, Pos, Tick, TokenId, VersionNo};
use crate::state::encoding::{decode, encode};
use crate::state::error::CanonicalError;
use crate::state::tables::Table;
use crate::state::tables::rows::{BatchOrderRow, FeePotRow, PairDefaultRow, PoolOrderRow};
use crate::state::types::{BatchStatus, PoolStatus};
use crate::state::undo::{MemoryChange, RowChange, UndoRecord};
use crate::state::{DeploymentState, RecordError, UndoError};

type Rows = Vec<(Vec<u8>, Option<Vec<u8>>)>;

/// Block `block`'s undo rows of `table`: each primary key and its previous row.
pub(super) fn undo_rows(state: &DeploymentState, block: u64, table: Table) -> Rows {
    let record = state.undo_record(block).unwrap();
    record
        .rows
        .into_iter()
        .filter(|change| change.table == table.code())
        .map(|change| (change.key, change.previous))
        .collect()
}

/// The rows of `table` the blocks above `after` wrote: each primary key and its last image.
pub(super) fn written(state: &DeploymentState, after: u64, table: Table) -> Rows {
    state
        .row_writes(after)
        .unwrap()
        .into_iter()
        .filter(|write| write.table == table)
        .map(|write| (write.key, write.row))
        .collect()
}

/// The memory changes of `kind` in block `block`'s undo record.
pub(super) fn memory(state: &DeploymentState, block: u64, kind: u8) -> Vec<MemoryChange> {
    let record = state.undo_record(block).unwrap();
    record
        .memory
        .into_iter()
        .filter(|change| change.kind == kind)
        .collect()
}

/// `pool_orders`' primary key of position 1 of market 1, version 1 (SCHEMA.md 3.5).
fn pool_key(incarnation: u32) -> Vec<u8> {
    encode(&(MarketId(1), VersionNo(1), Pos(1), incarnation))
}

fn pool(bytes: &Option<Vec<u8>>) -> PoolOrderRow {
    decode(bytes.as_ref().unwrap()).unwrap()
}

fn ask(amount: u64) -> U256 {
    Word::new(P1, false, amount, 1).word()
}

/// Spec: STATE 6.1 ("Database rows": incarnation 1 ended in an earlier block, 2 and 3 made in this one: two rows,
/// each `Absent`); SCHEMA 3.5 (the rows written: 2 cancelled at its log, keeping its queue place, EVENTS 1.8; 3 open)
#[test]
fn a_position_reused_in_a_block_writes_each_incarnation() {
    let mut chain = listed();
    chain.ok(&[vec![placed(alice(), ask(2_000_000))]]);
    chain.ok(&[vec![cancelled(alice(), ask(2_000_000))]]);
    let (block, time) = chain.next();
    chain.ok(&[vec![
        placed(alice(), ask(2_000_000)),
        cancelled(alice(), ask(2_000_000)),
        placed(alice(), ask(3_000_000)),
    ]]);
    assert_eq!(block, 103);
    assert_eq!(
        undo_rows(&chain.state, block, Table::PoolOrders),
        vec![(pool_key(2), None), (pool_key(3), None)]
    );
    let rows = written(&chain.state, block - 1, Table::PoolOrders);
    assert_eq!(
        rows.iter().map(|(key, _)| key.clone()).collect::<Vec<_>>(),
        vec![pool_key(2), pool_key(3)]
    );
    let (second, third) = (pool(&rows[0].1), pool(&rows[1].1));
    assert_eq!(
        (second.incarnation, second.status, second.open),
        (2, PoolStatus::Cancelled, U256::ZERO)
    );
    assert_eq!(
        (
            second.closed_block,
            second.closed_log_index,
            second.closed_time
        ),
        (Some(block), Some(1), Some(time))
    );
    assert_eq!(
        (
            second.queue_block,
            second.queue_log_index,
            second.queue_sub_index
        ),
        (Some(block), Some(0), Some(0))
    );
    assert_eq!(
        (third.incarnation, third.status, third.open, third.tick),
        (3, PoolStatus::Open, U256::from(3_000_000u32), Tick(P1))
    );
    assert_eq!(
        (
            third.created_block,
            third.created_log_index,
            third.closed_block
        ),
        (block, 2, None)
    );
}

/// Spec: STATE 6.1 ("Database rows": incarnation 1 ended in the block too: its row recorded with its previous row,
/// the open record the block found)
#[test]
fn a_position_ended_and_reused_in_a_block_records_its_old_row() {
    let mut chain = listed();
    chain.ok(&[vec![placed(alice(), ask(2_000_000))]]);
    chain.ok(&[vec![
        cancelled(alice(), ask(2_000_000)),
        placed(alice(), ask(2_000_000)),
        cancelled(alice(), ask(2_000_000)),
        placed(alice(), ask(3_000_000)),
    ]]);
    let rows = undo_rows(&chain.state, 102, Table::PoolOrders);
    assert_eq!(
        rows.iter()
            .map(|(key, previous)| (key.clone(), previous.is_some()))
            .collect::<Vec<_>>(),
        vec![
            (pool_key(1), true),
            (pool_key(2), false),
            (pool_key(3), false)
        ]
    );
    let first = pool(&rows[0].1);
    assert_eq!(
        (
            first.incarnation,
            first.status,
            first.open,
            first.closed_block
        ),
        (1, PoolStatus::Open, U256::from(2_000_000u32), None)
    );
    assert_eq!((first.created_block, first.queue_block), (101, Some(101)));
    let ended = written(&chain.state, 101, Table::PoolOrders);
    assert_eq!(
        (pool(&ended[0].1).status, pool(&ended[0].1).closed_block),
        (PoolStatus::Cancelled, Some(102))
    );
}

/// `batch_orders`' primary key of alice's slot 3, index `idx` (SCHEMA.md 3.6).
fn batch_key(idx: u8, incarnation: u32) -> Vec<u8> {
    let (market, version, maker, slot) = slot_key();
    encode(&(market, version, maker, slot, idx, incarnation))
}

fn batch(bytes: &Option<Vec<u8>>) -> BatchOrderRow {
    decode(bytes.as_ref().unwrap()).unwrap()
}

/// Spec: EVENTS 4.12 ("Records": a replace ends the index's record, settled after fills, and rests incarnation 2,
/// which keeps the place by OI 7 rule 3), 1.8 (the ended record's queue None); STATE 6.1 (the old row's previous is
/// the record the slot held)
#[test]
fn a_replace_writes_its_old_record_ended() {
    let mut chain = two_filled_asks();
    let after_take = main_word(&[(0, P1, 0, 1_500_000, false), (1, P1, 0, 750_000, false)]);
    let claimed = settlement_word(&[(0, 1_500_000), (1, 750_000)]);
    chain.ok(&[vec![call(4, 0b0011, after_take, claimed)]]);
    let one = main_word(&[(0, P1, 0, 1_500_000, false)]);
    chain.ok(&[vec![call(3, 0b0010, one, claimed)]]);
    let (block, time) = chain.next();
    let smaller = main_word(&[(0, P1, 0, 1_000_000, false)]);
    chain.ok(&[vec![call(
        1,
        0b0001,
        smaller,
        settlement_word(&[(0, 1_000_000), (1, 750_000)]),
    )]]);
    assert_eq!(block, 105);
    let undo = undo_rows(&chain.state, block, Table::BatchOrders);
    assert_eq!(
        undo.iter()
            .map(|(key, previous)| (key.clone(), previous.is_some()))
            .collect::<Vec<_>>(),
        vec![(batch_key(0, 1), true), (batch_key(0, 2), false)]
    );
    // Before: the post's record, 500,000 of its 2,000,000 filled and claimed at block 103.
    let before = batch(&undo[0].1);
    assert_eq!(
        (before.status, before.open, before.queue_block),
        (
            BatchStatus::PartiallyFilled,
            U256::from(1_500_000u32),
            Some(101)
        )
    );
    let rows = written(&chain.state, block - 1, Table::BatchOrders);
    assert_eq!(
        rows.iter().map(|(key, _)| key.clone()).collect::<Vec<_>>(),
        vec![batch_key(0, 1), batch_key(0, 2)]
    );
    let (old, new) = (batch(&rows[0].1), batch(&rows[1].1));
    assert_eq!(
        (old.status, old.open, old.refunded_base_total),
        (BatchStatus::Settled, U256::ZERO, U256::from(1_500_000u32))
    );
    assert_eq!(
        (
            old.queue_block,
            old.queue_log_index,
            old.queue_sub_index,
            old.crossing
        ),
        (None, None, None, None)
    );
    assert_eq!(
        (old.closed_block, old.closed_log_index, old.closed_time),
        (Some(block), Some(0), Some(time))
    );
    assert_eq!(
        (new.incarnation, new.status, new.open),
        (2, BatchStatus::Open, U256::from(1_000_000u32))
    );
    assert_eq!(
        (
            new.queue_block,
            new.queue_log_index,
            new.queue_sub_index,
            new.crossing
        ),
        (Some(101), Some(0), Some(0), Some(false))
    );
}

/// The pair of the two test tokens, sorted (STATE.md 8.1).
fn pair() -> (Address, Address) {
    let (a, b) = (base_token(), quote_token());
    if a < b { (a, b) } else { (b, a) }
}

/// Spec: EVENTS 4.16 (a pair's floor set inserts its row; lifted with no share set, the pair has no entry: its row is
/// deleted); STATE 6.1 (the delete records the previous row)
#[test]
fn a_lifted_pair_default_deletes_its_row() {
    let mut chain = listed();
    let (token0, token1) = pair();
    let key = encode(&(token0, token1));
    chain.ok(&[vec![pair_fee_floor_set(token0, token1, 100)]]);
    assert_eq!(
        undo_rows(&chain.state, 101, Table::PairDefaults),
        vec![(key.clone(), None)]
    );
    let set = written(&chain.state, 100, Table::PairDefaults);
    let row: PairDefaultRow = decode(set[0].1.as_ref().unwrap()).unwrap();
    assert_eq!(
        (
            row.token0,
            row.token1,
            row.floor_ppm,
            row.floor_set,
            row.share_set
        ),
        (token0, token1, 100, true, false)
    );
    chain.ok(&[vec![pair_fee_floor_lifted(token0, token1)]]);
    assert_eq!(
        undo_rows(&chain.state, 102, Table::PairDefaults),
        vec![(key.clone(), set[0].1.clone())]
    );
    assert_eq!(
        written(&chain.state, 101, Table::PairDefaults),
        vec![(key, None)]
    );
}

/// Spec: STATE 6.2 (the record's layout), 8.1 (integers big-endian; `bytes` and `Vec` a `u32` count first; `Option` a
/// tag byte): a record worked byte by byte, and bytes that are no record refused
#[test]
fn an_undo_record_is_its_canonical_bytes() {
    let pot = encode(&FeePotRow {
        token_id: TokenId(2),
        amount: U256::from(5u8),
    });
    let record = UndoRecord {
        cursor: (7, B256::repeat_byte(0x11), 9),
        memory: vec![MemoryChange {
            kind: 9,
            key: vec![0, 0, 0, 2],
            previous: None,
        }],
        rows: vec![RowChange {
            table: 11,
            key: vec![0, 0, 0, 2],
            previous: Some(pot.clone()),
        }],
        windows: vec![],
    };
    let mut expected = vec![0, 0, 0, 0, 0, 0, 0, 7];
    expected.extend([0x11; 32]);
    expected.extend([0, 0, 0, 0, 0, 0, 0, 9]);
    expected.extend([0, 0, 0, 1, 9, 0, 0, 0, 4, 0, 0, 0, 2, 0]);
    expected.extend([0, 0, 0, 1, 11, 0, 0, 0, 4, 0, 0, 0, 2, 1, 0, 0, 0, 36]);
    let mut amount = [0u8; 32];
    amount[31] = 5;
    assert_eq!(pot, [&[0, 0, 0, 2][..], &amount[..]].concat());
    expected.extend(&pot);
    expected.extend([0, 0, 0, 0]);
    assert_eq!(record.to_bytes(), expected);
    assert_eq!(UndoRecord::from_bytes(&expected), Ok(record));
    let mut trailing = expected.clone();
    trailing.push(0);
    assert!(matches!(
        UndoRecord::from_bytes(&trailing),
        Err(CanonicalError::TrailingBytes { .. })
    ));
    let mut tag = expected;
    tag[61] = 2; // the memory entry's `previous` tag
    assert_eq!(
        UndoRecord::from_bytes(&tag),
        Err(CanonicalError::BadOptionTag { at: 61, tag: 2 })
    );
}

/// A chain of five blocks over a listing: two incarnations of a position, and an empty block.
fn reused() -> super::logs::Chain {
    let mut chain = listed();
    chain.ok(&[vec![placed(alice(), ask(2_000_000))]]);
    chain.ok(&[vec![cancelled(alice(), ask(2_000_000))]]);
    chain.ok(&[vec![placed(alice(), ask(3_000_000))]]);
    chain.ok(&[]);
    chain
}

/// Spec: STATE 7 (a state loaded from its rows, step 6: its journal from the undo records), 6.3 (a rollback of the
/// loaded state reaches the same state as the replayed one's)
#[test]
fn a_loaded_journal_rolls_back_like_the_applied_one() {
    let mut chain = reused();
    let records: Vec<(u64, UndoRecord)> = (100..=104)
        .map(|block| {
            let bytes = chain.state.undo_record(block).unwrap().to_bytes();
            (block, UndoRecord::from_bytes(&bytes).unwrap())
        })
        .collect();
    let load = || {
        let book = chain.state.book();
        let windows = book.windows().map(|(m, w)| (*m, w.clone())).collect();
        let rows = chain.state.to_rows();
        let config = *chain.state.config();
        DeploymentState::from_rows(config, *book.cursor(), &rows, windows).unwrap()
    };
    let mut loaded = load();
    assert_eq!(
        loaded.rollback_to(101),
        Err(UndoError::NotInJournal { block: 104 })
    );
    loaded.load_journal(&records).unwrap();
    assert_eq!(loaded.load_journal(&records), Err(RecordError::NotEmpty));
    loaded.rollback_to(101).unwrap();
    chain.state.rollback_to(101).unwrap();
    assert_eq!(loaded.book(), chain.state.book());
    assert_eq!(loaded.to_rows(), chain.state.to_rows());
    assert_eq!(loaded.hashes(), chain.state.hashes());

    let chain = reused();
    let records: Vec<_> = (100..=104)
        .map(|block| (block, chain.state.undo_record(block).unwrap()))
        .collect();
    let mut swapped = records.clone();
    swapped.swap(1, 2);
    let mut fresh = DeploymentState::from_rows(
        *chain.state.config(),
        *chain.state.book().cursor(),
        &chain.state.to_rows(),
        chain
            .state
            .book()
            .windows()
            .map(|(m, w)| (*m, w.clone()))
            .collect(),
    )
    .unwrap();
    // Block 102 follows 100: its cursor (101) is not the record before it.
    assert_eq!(
        fresh.load_journal(&swapped),
        Err(RecordError::Order { block: 102 })
    );
    assert_eq!(
        fresh.load_journal(&records[..4]),
        Err(RecordError::Order { block: 104 })
    );
    assert_eq!(
        fresh.load_journal(&[]),
        Err(RecordError::Order { block: 104 })
    );
    let mut skipped = records.clone();
    skipped[2].1.cursor = (100, B256::repeat_byte(0x09), 0);
    assert_eq!(
        fresh.load_journal(&skipped),
        Err(RecordError::Order { block: 102 })
    );
    let mut unfinal = records.clone();
    unfinal[0].1.cursor.1 = B256::repeat_byte(0x09);
    assert_eq!(
        fresh.load_journal(&unfinal),
        Err(RecordError::Order { block: 100 })
    );
    fresh.load_journal(&records).unwrap();
    // A loaded record's rows were committed: they are not held.
    assert_eq!(
        fresh.row_writes(103),
        Err(UndoError::WritesDropped { through: 104 })
    );
    assert_eq!(fresh.row_writes(104), Ok(vec![]));
}

/// Spec: SCHEMA 6 (a batch's state rows are written in its commit, before its blocks are finalized), STATE 6.1
/// (`finalize` drops the records at or below the finalized block, and with them the rows they wrote)
#[test]
fn rows_are_read_before_finalize_drops_them() {
    let mut chain = reused();
    assert_eq!(chain.state.row_writes(99).map(|w| w.is_empty()), Ok(false));
    chain
        .state
        .finalize(102, B256::from(U256::from(102u8)))
        .unwrap();
    assert_eq!(
        chain.state.row_writes(101),
        Err(UndoError::WritesDropped { through: 102 })
    );
    // Block 103 placed position 1's second record.
    let rows = written(&chain.state, 102, Table::PoolOrders);
    assert_eq!(
        rows.iter().map(|(key, _)| key.clone()).collect::<Vec<_>>(),
        vec![pool_key(2)]
    );
}

/// Spec: STATE 6.3 (a rollback undoes every block above its block; the blocks applied after it are journaled anew), 7
/// (a state loaded from its rows and journal is the one in memory), SCHEMA 6 (a batch's state rows are the journaled
/// blocks' writes); SYNC 4.3 (a reorg found after a load rolls back below the load's block, ACCEPTANCE B3)
#[test]
fn a_loaded_state_rolled_back_below_its_load_holds_the_new_blocks_rows() {
    let mut chain = reused();
    let records: Vec<(u64, UndoRecord)> = (100..=104)
        .map(|block| (block, chain.state.undo_record(block).unwrap()))
        .collect();
    let book = chain.state.book();
    let windows = book.windows().map(|(m, w)| (*m, w.clone())).collect();
    let mut loaded = DeploymentState::from_rows(
        *chain.state.config(),
        *book.cursor(),
        &chain.state.to_rows(),
        windows,
    )
    .unwrap();
    loaded.load_journal(&records).unwrap();
    loaded.rollback_to(103).unwrap();
    chain.state.rollback_to(103).unwrap();
    chain.number = 103;
    let mut replay = super::logs::Chain {
        state: loaded,
        number: 103,
        waited: 0,
        senders: std::collections::BTreeMap::new(),
        outputs: std::collections::BTreeMap::new(),
    };
    // Block 104 again, now placing a first record at position 2.
    let block = [vec![placed(
        alice(),
        Word::new(P1, false, 1_000_000, 2).word(),
    )]];
    replay.ok(&block);
    chain.ok(&block);
    let writes = replay.state.row_writes(103).unwrap();
    assert_eq!(Ok(writes), chain.state.row_writes(103));
    let pool_rows: Vec<Vec<u8>> = written(&replay.state, 103, Table::PoolOrders)
        .into_iter()
        .map(|(key, _)| key)
        .collect();
    assert_eq!(
        pool_rows,
        vec![encode(&(MarketId(1), VersionNo(1), Pos(2), 1u32))]
    );
    // Block 103's record was loaded: its rows were committed and stay refused.
    assert_eq!(
        replay.state.row_writes(102),
        Err(UndoError::WritesDropped { through: 103 })
    );
}
