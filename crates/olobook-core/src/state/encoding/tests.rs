//! Tests of the canonical encoding (STATE.md 8.1): golden bytes per type, refusal of every non-canonical form, and
//! one encoding per value.

use alloy_primitives::{Address, B256, U256, hex};
use num_bigint::BigUint;
use proptest::prelude::*;

use super::{Decode, Encode, decode, encode};
use crate::protocol::ids::{Ordinal, Pos, Tick};
use crate::state::error::CanonicalError;
use crate::state::types::{Decimal, FillRef, PoolOrder, PoolStatus, SvtReference, VersionCause};

fn bytes(parts: &[&str]) -> Vec<u8> {
    parts
        .iter()
        .flat_map(|part| hex::decode(part).unwrap())
        .collect()
}

/// Spec: STATE 8.1
#[test]
fn primitives_golden() {
    assert_eq!(encode(&true), [1]);
    assert_eq!(encode(&0x0102u16), [1, 2]);
    assert_eq!(encode(&0x0102_0304u32), [1, 2, 3, 4]);
    assert_eq!(encode(&1u64), [0, 0, 0, 0, 0, 0, 0, 1]);
    assert_eq!(encode(&U256::from(1u8)), bytes(&[&"00".repeat(31), "01"]));
    assert_eq!(encode(&Address::repeat_byte(0xaa)), [0xaa; 20]);
    assert_eq!(encode(&None::<u8>), [0]);
    assert_eq!(encode(&Some(5u8)), [1, 5]);
    assert_eq!(encode(&BigUint::ZERO), [0, 0, 0, 0]);
    assert_eq!(encode(&BigUint::from(256u32)), [0, 0, 0, 2, 1, 0]);
    assert_eq!(encode(&(7u8, 0x0102u16)), [7, 1, 2]);
    let ordinal = Ordinal {
        block: 1,
        log_index: 2,
        sub_index: 3,
    };
    assert_eq!(
        encode(&ordinal),
        bytes(&["0000000000000001", "00000002", "00000003"])
    );
    assert_eq!(encode(&VersionCause::Share), [2]);
    assert_eq!(encode(&PoolStatus::Cancelled), [4]);
}

/// Spec: STATE 8.1 (a decoder refuses bytes that are not the encoding of a value)
#[test]
fn non_canonical_bytes_are_refused() {
    assert_eq!(
        decode::<bool>(&[2]),
        Err(CanonicalError::BadBool { at: 0, byte: 2 })
    );
    assert_eq!(
        decode::<Option<u8>>(&[2, 0]),
        Err(CanonicalError::BadOptionTag { at: 0, tag: 2 })
    );
    assert_eq!(
        decode::<BigUint>(&[0, 0, 0, 2, 0, 1]),
        Err(CanonicalError::NonMinimalBigUint { at: 0 })
    );
    assert_eq!(
        decode::<u16>(&[1, 2, 3]),
        Err(CanonicalError::TrailingBytes { at: 2 })
    );
    assert_eq!(
        decode::<u32>(&[1, 2, 3]),
        Err(CanonicalError::UnexpectedEnd { at: 0 })
    );
    assert_eq!(
        decode::<PoolStatus>(&[5]),
        Err(CanonicalError::BadEnumCode {
            at: 0,
            name: "PoolStatus",
            code: 5
        })
    );
    assert_eq!(
        decode::<VersionCause>(&[3]),
        Err(CanonicalError::BadEnumCode {
            at: 0,
            name: "VersionCause",
            code: 3
        })
    );
    assert_eq!(
        decode::<BigUint>(&[0, 0, 0, 3, 1]),
        Err(CanonicalError::UnexpectedEnd { at: 4 })
    );
}

fn sample_record() -> PoolOrder {
    PoolOrder {
        pos: Pos(7),
        incarnation: 2,
        maker: Address::repeat_byte(0xaa),
        owner: Address::repeat_byte(0xbb),
        is_bid: true,
        tick: Tick(26_250_000),
        q: 10,
        placed_tick: Tick(26_000_000),
        placed_amount: U256::from(1u8),
        open: U256::from(2u8),
        unclaimed: U256::from(3u8),
        filled_total: U256::from(4u8),
        claimed_total: U256::from(5u8),
        proceeds_base_total: U256::from(6u8),
        proceeds_quote_total: U256::from(7u8),
        refunded_base_total: U256::from(8u8),
        refunded_quote_total: U256::from(9u8),
        maker_part_total: U256::from(10u8),
        status: PoolStatus::PartiallyFilled,
        modifications: 3,
        queue: Some(Ordinal {
            block: 9,
            log_index: 1,
            sub_index: 0,
        }),
        crossing: Some(true),
        svt: Some(SvtReference {
            best_tick: Tick(26_250_001),
            walk_base: U256::from(11u8),
            walk_quote: Decimal {
                num: BigUint::from(256u32),
                exp: 3,
            },
        }),
        last_fill: Some(FillRef {
            ordinal: Ordinal {
                block: 10,
                log_index: 4,
                sub_index: 2,
            },
            time: 1_700_000_100,
            tx: B256::repeat_byte(0x22),
        }),
        created: Ordinal {
            block: 8,
            log_index: 0,
            sub_index: 1,
        },
        created_tx: B256::repeat_byte(0x11),
        created_time: 1_700_000_000,
        closed: None,
    }
}

fn word(n: u8) -> String {
    format!("{}{n:02x}", "00".repeat(31))
}

/// Spec: STATE 8.1 (a struct is its fields in the order STATE.md 2 declares them); STATE 2 (`PoolOrder`)
#[test]
fn pool_order_golden() {
    let expected = bytes(&[
        "00000007",       // pos
        "00000002",       // incarnation
        &"aa".repeat(20), // maker
        &"bb".repeat(20), // owner
        "01",             // is_bid
        "01908b10",       // tick 26,250,000
        "0a",             // q
        "018cba80",       // placed_tick 26,000,000
        &word(1),         // placed_amount
        &word(2),         // open
        &word(3),         // unclaimed
        &word(4),         // filled_total
        &word(5),         // claimed_total
        &word(6),         // proceeds_base_total
        &word(7),         // proceeds_quote_total
        &word(8),         // refunded_base_total
        &word(9),         // refunded_quote_total
        &word(10),        // maker_part_total
        "01",             // status partially_filled
        "00000003",       // modifications
        "01",
        "0000000000000009",
        "00000001",
        "00000000", // queue
        "01",
        "01", // crossing Some(true)
        "01",
        "01908b11",
        &word(11),
        "00000002",
        "0100",
        "00000003", // svt
        "01",
        "000000000000000a",
        "00000004",
        "00000002",
        "000000006553f164",
        &"22".repeat(32), // last_fill
        "0000000000000008",
        "00000000",
        "00000001",         // created
        &"11".repeat(32),   // created_tx
        "000000006553f100", // created_time
        "00",               // closed
    ]);
    let record = sample_record();
    assert_eq!(encode(&record), expected);
    assert_eq!(decode::<PoolOrder>(&expected), Ok(record));
}

fn u256() -> impl Strategy<Value = U256> {
    proptest::array::uniform4(any::<u64>()).prop_map(U256::from_limbs)
}

fn ordinal() -> impl Strategy<Value = Ordinal> {
    (any::<u64>(), any::<u32>(), any::<u32>()).prop_map(|(block, log_index, sub_index)| Ordinal {
        block,
        log_index,
        sub_index,
    })
}

fn status() -> impl Strategy<Value = PoolStatus> {
    prop_oneof![
        Just(PoolStatus::Open),
        Just(PoolStatus::PartiallyFilled),
        Just(PoolStatus::Filled),
        Just(PoolStatus::Claimed),
        Just(PoolStatus::Cancelled),
    ]
}

fn svt() -> impl Strategy<Value = SvtReference> {
    (
        any::<u32>(),
        u256(),
        proptest::collection::vec(any::<u8>(), 0..40),
        any::<u32>(),
    )
        .prop_map(|(tick, walk_base, num, exp)| SvtReference {
            best_tick: Tick(tick),
            walk_base,
            walk_quote: Decimal {
                num: BigUint::from_bytes_be(&num),
                exp,
            },
        })
}

fn pool_order() -> impl Strategy<Value = PoolOrder> {
    let head = (
        any::<u32>(),
        any::<u32>(),
        any::<[u8; 20]>(),
        any::<[u8; 20]>(),
        any::<bool>(),
        any::<u32>(),
        any::<u8>(),
        any::<u32>(),
    );
    let amounts = proptest::collection::vec(u256(), 10);
    let tail = (
        status(),
        any::<u32>(),
        proptest::option::of(ordinal()),
        proptest::option::of(any::<bool>()),
        proptest::option::of(svt()),
        proptest::option::of((ordinal(), any::<u64>(), any::<[u8; 32]>())),
        (ordinal(), any::<[u8; 32]>(), any::<u64>()),
        proptest::option::of((ordinal(), any::<u64>())),
    );
    (head, amounts, tail).prop_map(|(head, a, tail)| {
        let (pos, incarnation, maker, owner, is_bid, tick, q, placed_tick) = head;
        let (status, modifications, queue, crossing, svt, last_fill, created, closed) = tail;
        PoolOrder {
            pos: Pos(pos),
            incarnation,
            maker: Address::from(maker),
            owner: Address::from(owner),
            is_bid,
            tick: Tick(tick),
            q,
            placed_tick: Tick(placed_tick),
            placed_amount: a[0],
            open: a[1],
            unclaimed: a[2],
            filled_total: a[3],
            claimed_total: a[4],
            proceeds_base_total: a[5],
            proceeds_quote_total: a[6],
            refunded_base_total: a[7],
            refunded_quote_total: a[8],
            maker_part_total: a[9],
            status,
            modifications,
            queue,
            crossing,
            svt,
            last_fill: last_fill.map(|(ordinal, time, tx)| FillRef {
                ordinal,
                time,
                tx: B256::from(tx),
            }),
            created: created.0,
            created_tx: B256::from(created.1),
            created_time: created.2,
            closed,
        }
    })
}

proptest! {
    /// Spec: STATE 8.1 (every value has exactly one encoding: it decodes back to itself)
    #[test]
    fn pool_order_round_trips(record in pool_order()) {
        let encoded = encode(&record);
        prop_assert_eq!(decode::<PoolOrder>(&encoded), Ok(record));
    }

    /// Spec: STATE 8.1 (bytes that decode are the one encoding of their value; others are an error, never a panic)
    #[test]
    fn any_bytes_decode_to_their_own_encoding_or_err(raw in proptest::collection::vec(any::<u8>(), 0..700)) {
        if let Ok(record) = decode::<PoolOrder>(&raw) {
            prop_assert_eq!(encode(&record), raw.clone());
        }
        if let Ok(number) = decode::<BigUint>(&raw) {
            prop_assert_eq!(encode(&number), raw.clone());
        }
        if let Ok(value) = decode::<Option<(bool, U256)>>(&raw) {
            prop_assert_eq!(encode(&value), raw);
        }
    }

    /// Spec: STATE 8.1 (`BigUint`: no leading zero byte, 0 is length 0)
    #[test]
    fn big_uint_round_trips(digits in proptest::collection::vec(any::<u8>(), 0..64)) {
        let number = BigUint::from_bytes_be(&digits);
        let encoded = encode(&number);
        prop_assert_eq!(decode::<BigUint>(&encoded), Ok(number));
    }
}

/// Spec: STATE 8.1 (tuples: each element in order)
#[test]
fn tuples_decode_in_order() {
    let value = (Tick(3), Pos(4), 5u8);
    let encoded = encode(&value);
    assert_eq!(encoded, [0, 0, 0, 3, 0, 0, 0, 4, 5]);
    let mut input = super::Reader::new(&encoded);
    assert_eq!(<(Tick, Pos, u8)>::decode_from(&mut input), Ok(value));
    let mut out = Vec::new();
    FillRef {
        ordinal: Ordinal {
            block: 0,
            log_index: 0,
            sub_index: 0,
        },
        time: 0,
        tx: B256::ZERO,
    }
    .encode_to(&mut out);
    assert_eq!(out.len(), 16 + 8 + 32);
}
