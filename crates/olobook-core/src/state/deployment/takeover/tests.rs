//! Tests of a takeover's load (SYNC.md 7.3): a follower's state adopted with the database's accounts, hourly values
//! and journal equals the state a full load gives at the same cursor (STATE.md 1, 7), and every refusal leaves the
//! follower's state as it was.

use alloy_primitives::{Address, B256, U256};
use std::collections::BTreeMap;

use super::AdoptError;
use crate::protocol::ids::MarketId;
use crate::state::snapshot::Carries;
use crate::state::tables::StateRows;
use crate::state::tables::rows::{AccountRow, HourlyRow};
use crate::state::test_support::logs::*;
use crate::state::test_support::periphery_logs::*;
use crate::state::undo::UndoRecord;
use crate::state::{BalanceRead, DeploymentConfig, DeploymentState, RecordError, UndoError};

const P1: u32 = 34_200_000;
const P15: u32 = 34_250_000;
const P2: u32 = 34_300_000;
/// The block the follower's snapshot is taken at.
const SNAPSHOT: u64 = 103;
/// The writer's last block.
const HEAD: u64 = 106;

fn owner() -> Address {
    Address::repeat_byte(0x0a)
}
fn clone() -> Address {
    Address::repeat_byte(0xc1)
}
fn factory() -> Address {
    Address::repeat_byte(0xf1)
}

/// Block `number`'s hash on the test chain.
fn hash_of(number: u64) -> B256 {
    B256::from(U256::from(number))
}

fn config() -> DeploymentConfig {
    DeploymentConfig {
        chain_id: 56,
        book: book(),
        router: None,
        broker_factory: Some(factory()),
        flip_factory: None,
    }
}

/// Blocks 100 to 103: settings and market 1 (300 ppm, a 5,000 bps share, minQuote 1), a clone, two pool orders, four
/// warmed positions and a batch post of two asks.
fn first_blocks() -> Chain {
    let mut chain = Chain::with(config());
    let market = Config {
        base_id: 1,
        quote_id: 2,
        spacing: 1,
        min_quote: 1,
        proprietary: false,
        maker_bps: 5_000,
        fee_ppm: 300,
        version: 1,
        market_id: 1,
    };
    chain.ok(&[vec![
        global_fee_floor_set(50),
        global_maker_share_set(5_000),
        listing_fee_set(0),
        market_listed(1, base_token(), quote_token(), market.word()),
    ]]);
    chain
        .block_from(&[vec![
            by(clone(), clone_initialized(owner())),
            by(factory(), broker_created(owner(), clone())),
        ]])
        .unwrap();
    chain.ok(&[
        vec![placed(alice(), Word::new(P2, false, 1_000_000, 2).word())],
        vec![
            placed(bob(), Word::new(P1, true, 1_000_000, 3).word()),
            pool_warmed(market_key(1, 1), 100, 4),
        ],
    ]);
    let word = main_word(&[
        (0, P15, 0, 1_000_000, false),
        (1, P15 + 10_000, 0, 2_000_000, false),
    ]);
    let set = settlement_word(&[(0, 1_000_000), (1, 2_000_000)]);
    chain.ok(&[vec![batch_updated(
        alice(),
        batch_packed(0, 0b0011, 3, 1, 1),
        word,
        set,
    )]]);
    chain
}

/// Blocks 104 to 106, two hours after 103: a take of the pool ask (400,000 at P = 2: quote 800,000, fee 240), a
/// deposit through the clone (its Ops, then the Transfer: EVENTS.md 7.4), and one more bid; positions warmed in the first
/// and the last.
fn later_blocks(chain: &mut Chain) {
    chain.waited += 7_200;
    let take = TakeEv {
        key: market_key(1, 1),
        taker: bob(),
        buy: true,
        count: 1,
        base: 400_000,
        quote: 800_000,
        fee: 240,
        fills: pool_fills(&[(2, 0, 400_000)]),
    };
    chain.ok(&[vec![take.ev(), pool_warmed(market_key(1, 1), 200, 5)]]);
    let deposit_op = [
        &[0u8, 5][..],
        &2u32.to_be_bytes(),
        &U256::from(5_000_000u32).to_be_bytes::<32>()[16..],
    ]
    .concat();
    chain
        .block_from(&[vec![
            by(book(), ops(clone(), &deposit_op)),
            by(quote_token(), transfer(owner(), book(), 5_000_000)),
        ]])
        .unwrap();
    chain.ok(&[vec![
        placed(bob(), Word::new(P1, true, 1_000, 4).word()),
        pool_warmed(market_key(1, 1), 300, 6),
    ]]);
}

/// The writer at block 106 with every account read and its blocks up to `finalized` final, and a follower that
/// imported the writer's snapshot at block 103 (finalized 99) and applied blocks 104 to 106 from the same logs.
fn writer_and_follower(finalized: u64) -> (Chain, Chain) {
    let mut writer = first_blocks();
    let snapshot = writer.state.export_snapshot(&Carries::default()).unwrap();
    let (imported, _) = DeploymentState::import_snapshot(config(), &snapshot).unwrap();
    let mut follower = Chain {
        state: imported,
        number: SNAPSHOT,
        waited: writer.waited,
        senders: BTreeMap::new(),
        outputs: BTreeMap::new(),
    };
    later_blocks(&mut writer);
    later_blocks(&mut follower);
    let reads: Vec<BalanceRead> = writer
        .state
        .accounts()
        .enumerate()
        .map(|(i, ((owner, token_id), _))| BalanceRead {
            owner: *owner,
            token_id: *token_id,
            balance: U256::from(1_000 * (i + 1)),
        })
        .collect();
    writer.state.set_balances(&reads).unwrap();
    writer
        .state
        .finalize(finalized, hash_of(finalized))
        .unwrap();
    (writer, follower)
}

/// The database at the writer's commit: its rows and the undo records of its tail blocks.
fn database(writer: &Chain) -> (StateRows, Vec<(u64, UndoRecord)>) {
    let finalized = writer.state.book().cursor().finalized_block;
    let records = (finalized + 1..=HEAD)
        .map(|block| (block, writer.state.undo_record(block).unwrap()))
        .collect();
    (writer.state.to_rows(), records)
}

/// The full load at the writer's cursor (STATE.md 7).
fn full_load(writer: &Chain) -> DeploymentState {
    let (rows, records) = database(writer);
    let windows = writer
        .state
        .book()
        .windows()
        .map(|(m, w)| (*m, w.clone()))
        .collect();
    let cursor = *writer.state.book().cursor();
    let mut full = DeploymentState::from_rows(config(), cursor, &rows, windows).unwrap();
    full.load_journal(&records).unwrap();
    full
}

fn assert_same(a: &DeploymentState, b: &DeploymentState) {
    assert_eq!(a.hashes(), b.hashes());
    assert_eq!(a.recompute_hashes(), Ok(b.hashes()));
    assert_eq!(a.row_images(), b.row_images());
    assert_eq!(a.to_rows(), b.to_rows());
    assert_eq!(a.book().cursor(), b.book().cursor());
    assert_eq!(
        a.export_snapshot(&Carries::default()),
        b.export_snapshot(&Carries::default())
    );
}

/// Spec: SYNC 7.3 (a former follower at the durable cursor keeps its BookState and loads the journal, the accounts and
/// the hourly values from the database); STATE 1 (one state, three forms: the result is the full load's), 6.1 (the
/// finalized block moves forward only; the journal holds the blocks above it), 6.3, 7
#[test]
fn an_adopted_follower_is_the_full_load_whatever_is_final() {
    // Finalized as the follower holds it (99), moved forward into its own journal (102), and at the cursor (106).
    for finalized in [99, 102, HEAD] {
        let (writer, mut follower) = writer_and_follower(finalized);
        let (rows, records) = database(&writer);
        assert!(
            !rows.hourly.is_empty(),
            "the two-hour wait writes hourly values"
        );
        assert_eq!(follower.state.hashes(), writer.state.hashes());
        assert!(follower.state.accounts().all(|(_, a)| a.balance.is_none()));
        follower
            .state
            .adopt_for_writer(
                (finalized, hash_of(finalized)),
                &rows.accounts,
                &rows.hourly,
                &records,
            )
            .unwrap();
        let mut adopted = follower.state;
        let mut full = full_load(&writer);
        assert_same(&adopted, &full);
        assert_eq!((adopted.lists_held(), full.lists_held()), (0, 0));
        assert_eq!(
            adopted.accounts().collect::<Vec<_>>(),
            full.accounts().collect::<Vec<_>>()
        );
        for (block, record) in &records {
            assert_eq!(adopted.undo_record(*block).as_ref(), Ok(record));
            assert_eq!(adopted.undo_record(*block), full.undo_record(*block));
        }
        // Both roll back to the finalized block alike (below the follower's snapshot when it is 99), and no further.
        adopted.rollback_to(finalized).unwrap();
        full.rollback_to(finalized).unwrap();
        assert_same(&adopted, &full);
        if let Some(below) = finalized.checked_sub(1) {
            let refused = UndoError::BelowFinalized {
                block: below,
                finalized,
            };
            assert_eq!(adopted.rollback_to(below), Err(refused));
        }
    }
}

/// The follower, the database (finalized at 102) and the refusal of an adoption with these inputs, after checking it
/// left the follower's state as it was, its own journal included.
struct Refusals {
    follower: DeploymentState,
    rows: StateRows,
    records: Vec<(u64, UndoRecord)>,
}

impl Refusals {
    fn new() -> Self {
        let (writer, follower) = writer_and_follower(102);
        let (rows, records) = database(&writer);
        Self {
            follower: follower.state,
            rows,
            records,
        }
    }

    fn refused(
        &self,
        finalized: (u64, B256),
        accounts: &[AccountRow],
        hourly: &[HourlyRow],
        journal: &[(u64, UndoRecord)],
    ) -> AdoptError {
        let mut state = self.follower.clone();
        let error = state
            .adopt_for_writer(finalized, accounts, hourly, journal)
            .unwrap_err();
        assert_same(&state, &self.follower);
        state.rollback_to(SNAPSHOT).unwrap();
        error
    }

    /// The database's inputs with the accounts replaced.
    fn with_accounts(&self, accounts: &[AccountRow]) -> AdoptError {
        self.refused(
            (102, hash_of(102)),
            accounts,
            &self.rows.hourly,
            &self.records,
        )
    }

    /// The database's inputs with the hourly rows replaced.
    fn with_hourly(&self, hourly: &[HourlyRow]) -> AdoptError {
        self.refused(
            (102, hash_of(102)),
            &self.rows.accounts,
            hourly,
            &self.records,
        )
    }
}

/// Spec: SYNC 7.3 (only a follower holding the database's state at the cursor is adopted); STATE 6.1 (the finalized
/// block only moves forward, never past the cursor; the journal chains from it to the cursor), 7 (step 6: a record's
/// warm range list is a beginning of the next one's)
#[test]
fn an_adoption_refuses_a_finalized_block_that_moves_back_or_a_broken_journal() {
    let case = Refusals::new();
    // Below the follower's 99, above the cursor, or 99 with another hash.
    for (given, hash) in [
        (98, hash_of(98)),
        (HEAD + 1, hash_of(HEAD + 1)),
        (99, hash_of(7)),
    ] {
        let error = case.refused(
            (given, hash),
            &case.rows.accounts,
            &case.rows.hourly,
            &case.records,
        );
        assert_eq!(error, AdoptError::Finalized { have: 99, given });
    }
    // Without block 103's record, block 104's does not chain from the finalized block 102.
    let error = case.refused(
        (102, hash_of(102)),
        &case.rows.accounts,
        &case.rows.hourly,
        &case.records[1..],
    );
    assert_eq!(
        error,
        AdoptError::Journal(RecordError::Order { block: 104 })
    );
    // Block 106's record has the two ranges warmed before it; without them its list is shorter than block 104's.
    let mut records = case.records.clone();
    let last = &mut records.last_mut().unwrap().1.memory;
    let warmed = last.iter_mut().find(|entry| entry.kind == 6).unwrap();
    assert!(warmed.previous.take().is_some());
    let error = case.refused(
        (102, hash_of(102)),
        &case.rows.accounts,
        &case.rows.hourly,
        &records,
    );
    assert_eq!(
        error,
        AdoptError::Journal(RecordError::WarmRanges { block: HEAD })
    );
}

/// Spec: SYNC 7.3 (a follower knows the pairs, not the balances or read blocks); STATE 9.1 (touched blocks are in the
/// full hash, tag 33: the follower holds the database's)
#[test]
fn an_adoption_refuses_account_rows_that_are_not_the_followers_pairs() {
    let case = Refusals::new();
    let first = case.rows.accounts[0].clone();
    let account = |what| AdoptError::Account {
        owner: first.owner,
        token_id: first.token_id,
        what,
    };
    let stranger = AccountRow {
        owner: Address::repeat_byte(0x99),
        ..first.clone()
    };
    let error = case.with_accounts(&[case.rows.accounts.clone(), vec![stranger.clone()]].concat());
    let unknown = AdoptError::Account {
        owner: stranger.owner,
        token_id: stranger.token_id,
        what: "a pair the state does not hold",
    };
    assert_eq!(error, unknown);
    assert_eq!(
        case.with_accounts(&case.rows.accounts[1..]),
        account("a pair without a row")
    );
    let doubled = [case.rows.accounts.clone(), vec![first.clone()]].concat();
    assert_eq!(
        case.with_accounts(&doubled),
        account("two rows of one pair")
    );
    let touched = AccountRow {
        touched_block: first.touched_block + 1,
        ..first.clone()
    };
    let rows = [vec![touched], case.rows.accounts[1..].to_vec()].concat();
    assert_eq!(case.with_accounts(&rows), account("another touched block"));
}

/// Spec: SYNC 7.3 (the hourly values come from the database); EVENTS 8 (the follower computed them itself); STATE 9.1
/// (they are in the full hash, tag 32: compared, never replaced)
#[test]
fn an_adoption_refuses_hourly_rows_that_are_not_the_followers_values() {
    let case = Refusals::new();
    let hour = case.rows.hourly[0].clone();
    let fault = AdoptError::Hourly {
        owner: hour.owner,
        market_id: hour.market_id,
        hour: hour.hour,
    };
    let valued = HourlyRow {
        value: hour.value + U256::from(1u8),
        ..hour.clone()
    };
    let rows = [vec![valued], case.rows.hourly[1..].to_vec()].concat();
    assert_eq!(case.with_hourly(&rows), fault);
    assert_eq!(case.with_hourly(&case.rows.hourly[1..]), fault);
    let extra = HourlyRow {
        market_id: MarketId(9),
        ..hour.clone()
    };
    let rows = [case.rows.hourly.clone(), vec![extra.clone()]].concat();
    let unknown = AdoptError::Hourly {
        owner: extra.owner,
        market_id: MarketId(9),
        hour: extra.hour,
    };
    assert_eq!(case.with_hourly(&rows), unknown);
}

/// Spec: SYNC 7.3 (the adopted follower is the writer from the cursor on), 4.3 (a reorg found after the takeover rolls
/// back below the cursor, ACCEPTANCE B3); STATE 6.3 (the blocks applied after a rollback are journaled anew), SCHEMA 6
/// (a batch's state rows are the journaled blocks' writes)
#[test]
fn an_adopted_follower_rolled_back_below_the_cursor_holds_the_new_blocks_rows() {
    let (mut writer, mut follower) = writer_and_follower(99);
    let (rows, records) = database(&writer);
    follower
        .state
        .adopt_for_writer((99, hash_of(99)), &rows.accounts, &rows.hourly, &records)
        .unwrap();
    for chain in [&mut follower, &mut writer] {
        chain.state.rollback_to(HEAD - 1).unwrap();
        chain.number = HEAD - 1;
        chain.ok(&[vec![placed(bob(), Word::new(P15, true, 1_000, 5).word())]]);
    }
    let writes = follower.state.row_writes(HEAD - 1).unwrap();
    assert!(!writes.is_empty(), "the new block 106 wrote position 5");
    assert_eq!(Ok(writes), writer.state.row_writes(HEAD - 1));
    // Block 105's record was loaded at the takeover: its rows were committed and stay refused.
    assert_eq!(
        follower.state.row_writes(HEAD - 2),
        Err(UndoError::WritesDropped { through: HEAD - 1 })
    );
}
