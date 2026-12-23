//! A version's warm ranges through the journal: the undo record of a block that adds to a list, whose length the
//! journal holds (STATE.md 6.2); a list read, hashed and undone while its block is applied (STATE.md 6.3, 9.1); a
//! journal loaded from its records, whose lists must be beginnings of the state's (STATE.md 7, step 6); and random
//! blocks, refusals, rollbacks and loads held to a model of the lists.

use alloy_primitives::{B256, U256};
use proptest::prelude::*;
use std::collections::BTreeMap;

use super::logs::*;
use super::market::{config, listed};
use super::table_rows::{memory, undo_rows, written};
use crate::protocol::ids::{MarketId, Ordinal, Pos, VersionNo};
use crate::protocol::position_word::USED;
use crate::state::deployment::WarmRanges;
use crate::state::encoding::encode;
use crate::state::snapshot::Carries;
use crate::state::tables::Table;
use crate::state::types::WarmRange;
use crate::state::undo::{MemoryChange, UndoRecord};
use crate::state::{DeploymentState, RecordError, UndoError, VersionKey};

const V1: VersionKey = (MarketId(1), VersionNo(1));
const V2: VersionKey = (MarketId(1), VersionNo(2));

fn range(from: u32, n: u64, block: u64, log_index: u32) -> WarmRange {
    WarmRange {
        from,
        n,
        made: Ordinal {
            block,
            log_index,
            sub_index: 0,
        },
    }
}

fn warm(from: u32, n: u64) -> Ev {
    pool_warmed(market_key(1, 1), from, n)
}

/// Kind 6's entry for version 1 of market 1 (STATE.md 6.2): `(u32 market id, u16 version)`, and the list before.
fn change(before: Option<&[WarmRange]>) -> MemoryChange {
    MemoryChange {
        kind: 6,
        key: encode(&(1u32, 1u16)),
        previous: before.map(|list| encode(&list.to_vec())),
    }
}

/// Market 1 listed in block 100; its version 1 warmed in block 101 (three ranges: one log's passes 2^32 − 1), not in
/// 102, and in 103 (one range) and 104 (two).
fn warmed() -> Chain {
    let mut chain = listed();
    chain.ok(&[vec![warm(7, 3), warm(u32::MAX, 2)]]);
    chain.ok(&[vec![deposit(bob(), base_token(), 1)]]);
    chain.ok(&[vec![warm(100, 4)]]);
    chain.ok(&[vec![warm(200, 1), warm(300, 2)]]);
    chain
}

/// `warmed`'s list at its end; after block 101 it has the first three, after 103 the first four.
fn list() -> [WarmRange; 6] {
    [
        range(7, 3, 101, 0),
        range(0, 1, 101, 1),
        range(u32::MAX, 1, 101, 1),
        range(100, 4, 103, 0),
        range(200, 1, 104, 0),
        range(300, 2, 104, 1),
    ]
}

/// The state's undo records above block 99, through their bytes.
fn records(state: &DeploymentState) -> Vec<(u64, UndoRecord)> {
    let cursor = state.book().cursor();
    (cursor.finalized_block + 1..=cursor.block)
        .map(|block| {
            let bytes = state.undo_record(block).unwrap().to_bytes();
            (block, UndoRecord::from_bytes(&bytes).unwrap())
        })
        .collect()
}

/// The state loaded from its rows (STATE.md 7), its journal not yet.
fn from_rows(state: &DeploymentState) -> DeploymentState {
    let book = state.book();
    let windows = book.windows().map(|(m, w)| (*m, w.clone())).collect();
    DeploymentState::from_rows(*state.config(), *book.cursor(), &state.to_rows(), windows).unwrap()
}

/// Spec: STATE 6.2 (kind 6: a version's list in full before the block, `Absent` for none, which the journal holds as a
/// length; the rows a block inserts, each `Absent` before); 6.1 (one change however many logs); EVENTS 4.5 (`warm_ranges`: inserts only)
#[test]
fn a_record_holds_the_list_before_its_block() {
    let chain = warmed();
    let state = &chain.state;
    let list = list();
    assert_eq!(state.lists_held(), 0);
    assert_eq!(state.book().warm_ranges(V1), &list);
    assert_eq!(memory(state, 101, 6), [change(None)]);
    // Block 101's second log passes 2^32 − 1: each of its two ranges is a row.
    let key = |r: &WarmRange| encode(&(1u32, 1u16, r.from, r.made.block, r.made.log_index));
    let first: Vec<_> = list[..3].iter().map(|r| (key(r), None)).collect();
    assert_eq!(undo_rows(state, 101, Table::WarmRanges), first);
    assert_eq!(memory(state, 102, 6), []);
    assert_eq!(memory(state, 103, 6), [change(Some(&list[..3]))]);
    assert_eq!(memory(state, 104, 6), [change(Some(&list[..4]))]);
    // `warm_ranges`' primary key (SCHEMA.md 3.5): market, version, from, block, log index.
    let inserted: Vec<_> = list[4..].iter().map(|r| (key(r), None)).collect();
    assert_eq!(undo_rows(state, 104, Table::WarmRanges), inserted);
    let rows = written(state, 103, Table::WarmRanges);
    assert_eq!(
        rows.iter().map(|(key, _)| key.clone()).collect::<Vec<_>>(),
        list[4..].iter().map(key).collect::<Vec<_>>()
    );
    assert!(rows.iter().all(|(_, image)| image.is_some()));
    // Block 101 alone writes its three rows, by key.
    let mut once = listed();
    once.ok(&[vec![warm(7, 3), warm(u32::MAX, 2)]]);
    let mut keys: Vec<_> = list[..3].iter().map(key).collect();
    keys.sort();
    let rows = written(&once.state, 100, Table::WarmRanges);
    assert_eq!(
        rows.into_iter().map(|(key, _)| key).collect::<Vec<_>>(),
        keys
    );
}

/// Spec: STATE 6.2 (a record's previous list is the first ranges of the state's, as many as the journal holds: a list
/// shorter than that breaks an invariant, and no record is made)
#[test]
fn a_list_shorter_than_its_journal_makes_no_record() {
    let mut state = warmed().state;
    state
        .install::<WarmRanges>(V1, list()[..2].to_vec())
        .unwrap();
    assert!(matches!(
        state.undo_record(103),
        Err(UndoError::BrokenInvariant { block: 103, .. })
    ));
    assert_eq!(
        state.undo_record(101).map(|r| r.memory),
        Ok(vec![change(None)])
    );
    assert_eq!(
        state.undo_record(105),
        Err(UndoError::NotInJournal { block: 105 })
    );
}

/// Spec: STATE 9.1 (a list's terms are computed once in a block, at its end); 6.3 (a block undone restores them); 8 (a
/// snapshot holds the list as it is); CONTRIBUTING R10 (an event that fails is undone alone)
#[test]
fn a_list_is_read_in_its_block_and_hashed_at_its_end() {
    let mut state = warmed().state;
    let (book, before) = (state.book().clone(), state.hashes());
    let mut list = list().to_vec();
    state.begin_block(105);
    for (log_index, from) in [(5, 400), (6, 500)] {
        // Made in block 104, after its logs, so that a snapshot at the cursor may hold them.
        let made = range(from, 1, 104, log_index);
        let kept: Result<(), ()> = state.in_event(|s| {
            s.append_warm(V1, &[made]);
            Ok(())
        });
        assert_eq!(kept, Ok(()));
        list.push(made);
        assert_eq!(state.book().warm_ranges(V1), list);
        assert_eq!(state.position_word((V1.0, V1.1, Pos(from))), Ok(USED));
        assert_eq!(state.hashes(), before);
    }
    let failed: Result<(), ()> = state.in_event(|s| {
        s.append_warm(V1, &[range(600, 1, 104, 7)]);
        s.append_warm(V1, &[range(700, 1, 104, 8)]);
        s.append_warm(V2, &[range(800, 1, 104, 9)]);
        Err(())
    });
    assert_eq!(failed, Err(()));
    assert_eq!(state.book().warm_ranges(V1), list);
    assert_eq!(state.book().warm_ranges(V2), []);

    let snapshot = state.export_snapshot(&Carries::default()).unwrap();
    let (read, _) = DeploymentState::import_snapshot(*state.config(), &snapshot).unwrap();
    assert_eq!(read.book().warm_ranges(V1), list);
    assert_eq!(state.recompute_hashes(), Ok(read.hashes()));

    let mut undone = state.clone();
    undone.discard_block();
    assert_eq!((undone.book(), undone.hashes()), (&book, before));
    assert_eq!(undone.recompute_hashes(), Ok(before));

    state.end_block(105, B256::with_last_byte(105), T0);
    assert_eq!(state.hashes(), read.hashes());
    assert_eq!(state.recompute_hashes(), Ok(state.hashes()));
    assert_eq!(memory(&state, 105, 6), [change(Some(&list[..6]))]);
    state.rollback_to(104).unwrap();
    assert_eq!((state.book(), state.hashes()), (&book, before));

    // Outside a block nothing closes: the terms are computed with the write.
    state.append_warm(V1, &[range(400, 1, 104, 5)]);
    assert_ne!(state.hashes(), before);
    assert_eq!(state.recompute_hashes(), Ok(state.hashes()));
}

/// Spec: EVENTS 1.5 (a block with an inconsistent log leaves no trace); STATE 6.1 (an empty list does not exist); 6.3
/// (each block undone, newest first, down to a version without a list)
#[test]
fn refused_and_rolled_back_blocks_leave_the_list_as_it_was() {
    let unknown = || pool_warmed(market_key(1, 9), 0, 1);
    let mut chain = listed();
    // `refused` compares the state, its hashes and their recount with those before.
    chain.refused(&[vec![warm(1, 1), warm(2, 1), unknown()]]);
    let mut chain = warmed();
    chain.refused(&[vec![warm(1, 1)], vec![warm(2, 1), unknown()]]);
    let list = list();
    for (block, len) in [(103, 4), (102, 3), (101, 3), (100, 0)] {
        chain.state.rollback_to(block).unwrap();
        assert_eq!(chain.state.book().warm_ranges(V1), &list[..len]);
        assert_eq!(chain.state.recompute_hashes(), Ok(chain.state.hashes()));
    }
    let fresh = listed().state;
    assert_eq!(chain.state.book(), fresh.book());
    assert_eq!(chain.state.hashes(), fresh.hashes());
    // Across all of them at once.
    let mut chain = warmed();
    chain.state.rollback_to(100).unwrap();
    assert_eq!(chain.state.book(), fresh.book());
    assert_eq!(chain.state.hashes(), fresh.hashes());
}

/// Spec: STATE 7 (step 6: the journal from the records), 6.2 (a loaded change's record is the one it was read from),
/// 6.3 (a rollback of the loaded state, over blocks applied after the load too)
#[test]
fn a_loaded_journal_holds_the_lists_like_the_applied_one() {
    let mut applied = warmed();
    let records = records(&applied.state);
    let mut loaded = warmed();
    loaded.state = from_rows(&applied.state);
    loaded.state.load_journal(&records).unwrap();
    assert_eq!(loaded.state.lists_held(), 0);
    for chain in [&mut applied, &mut loaded] {
        chain.ok(&[vec![warm(400, 9)]]);
    }
    for (block, record) in &records {
        assert_eq!(loaded.state.undo_record(*block).as_ref(), Ok(record));
    }
    assert_eq!(
        loaded.state.undo_record(105),
        applied.state.undo_record(105)
    );
    for block in (100..105).rev() {
        applied.state.rollback_to(block).unwrap();
        loaded.state.rollback_to(block).unwrap();
        assert_eq!(loaded.state.book(), applied.state.book());
        assert_eq!(loaded.state.hashes(), applied.state.hashes());
        assert_eq!(loaded.state.recompute_hashes(), Ok(applied.state.hashes()));
    }
}

/// Spec: STATE 7 (step 6: `Absent` counts as the list of length 0; a previous list is not empty, is a beginning of the
/// version's list in the state, and is no shorter than an older record's; others are refused)
#[test]
fn a_record_whose_list_is_no_beginning_is_refused() {
    let chain = warmed();
    let records = records(&chain.state);
    let list = list();
    let mut state = from_rows(&chain.state);
    let hashes = state.hashes();
    let mut refused = |lists: &[(usize, Option<&[WarmRange]>)], block| {
        let mut changed = records.clone();
        for (index, before) in lists {
            let memory = &mut changed[*index].1.memory;
            let at = memory.iter().position(|entry| entry.kind == 6).unwrap();
            memory[at] = change(*before);
        }
        assert_eq!(
            state.load_journal(&changed),
            Err(RecordError::WarmRanges { block })
        );
        assert_eq!(state.hashes(), hashes);
    };
    // Records 101, 103 and 104 are at 1, 3 and 4. An empty list:
    refused(&[(1, Some(&[]))], 101);
    // Another range, the second of three; and one range more than the state's:
    let mut other = list;
    other[1].n = 2;
    refused(&[(3, Some(&other[..3]))], 103);
    let longer = [&list[..], &[range(400, 1, 104, 2)]].concat();
    refused(&[(4, Some(&longer))], 104);
    // Beginnings of the state's, but the older record's the longer one:
    refused(&[(3, Some(&list[..5]))], 104);
    refused(&[(4, None)], 104);
    // A list is a beginning of itself.
    let mut same = records.clone();
    same[3].1.memory = vec![change(Some(&list[..4]))];
    state.clone().load_journal(&same).unwrap();
    state.load_journal(&records).unwrap();
}

/// Spec: SYNC 7.5 (a follower's state after a block is the writer's, checked by its hash); STATE 9.1 (tag 5: a warmed
/// position's USED bit); OI 2 (the word of a position only warmed)
#[test]
fn every_applied_block_s_ranges_are_read() {
    let mut writer = listed();
    writer.ok(&[vec![warm(7, 3)]]);
    let snapshot = writer.state.export_snapshot(&Carries::default()).unwrap();
    let mut follower = listed();
    follower.number = 101;
    follower.state = DeploymentState::import_snapshot(*writer.state.config(), &snapshot)
        .unwrap()
        .0;
    let mut list = vec![range(7, 3, 101, 0)];
    for block in 102u64..110 {
        let from = u32::try_from(block).unwrap() * 10;
        let logs = [vec![warm(from, 2)], vec![warm(from + 5, 1)]];
        assert_eq!(writer.ok(&logs).hashes, follower.ok(&logs).hashes);
        list.extend([range(from, 2, block, 0), range(from + 5, 1, block, 1)]);
        for state in [&writer.state, &follower.state] {
            assert_eq!(state.book().warm_ranges(V1), list);
            let word = |pos| state.position_word((V1.0, V1.1, Pos(pos))).unwrap();
            assert_eq!(
                [from, from + 1, from + 2, from + 5].map(word),
                [USED, USED, U256::ZERO, USED]
            );
            assert_eq!(state.recompute_hashes(), Ok(state.hashes()));
        }
    }
}

/// One step of a random history.
#[derive(Clone, Debug)]
enum Step {
    /// A block that warms these positions, each of version 1 or 2.
    Block(Vec<(bool, u32, u64)>),
    /// The same, its last log one the book cannot have written.
    Refused(Vec<(bool, u32, u64)>),
    /// A rollback of up to this many blocks.
    Rollback(usize),
    /// The finalized block moved up to this many blocks.
    Finalize(usize),
    /// The state loaded from its rows and undo records.
    Load,
}

fn step() -> impl Strategy<Value = Step> {
    let logs = || {
        let n = prop_oneof![4 => 1u64..5, 1 => Just(u64::MAX)];
        proptest::collection::vec((any::<bool>(), any::<u32>(), n), 0..4)
    };
    prop_oneof![
        6 => logs().prop_map(Step::Block),
        2 => logs().prop_map(Step::Refused),
        2 => (0usize..6).prop_map(Step::Rollback),
        1 => (0usize..3).prop_map(Step::Finalize),
        2 => Just(Step::Load),
    ]
}

/// The two versions' lists, by version.
type Lists = BTreeMap<VersionKey, Vec<WarmRange>>;

/// What a block left: its number, the lists after it, its kind 6 entries, and the book and hashes after it.
struct Left {
    number: u64,
    lists: Lists,
    changes: Vec<MemoryChange>,
    state: DeploymentState,
}

/// The logs, and what they make of `lists` in block `number` (EVENTS.md 4.5) and its undo record (STATE.md 6.2).
fn grow(number: u64, logs: &[(bool, u32, u64)], lists: &mut Lists) -> (Vec<Ev>, Vec<MemoryChange>) {
    let mut changes: Vec<MemoryChange> = Vec::new();
    let mut events = Vec::new();
    for (log_index, (second, from, n)) in (0u32..).zip(logs) {
        let key = if *second { V2 } else { V1 };
        events.push(pool_warmed(market_key(1, key.1.0), *from, *n));
        let list = lists.entry(key).or_default();
        let entry = MemoryChange {
            kind: 6,
            key: encode(&(1u32, key.1.0)),
            previous: (!list.is_empty()).then(|| encode(&*list)),
        };
        if !changes.iter().any(|change| change.key == entry.key) {
            changes.push(entry);
        }
        let (n, to_end) = ((*n).min(1 << 32), (1u64 << 32) - u64::from(*from));
        if n > to_end {
            list.push(range(0, n - to_end, number, log_index));
        }
        list.push(range(*from, n.min(to_end), number, log_index));
    }
    (events, changes)
}

proptest! {
    /// Spec: STATE 6.2 (kind 6), 6.3 (a rollback), 7 (a load), 9.1 (the hashes kept are a recount's); EVENTS 1.5 (a
    /// refused block), 4.5
    #[test]
    fn random_histories_keep_the_lists(steps in proptest::collection::vec(step(), 1..24)) {
        let mut chain = listed();
        let second = Config { fee_ppm: 500, ..config(1, 2) };
        chain.ok(&[vec![market_config_set(1, 2, second.word())]]);
        let mut left = vec![Left {
            number: 101,
            lists: Lists::new(),
            changes: vec![],
            state: chain.state.clone(),
        }];
        for step in steps {
            let mut lists = left.last().unwrap().lists.clone();
            let floor = usize::try_from(chain.state.book().cursor().finalized_block.saturating_sub(101)).unwrap();
            match step {
                Step::Block(logs) => {
                    let number = chain.number + 1;
                    let (events, changes) = grow(number, &logs, &mut lists);
                    chain.ok(&[events]);
                    left.push(Left { number, lists, changes, state: chain.state.clone() });
                }
                Step::Refused(logs) => {
                    let (mut events, _) = grow(chain.number + 1, &logs, &mut lists);
                    events.push(pool_warmed(market_key(1, 9), 0, 1));
                    chain.refused(&[events]);
                }
                Step::Rollback(blocks) => {
                    left.truncate(left.len().saturating_sub(blocks).max(floor + 1));
                    let to = left.last().unwrap();
                    chain.state.rollback_to(to.number).unwrap();
                    chain.number = to.number;
                    prop_assert_eq!(chain.state.book().warm_ranges(V1), to.state.book().warm_ranges(V1));
                    prop_assert_eq!(chain.state.hashes(), to.state.hashes());
                }
                Step::Finalize(blocks) => {
                    let to = left[(floor + blocks).min(left.len() - 1)].number;
                    chain.state.finalize(to, B256::from(U256::from(to))).unwrap();
                }
                Step::Load => {
                    let mut loaded = from_rows(&chain.state);
                    loaded.load_journal(&records(&chain.state)).unwrap();
                    chain.state = loaded;
                }
            }
            let now = left.last().unwrap();
            for key in [V1, V2] {
                let held = now.lists.get(&key).map_or(&[][..], Vec::as_slice);
                prop_assert_eq!(chain.state.book().warm_ranges(key), held);
            }
            prop_assert_eq!(chain.state.recompute_hashes(), Ok(chain.state.hashes()));
            let finalized = chain.state.book().cursor().finalized_block;
            for block in left.iter().filter(|block| block.number > finalized) {
                prop_assert_eq!(&memory(&chain.state, block.number, 6), &block.changes);
            }
        }
    }
}
