//! The snapshot file (STATE.md 8.4) and the manifest (8.5), worked by hand: a state before its book's first log,
//! byte by byte; every refusal of an import (8.1, 8.3); a state with a market, a batch slot, a pool order and a take
//! window exported, imported and exported again; and a manifest's canonical JSON (RFC 8785).

use alloy_primitives::{Address, B256, U256};

use super::batch::two_filled_asks;
use super::logs::*;
use super::pool::P1;
use crate::REDUCER_VERSION;
use crate::state::error::{CanonicalError, SnapshotError};
use crate::state::snapshot::manifest::{Manifest, ManifestError, Source, Sources};
use crate::state::snapshot::{Carries, FORMAT};
use crate::state::{DeploymentConfig, DeploymentState};

fn config() -> DeploymentConfig {
    DeploymentConfig::book_only(56, book())
}

/// The snapshot of the book before its first log (`Chain::new`), byte by byte, and the offsets of its settings'
/// `pending_owner` and of its `fee_pots` count.
fn fresh_bytes() -> (Vec<u8>, usize, usize) {
    let cursor_head = [
        &99u64.to_be_bytes()[..],
        B256::with_last_byte(99).as_slice(),
        &T0.to_be_bytes(),
    ]
    .concat();
    let chain = [&56u64.to_be_bytes()[..], book().as_slice()].concat();
    let mut bytes = b"OLOS".to_vec();
    // Format 1, reducer 4.
    bytes.extend([0, 1, 0, 0, 0, 4]);
    bytes.extend(&chain);
    bytes.extend(&cursor_head);
    bytes.extend(&chain);
    // BookSettings: owner, pending_owner none, fee_recipient 0, listing_fee 0, floor 0, share 0, native fees 0.
    bytes.extend(deployer().as_slice());
    let pending = bytes.len();
    bytes.push(0);
    bytes.extend([0; 20]);
    bytes.extend([0; 32]);
    bytes.extend([0; 8]);
    bytes.extend([0; 32]);
    // pair_defaults, tokens, markets: none.
    bytes.extend([0; 12]);
    let pots = bytes.len();
    // fee_pots, brokers, strategies, pairs, bindings: none.
    bytes.extend([0; 20]);
    // The cursor, finalized at 99.
    bytes.extend(&cursor_head);
    bytes.extend(99u64.to_be_bytes());
    bytes.extend(B256::with_last_byte(99).as_slice());
    // walletHourly, accounts, mismatchCarry: none.
    bytes.extend([0; 12]);
    (bytes, pending, pots)
}

/// Spec: STATE 8.4 (the header, the BookState with `cursor` last, the four lists), 8.1 (each field's bytes); 8.3 (the
/// import of those bytes exports them again)
#[test]
fn a_fresh_book_is_its_bytes() {
    assert_eq!((FORMAT, REDUCER_VERSION), (1, 4));
    let chain = Chain::new();
    let (expected, _, _) = fresh_bytes();
    assert_eq!(
        chain.state.export_snapshot(&Carries::default()),
        Ok(expected.clone())
    );
    let (state, carries) = DeploymentState::import_snapshot(config(), &expected).unwrap();
    assert_eq!(carries, Carries::default());
    assert_eq!(state.hashes(), chain.state.hashes());
    assert_eq!(state.export_snapshot(&carries), Ok(expected));
}

fn refused(bytes: &[u8]) -> SnapshotError {
    DeploymentState::import_snapshot(config(), bytes).unwrap_err()
}

/// Spec: STATE 8.3 (step 1: this build's format and reducer, the deployment's chain and book), 8.4 (the header's
/// block the cursor's), 8.1 (no trailing bytes; a fee pot of 0 and a pending owner of the zero address stand for
/// nothing)
#[test]
fn an_import_refuses_what_is_no_snapshot_of_the_deployment() {
    let (bytes, pending, pots) = fresh_bytes();
    let with = |at: usize, value: &[u8]| {
        let mut changed = bytes.clone();
        changed.splice(at..at + value.len(), value.iter().copied());
        changed
    };
    assert_eq!(refused(&with(0, b"OLOT")), SnapshotError::Magic);
    assert_eq!(refused(&with(5, &[2])), SnapshotError::Format { found: 2 });
    // A snapshot of an earlier reducer, or of a later one.
    assert_eq!(refused(&with(9, &[3])), SnapshotError::Reducer { found: 3 });
    assert_eq!(refused(&with(9, &[5])), SnapshotError::Reducer { found: 5 });
    assert_eq!(
        refused(&with(17, &[57])),
        SnapshotError::ChainId { found: 57 }
    );
    let other = Address::repeat_byte(0xb1);
    assert_eq!(
        refused(&with(18, other.as_slice())),
        SnapshotError::Book { found: other }
    );
    // The header's block 98, the cursor's 99.
    assert_eq!(refused(&with(45, &[98])), SnapshotError::Header);
    let mut trailing = bytes.clone();
    trailing.push(0);
    assert!(matches!(
        refused(&trailing),
        SnapshotError::Encoding(CanonicalError::TrailingBytes { .. })
    ));
    let mut zero_owner = bytes.clone();
    zero_owner.splice(pending..=pending, [1; 1].into_iter().chain([0; 20]));
    assert!(matches!(
        refused(&zero_owner),
        SnapshotError::Encoding(CanonicalError::NotCanonical { .. })
    ));
    let mut zero_pot = bytes.clone();
    let pot: Vec<u8> = [&[0, 0, 0, 1, 0, 0, 0, 2][..], &[0; 32]].concat();
    zero_pot.splice(pots..pots + 4, pot);
    assert!(matches!(
        refused(&zero_pot),
        SnapshotError::Encoding(CanonicalError::NotCanonical { .. })
    ));
}

/// Spec: STATE 8.4 (a market with its version, a batch slot, a pool order and a take window inside it; the accounts'
/// touched blocks; the carries), 8.3 (step 5: balances unread), 8.2 (an imported state exports to its snapshot)
#[test]
fn a_book_with_orders_and_a_window_round_trips() {
    let mut chain = two_filled_asks();
    chain.ok(&[vec![placed(
        alice(),
        Word::new(P1, false, 2_000_000, 1).word(),
    )]]);
    assert!(
        chain
            .state
            .book()
            .window(crate::protocol::ids::MarketId(1))
            .is_some()
    );
    let carries = Carries {
        mismatches: [Address::repeat_byte(0x6b)].into(),
    };
    let bytes = chain.state.export_snapshot(&carries).unwrap();
    let (state, imported) = DeploymentState::import_snapshot(config(), &bytes).unwrap();
    assert_eq!(imported, carries);
    assert_eq!(state.hashes(), chain.state.hashes());
    assert_eq!(state.recompute_hashes(), Ok(chain.state.hashes()));
    assert_eq!(state.book(), chain.state.book());
    assert_eq!(state.to_rows(), chain.state.to_rows());
    assert!(
        state
            .accounts()
            .all(|(_, a)| a.balance.is_none() && a.read_block.is_none())
    );
    assert_eq!(state.export_snapshot(&carries), Ok(bytes));
}

fn manifest() -> Manifest {
    Manifest {
        format: 1,
        reducer_version: 7,
        chain_id: 56,
        book: Address::repeat_byte(0xab),
        block: 2_000_000,
        block_hash: B256::repeat_byte(0x01),
        block_time: 1_700_100_000,
        state_hash: B256::from(U256::from(2u8)),
        sources: Sources {
            book: Source {
                address: Address::repeat_byte(0xab),
                start_block: 1_000_000,
            },
            router: Some(Source {
                address: Address::repeat_byte(0x22),
                start_block: 1_000_100,
            }),
            broker_factory: None,
            flip_factory: Some(Source {
                address: Address::repeat_byte(0x33),
                start_block: 1_000_200,
            }),
        },
        history_from: (1_000_000, 1_700_000_000),
        stack: "r7-e1-a".to_owned(),
        object: "56/x.snap.zst".to_owned(),
        size: 123_456_789,
        sha256: B256::repeat_byte(0xcd),
        created_at: "2026-01-01T00:00:00Z".to_owned(),
        signature: Some(vec![0x30, 0x06]),
    }
}

/// Spec: STATE 8.5 (the members; the signature over the canonical JSON without `signature`: keys sorted, no
/// whitespace, RFC 8785; an unconfigured source absent)
#[test]
fn a_manifest_signs_its_canonical_json() {
    let hex = |byte: &str, n: usize| format!("0x{}", byte.repeat(n));
    let state_hash = format!("0x{}02", "00".repeat(31));
    let unsigned = format!(
        concat!(
            r#"{{"block":2000000,"blockHash":"{}","blockTime":1700100000,"book":"{}","chainId":56,"#,
            r#""createdAt":"2026-01-01T00:00:00Z","format":1,"historyFrom":{{"block":1000000,"time":1700000000}},"#,
            r#""object":"56/x.snap.zst","reducerVersion":7,"sha256":"{}","size":123456789,"#,
            r#""sources":{{"book":{{"address":"{}","startBlock":1000000}},"#,
            r#""flipFactory":{{"address":"{}","startBlock":1000200}},"#,
            r#""router":{{"address":"{}","startBlock":1000100}}}},"stack":"r7-e1-a","stateHash":"{}"}}"#
        ),
        hex("01", 32),
        hex("ab", 20),
        hex("cd", 32),
        hex("ab", 20),
        hex("33", 20),
        hex("22", 20),
        state_hash,
    );
    let m = manifest();
    assert_eq!(m.signing_bytes(), Ok(unsigned.clone().into_bytes()));
    let signed = format!(
        "{},\"signature\":\"0x3006\",{}",
        &unsigned[..unsigned.find(",\"size\"").unwrap()],
        &unsigned[unsigned.find("\"size\"").unwrap()..]
    );
    assert_eq!(m.to_json(), Ok(signed.into_bytes()));

    let mut escaped = manifest();
    escaped.stack = "a\"b\\c\n\u{1}é".to_owned();
    let json = String::from_utf8(escaped.signing_bytes().unwrap()).unwrap();
    assert!(json.contains(r#""stack":"a\"b\\c\n\u0001é""#));

    let mut large = manifest();
    large.size = 1 << 53;
    assert_eq!(
        large.signing_bytes(),
        Err(ManifestError::Number {
            member: "size",
            value: 1 << 53
        })
    );
}
