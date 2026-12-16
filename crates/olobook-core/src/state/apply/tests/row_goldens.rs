//! Table rows and an undo record written byte by byte from the documents: SCHEMA.md 3.5's and 3.6's columns in DDL
//! order, `dep` left out, as STATE.md 6.2 encodes them, and an undo record whose take windows changed (6.2). Every
//! field holds a value no other field of its type holds, so two columns swapped show.

use alloy_primitives::{Address, B256, U256};
use num_bigint::BigUint;

use super::bytes::Bytes;
use super::goldens::{T, take, take_bytes};
use crate::protocol::ids::{MarketId, Ordinal, Pos, Slot, Tick, VersionNo};
use crate::state::encoding::encode;
use crate::state::tables::images::{batch_row, pool_row};
use crate::state::types::{
    BatchOrder, BatchStatus, Decimal, FillRef, PoolOrder, PoolStatus, SvtReference,
};
use crate::state::undo::{UndoRecord, WindowRecord};

pub(super) fn a(byte: u8) -> Address {
    Address::repeat_byte(byte)
}
pub(super) fn w(n: u64) -> U256 {
    U256::from(n)
}
pub(super) fn at(block: u64, log_index: u32, sub_index: u32) -> Ordinal {
    Ordinal {
        block,
        log_index,
        sub_index,
    }
}

pub(super) fn pool_record() -> PoolOrder {
    PoolOrder {
        pos: Pos(9),
        incarnation: 2,
        maker: a(0xc1),
        owner: a(0x0a),
        is_bid: true,
        tick: Tick(34_200_001),
        q: 2,
        placed_tick: Tick(34_200_002),
        placed_amount: w(1_100),
        open: w(1_200),
        unclaimed: w(1_300),
        filled_total: w(1_400),
        claimed_total: w(100),
        proceeds_base_total: w(16),
        proceeds_quote_total: w(17),
        refunded_base_total: w(18),
        refunded_quote_total: w(19),
        maker_part_total: w(20),
        status: PoolStatus::PartiallyFilled,
        modifications: 4,
        queue: Some(at(102, 5, 6)),
        crossing: Some(false),
        svt: Some(SvtReference {
            best_tick: Tick(34_200_003),
            walk_base: w(21),
            walk_quote: Decimal {
                num: BigUint::from(100_000_000_000u64),
                exp: 5,
            },
        }),
        last_fill: Some(FillRef {
            ordinal: at(104, 7, 8),
            time: T + 1,
            tx: B256::repeat_byte(0x44),
        }),
        created: at(101, 9, 10),
        created_tx: B256::repeat_byte(0x55),
        created_time: T + 2,
        closed: None,
    }
}

/// Spec: SCHEMA 3.5 (`pool_orders`' columns in DDL order, `dep` left out), STATE 6.2 (each column as the integer type
/// of its field, a numeric as `U256`, `svt_walk_quote_num` as `BigUint`, a timestamp as `u64`, a nullable column as
/// `Option`)
#[test]
fn a_pool_orders_row_is_its_columns() {
    let key = (MarketId(1), VersionNo(3), Pos(9));
    let expected = Bytes::new()
        .u32(1)
        .u16(3)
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
        .u64(102)
        .some()
        .u32(5)
        .some()
        .u32(6)
        .some()
        .bool(false)
        .some()
        .u32(34_200_003)
        .some()
        .word(21)
        // 10^11 = 0x17_4876_e800: its length, then its bytes without leading zeros.
        .some()
        .bytes(&[0x17, 0x48, 0x76, 0xe8, 0x00])
        .some()
        .u32(5)
        .u64(101)
        .u32(9)
        .u32(10)
        .b256(B256::repeat_byte(0x55))
        .u64(T + 2)
        .none()
        .none()
        .none()
        .some()
        .u64(104)
        .some()
        .u32(7)
        .some()
        .u32(8)
        .some()
        .u64(T + 1)
        .some()
        .b256(B256::repeat_byte(0x44))
        .done();
    assert_eq!(encode(&pool_row(key, &pool_record())), expected);
}

pub(super) fn batch_order() -> BatchOrder {
    BatchOrder {
        idx: 3,
        incarnation: 2,
        owner: a(0x0a),
        is_bid: false,
        tick: Tick(34_200_001),
        q: 1,
        placed_tick: Tick(34_200_002),
        placed_amount: w(11),
        open: w(12),
        unclaimed: w(13),
        filled_total: w(28),
        claimed_total: w(15),
        proceeds_base_total: w(16),
        proceeds_quote_total: w(17),
        refunded_base_total: w(18),
        refunded_quote_total: w(19),
        maker_part_total: w(20),
        status: BatchStatus::Settled,
        modifications: 4,
        queue: None,
        crossing: None,
        last_fill: Some(FillRef {
            ordinal: at(104, 7, 3),
            time: T + 1,
            tx: B256::repeat_byte(0x44),
        }),
        created: at(101, 9, 3),
        created_tx: B256::repeat_byte(0x55),
        created_time: T + 2,
        closed: Some((at(105, 6, 0), T + 3)),
    }
}

/// Spec: SCHEMA 3.6 (`batch_orders`' columns in DDL order, `dep` left out: no `created_sub_index`, the index its own
/// column), STATE 6.2
#[test]
fn a_batch_orders_row_is_its_columns() {
    let order = batch_order();
    let key = (MarketId(1), VersionNo(3), a(0xc1), Slot(7));
    let expected = Bytes::new()
        .u32(1)
        .u16(3)
        .addr(a(0xc1))
        .u16(7)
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
        .none()
        .none()
        .u64(101)
        .u32(9)
        .b256(B256::repeat_byte(0x55))
        .u64(T + 2)
        .some()
        .u64(105)
        .some()
        .u32(6)
        .some()
        .u64(T + 3)
        .some()
        .u64(104)
        .some()
        .u32(7)
        .some()
        .u32(3)
        .some()
        .u64(T + 1)
        .some()
        .b256(B256::repeat_byte(0x44))
        .done();
    assert_eq!(encode(&batch_row(key, &order)), expected);
}

/// Spec: STATE 6.2 (`windows`: per market its id, the takes appended, the takes dropped in order, the `before` at the
/// block's start), 8.1
#[test]
fn an_undo_record_with_windows_is_its_bytes() {
    let record = UndoRecord {
        cursor: (104, B256::repeat_byte(0x04), T),
        memory: vec![],
        rows: vec![],
        windows: vec![WindowRecord {
            market_id: 1,
            appended: 2,
            dropped: vec![take(103)],
            before: Some(take(102)),
        }],
    };
    let expected = Bytes::new()
        .u64(104)
        .b256(B256::repeat_byte(0x04))
        .u64(T)
        .count(0)
        .count(0)
        .count(1)
        .u32(1)
        .u32(2)
        .count(1)
        .raw(&take_bytes(103))
        .some()
        .raw(&take_bytes(102))
        .done();
    assert_eq!(record.to_bytes(), expected);
    assert_eq!(UndoRecord::from_bytes(&expected), Ok(record));
}
