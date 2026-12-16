//! A snapshot file of a state with something in every section, written byte by byte from STATE.md 8.4: the header,
//! then the `BookState` nested as section 2 declares it (market 1 holding version 2, which holds a warm range, the
//! pool record at position 9 and maker C's slot 7 with its record at index 3, then the market's take window), the fee
//! pot, broker C with its delegate and Hosting total, the strategy, its pair and the binding of the pair's bid, the
//! cursor; then an hourly value, an account's touched block and the carry. The state is put together from its table rows by column name (STATE.md 7), not
//! from these bytes, so the bytes check the encoder's order, and their import checks the decoder's.

use alloy_primitives::B256;
use std::collections::BTreeMap;

use super::bytes::Bytes;
use super::goldens::{
    T, binding_key_bytes, broker, broker_bytes, market, market_bytes, pair, pair_bytes,
    pair_key_bytes, strategy, strategy_bytes, take, take_bytes, total, total_bytes,
};
use super::row_goldens::{a, at, batch_order, pool_record, w};
use crate::protocol::ids::{MarketId, Pos, Slot, TokenId, VersionNo};
use crate::state::snapshot::Carries;
use crate::state::tables::StateRows;
use crate::state::tables::images::{
    account_row, batch_row, delegate_row, hosting_row, market_row, pool_row, slot_row, token_row,
    version_row, warm_row,
};
use crate::state::tables::rows::{BindingRow, FeePotRow, HourlyRow};
use crate::state::types::{
    Account, BatchSlot, BookSettings, Cursor, Delegate, Inflow, TakeWindow, Token, Version,
    VersionCause, WarmRange,
};
use crate::state::{DeploymentConfig, DeploymentState};

pub(super) const BOOK: u8 = 0xb0;
pub(super) const HOUR: u64 = 1_699_999_200;

fn cursor() -> Cursor {
    Cursor {
        block: 120,
        hash: B256::repeat_byte(0x12),
        time: T + 100,
        finalized_block: 120,
        finalized_hash: B256::repeat_byte(0x12),
    }
}

fn seat() -> Delegate {
    Delegate {
        generation: 1,
        expiry: 9_999,
        actions: 9,
        all_markets: false,
        retired: false,
        market_permissions: [(MarketId(1), true)].into(),
        inflow: [(
            a(0xb2),
            Inflow {
                remaining: w(500),
                set: true,
            },
        )]
        .into(),
    }
}

fn slot() -> BatchSlot {
    BatchSlot {
        maker: a(0xc1),
        slot: Slot(7),
        // USED alone (bit 1): index 3's record has ended, so no index is live (STATE.md 2).
        word: w(2),
        set: w(0x5678),
        update_count: 3,
        orders: [None, None, None, Some(batch_order())],
    }
}

fn tokens() -> [(TokenId, Token); 2] {
    let base = Token {
        address: a(0xa1),
        symbol: Some("B".to_owned()),
        name: Some("Base".to_owned()),
        decimals: Some(18),
        registered_block: 100,
        metadata_block: 101,
    };
    let quote = Token {
        address: a(0xb2),
        symbol: None,
        name: None,
        decimals: None,
        registered_block: 100,
        metadata_block: 0,
    };
    [(TokenId(1), base), (TokenId(2), quote)]
}

/// The state, from its rows by column name and its window (STATE.md 7).
fn state() -> DeploymentState {
    let version_key = (MarketId(1), VersionNo(2));
    let version = Version {
        version: VersionNo(2),
        fee_ppm: 300,
        maker_bps: 5_000,
        cause: VersionCause::Fee,
        made: at(110, 0, 0),
        made_tx: B256::repeat_byte(0x66),
        made_time: T + 50,
    };
    let range = WarmRange {
        from: 5,
        n: 10,
        made: at(100, 4, 0),
    };
    let slot_key = (MarketId(1), VersionNo(2), a(0xc1), Slot(7));
    let account = Account {
        balance: Some(w(77)),
        read_block: Some(119),
        touched_block: 118,
    };
    let rows = StateRows {
        settings: Some(BookSettings {
            owner: a(0xde),
            pending_owner: Some(a(0xee)),
            fee_recipient: a(0xfe),
            listing_fee: w(10_000_000_000_000_000),
            global_fee_floor_ppm: 50,
            global_maker_bps: 5_000,
            native_fees: w(30_000_000_000_000_000),
        }),
        tokens: tokens().iter().map(|(id, t)| token_row(*id, t)).collect(),
        markets: vec![market_row(&market())],
        versions: vec![version_row(version_key, &version)],
        warm_ranges: vec![warm_row(version_key, &range)],
        pool_orders: vec![pool_row(
            (MarketId(1), VersionNo(2), Pos(9)),
            &pool_record(),
        )],
        batch_slots: vec![slot_row(slot_key, &slot())],
        batch_orders: vec![batch_row(slot_key, &batch_order())],
        accounts: vec![account_row((a(0x0a), TokenId(2)), &account)],
        fee_pots: vec![FeePotRow {
            token_id: TokenId(2),
            amount: w(300),
        }],
        brokers: vec![broker()],
        delegates: vec![delegate_row((a(0xc1), a(0x5a)), &seat())],
        strategies: vec![strategy()],
        flip_pairs: vec![pair()],
        bindings: vec![BindingRow {
            strategy: a(0x5a),
            market_id: MarketId(1),
            version: VersionNo(2),
            pos: Pos(9),
            pair_id: 3,
        }],
        hourly: vec![HourlyRow {
            owner: a(0x0a),
            market_id: MarketId(1),
            hour: HOUR,
            value: w(1_500_000),
        }],
        hosting: vec![hosting_row((a(0xc1), TokenId(2)), &total())],
        ..StateRows::default()
    };
    let window = TakeWindow {
        takes: [take(105)].into(),
        before: Some(take(104)),
    };
    let config = DeploymentConfig::book_only(56, a(BOOK));
    let windows = BTreeMap::from([(MarketId(1), window)]);
    DeploymentState::from_rows(config, cursor(), &rows, windows).unwrap()
}

/// STATE.md 2's `PoolOrder`, field by field (position 9's record of `row_goldens`).
fn pool_record_bytes() -> Vec<u8> {
    Bytes::new()
        .u32(9)
        .u32(2)
        .addr(a(0xc1))
        .addr(a(0x0a))
        .bool(true)
        .u32(34_200_001)
        .u8(2)
        .u32(34_200_002)
        .word(1_100)
        .word(1_200)
        .word(1_300)
        .word(1_400)
        .word(100)
        .word(16)
        .word(17)
        .word(18)
        .word(19)
        .word(20)
        .u8(1)
        .u32(4)
        .some()
        .ordinal(102, 5, 6)
        .some()
        .bool(false)
        .some()
        .u32(34_200_003)
        .word(21)
        .bytes(&[0x17, 0x48, 0x76, 0xe8, 0x00])
        .u32(5)
        .some()
        .ordinal(104, 7, 8)
        .u64(T + 1)
        .b256(B256::repeat_byte(0x44))
        .ordinal(101, 9, 10)
        .b256(B256::repeat_byte(0x55))
        .u64(T + 2)
        .none()
        .done()
}

/// STATE.md 2's `BatchOrder`, field by field (index 3's record of `row_goldens`).
fn batch_order_bytes() -> Vec<u8> {
    Bytes::new()
        .u8(3)
        .u32(2)
        .addr(a(0x0a))
        .bool(false)
        .u32(34_200_001)
        .u8(1)
        .u32(34_200_002)
        .word(11)
        .word(12)
        .word(13)
        .word(28)
        .word(15)
        .word(16)
        .word(17)
        .word(18)
        .word(19)
        .word(20)
        .u8(3)
        .u32(4)
        .none()
        .none()
        .some()
        .ordinal(104, 7, 3)
        .u64(T + 1)
        .b256(B256::repeat_byte(0x44))
        .ordinal(101, 9, 3)
        .b256(B256::repeat_byte(0x55))
        .u64(T + 2)
        .some()
        .ordinal(105, 6, 0)
        .u64(T + 3)
        .done()
}

/// Market 1: its fields, then its versions (version 2: its fields, warm ranges, positions, slots), then its window.
fn market_section() -> Vec<u8> {
    Bytes::new()
        .count(1)
        .u32(1)
        .raw(&market_bytes())
        .count(1)
        .u16(2)
        .u16(2)
        .u32(300)
        .u32(5_000)
        .u8(1)
        .ordinal(110, 0, 0)
        .b256(B256::repeat_byte(0x66))
        .u64(T + 50)
        .count(1)
        .u32(5)
        .u64(10)
        .ordinal(100, 4, 0)
        .count(1)
        .u32(9)
        .raw(&pool_record_bytes())
        .count(1)
        .addr(a(0xc1))
        .u16(7)
        .addr(a(0xc1))
        .u16(7)
        .word(2)
        .word(0x5678)
        .u32(3)
        .count(4)
        .none()
        .none()
        .none()
        .some()
        .raw(&batch_order_bytes())
        .count(1)
        .raw(&take_bytes(105))
        .some()
        .raw(&take_bytes(104))
        .done()
}

/// The book's settings, its two tokens (no pair default).
fn settings_and_tokens() -> Vec<u8> {
    Bytes::new()
        .addr(a(0xde))
        .some()
        .addr(a(0xee))
        .addr(a(0xfe))
        .word(10_000_000_000_000_000)
        .u32(50)
        .u32(5_000)
        .word(30_000_000_000_000_000)
        .count(0)
        .count(2)
        .u32(1)
        .addr(a(0xa1))
        .some()
        .bytes(b"B")
        .some()
        .bytes(b"Base")
        .some()
        .u8(18)
        .u64(100)
        .u64(101)
        .u32(2)
        .addr(a(0xb2))
        .none()
        .none()
        .none()
        .u64(100)
        .u64(0)
        .done()
}

pub(super) fn expected() -> Vec<u8> {
    let cursor_head = Bytes::new()
        .u64(120)
        .b256(B256::repeat_byte(0x12))
        .u64(T + 100)
        .done();
    let chain = Bytes::new().u64(56).addr(a(BOOK)).done();
    Bytes::new()
        .raw(b"OLOS")
        .u16(1)
        // Reducer 5.
        .u32(5)
        .raw(&chain)
        .raw(&cursor_head)
        .raw(&chain)
        .raw(&settings_and_tokens())
        .raw(&market_section())
        // fee_pots: token 2's.
        .count(1)
        .u32(2)
        .word(300)
        // brokers: C, its delegate S (generation 1, expiry 9,999, actions 9, one permission, one inflow), its total.
        .count(1)
        .addr(a(0xc1))
        .raw(&broker_bytes())
        .count(1)
        .addr(a(0x5a))
        .u64(1)
        .u64(9_999)
        .u16(9)
        .bool(false)
        .bool(false)
        .count(1)
        .u32(1)
        .bool(true)
        .count(1)
        .addr(a(0xb2))
        .word(500)
        .bool(true)
        .count(1)
        .u32(2)
        .raw(&total_bytes())
        // strategies, pairs, bindings, then the cursor last.
        .count(1)
        .addr(a(0x5a))
        .raw(&strategy_bytes())
        .count(1)
        .raw(&pair_key_bytes())
        .raw(&pair_bytes())
        .count(1)
        .raw(&binding_key_bytes())
        .u32(3)
        .raw(&cursor_head)
        .u64(120)
        .b256(B256::repeat_byte(0x12))
        // walletHourly, accounts (touched_block only), mismatchCarry.
        .count(1)
        .addr(a(0x0a))
        .u32(1)
        .u64(HOUR)
        .word(1_500_000)
        .count(1)
        .addr(a(0x0a))
        .u32(2)
        .u64(118)
        .count(1)
        .addr(a(0xc1))
        .done()
}

fn carries() -> Carries {
    Carries {
        mismatches: [a(0xc1)].into(),
    }
}

/// Spec: STATE 8.4 (the header; the BookState with each market's versions, warm ranges, positions, slots and window
/// inside it, the strategy's pair and binding, the cursor last; then walletHourly, accounts, mismatchCarry), 8.1, 2, 7
#[test]
fn a_full_book_is_its_snapshot_bytes() {
    let state = state();
    assert_eq!(state.export_snapshot(&carries()).unwrap(), expected());
    let config = *state.config();
    let (imported, read) = DeploymentState::import_snapshot(config, &expected()).unwrap();
    assert_eq!(read, carries());
    assert_eq!(imported.hashes(), state.hashes());
    assert_eq!(imported.book(), state.book());
    assert_eq!(
        imported.account((a(0x0a), TokenId(2))),
        Some(&Account {
            balance: None,
            read_block: None,
            touched_block: 118
        })
    );
}
