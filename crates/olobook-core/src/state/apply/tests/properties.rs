//! Properties of the state's encodings over a state the reducer made: scenario A played to its end, then an hour
//! later (a market, versions, pool and batch records, a take window, a broker with a delegate and Hosting totals, a
//! strategy, hourly values, accounts). STATE.md 8.1: one value, one encoding, and a decoder refuses everything else, so
//! a snapshot (8.4) or an undo record (6.2) with a few bytes changed is either refused or the very encoding of what it
//! decodes to; and no bytes make a decoder of the state panic.

use alloy_primitives::B256;
use proptest::prelude::*;
use std::sync::OnceLock;

use super::logs::Chain;
use super::scenario_a::played;
use crate::state::snapshot::Carries;
use crate::state::tables::{StateRows, Table};
use crate::state::undo::{MemoryChange, RowChange, UndoRecord};
use crate::state::{DeploymentState, UndoError};

/// Scenario A's state an hour after its last block, with its undo records.
fn chain() -> &'static Chain {
    static CHAIN: OnceLock<Chain> = OnceLock::new();
    CHAIN.get_or_init(|| {
        let mut chain = played();
        chain.waited += 3_600;
        chain.ok(&[]);
        assert!(chain.state.hourly().next().is_some());
        assert!(chain.state.book().brokers().next().is_some());
        chain
    })
}

fn carries() -> Carries {
    Carries {
        mismatches: [alloy_primitives::Address::repeat_byte(0xc1)].into(),
    }
}

fn snapshot() -> &'static [u8] {
    static BYTES: OnceLock<Vec<u8>> = OnceLock::new();
    BYTES.get_or_init(|| chain().state.export_snapshot(&carries()).unwrap())
}

/// A few edits of bytes: each sets, inserts or removes one byte at a position taken modulo the length.
fn edits() -> impl Strategy<Value = Vec<(u8, usize, u8)>> {
    proptest::collection::vec((0u8..3, any::<usize>(), any::<u8>()), 1..4)
}

fn edited(base: &[u8], edits: &[(u8, usize, u8)]) -> Vec<u8> {
    let mut bytes = base.to_vec();
    for (kind, at, byte) in edits {
        match kind {
            0 if !bytes.is_empty() => {
                let i = at % bytes.len();
                bytes[i] = *byte;
            }
            1 => bytes.insert(at % (bytes.len() + 1), *byte),
            _ if !bytes.is_empty() => {
                bytes.remove(at % bytes.len());
            }
            _ => {}
        }
    }
    bytes
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 512, ..ProptestConfig::default() })]

    /// Spec: STATE 8.1 (one value, one encoding; a decoder refuses anything else), 8.4 (a changed snapshot is
    /// refused, or it is the snapshot of the state and carries it imports to)
    #[test]
    fn a_changed_snapshot_is_refused_or_its_own(edits in edits()) {
        let bytes = edited(snapshot(), &edits);
        let config = *chain().state.config();
        if let Ok((state, carries)) = DeploymentState::import_snapshot(config, &bytes) {
            prop_assert_eq!(state.export_snapshot(&carries).unwrap(), bytes);
        }
    }

    /// Spec: STATE 6.2 (an undo record in its canonical encoding), 8.1 (a changed record is refused or is the record
    /// it decodes to; loaded into a journal, it is refused or loads, and never panics)
    #[test]
    fn a_changed_undo_record_is_refused_or_its_own(block in 100u64..=117, edits in edits()) {
        let state = &chain().state;
        let base = state.undo_record(block).unwrap().to_bytes();
        let bytes = edited(&base, &edits);
        if let Ok(record) = UndoRecord::from_bytes(&bytes) {
            prop_assert_eq!(record.to_bytes(), bytes);
            let book = state.book();
            let windows = book.windows().map(|(m, w)| (*m, w.clone())).collect();
            let mut loaded =
                DeploymentState::from_rows(*state.config(), *book.cursor(), &state.to_rows(), windows).unwrap();
            let records: Vec<_> = (100..=117)
                .map(|b| (b, if b == block { record.clone() } else { state.undo_record(b).unwrap() }))
                .collect();
            if loaded.load_journal(&records).is_ok() {
                // A record that loads is rolled back without a panic: done, or refused as no record of a block.
                if let Err(error) = loaded.rollback_to(99) {
                    prop_assert!(matches!(error, UndoError::NotInJournal { .. }), "{error}");
                }
            }
        }
    }

    /// Spec: STATE 8.1, 8.3 (bytes after a valid header, or any bytes, are refused or imported; never a panic)
    #[test]
    fn any_bytes_after_a_header_import_or_are_refused(tail in proptest::collection::vec(any::<u8>(), 0..600)) {
        let config = *chain().state.config();
        // The header: magic 4, format 2, reducer 4, chain 8, book 20, block 8, hash 32, time 8 (STATE.md 8.4).
        let header = &snapshot()[..86];
        for bytes in [[header, &tail].concat(), tail] {
            if let Ok((state, carries)) = DeploymentState::import_snapshot(config, &bytes) {
                prop_assert_eq!(state.export_snapshot(&carries).unwrap(), bytes);
            }
        }
    }

    /// Spec: STATE 6.2 (any bytes as an undo record, a row of any table, or a memory change loaded into a journal: an
    /// error, or a value that encodes back to them; never a panic)
    #[test]
    fn any_bytes_decode_or_are_refused(
        bytes in proptest::collection::vec(any::<u8>(), 0..400),
        code in 0u8..=17,
        kind in 0u8..=16,
        cut in any::<usize>(),
    ) {
        if let Ok(record) = UndoRecord::from_bytes(&bytes) {
            prop_assert_eq!(record.to_bytes(), bytes.clone());
        }
        if let Some(table) = Table::from_code(code) {
            let mut rows = StateRows::default();
            if rows.push_encoded(table, &bytes).is_err() {
                prop_assert_eq!(rows, StateRows::default());
            }
        }
        let split = if bytes.is_empty() { 0 } else { cut % bytes.len() };
        let (key, previous) = bytes.split_at(split);
        let record = UndoRecord {
            cursor: (99, B256::with_last_byte(99), super::logs::T0),
            memory: vec![MemoryChange { kind, key: key.to_vec(), previous: Some(previous.to_vec()) }],
            rows: vec![RowChange { table: code, key: key.to_vec(), previous: None }],
            windows: vec![],
        };
        let mut fresh = Chain::new();
        fresh.ok(&[]);
        let mut state = fresh.state;
        if state.load_journal(&[(100, record)]).is_ok() {
            prop_assert_eq!(state.rollback_to(99), Ok(()));
        }
    }
}
