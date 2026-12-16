//! Tests of the strict ABI reader (EVENTS.md 1.5): each check refuses what it must and nothing else.

use alloy_primitives::{Address, B256, U256};

use super::*;
use crate::protocol::events::RawLog;

fn log(topics: usize, data: Vec<u8>) -> RawLog {
    RawLog {
        address: Address::ZERO,
        topics: vec![B256::ZERO; topics],
        data,
        log_index: 0,
        tx_hash: B256::ZERO,
        tx_index: 0,
    }
}

fn word(value: U256) -> Vec<u8> {
    value.to_be_bytes::<32>().to_vec()
}

/// Spec: EVENTS 1.1
#[test]
fn bits_reads_inclusive_ranges_from_the_least_significant_bit() {
    let word = U256::from(0b1011_0110u32);
    assert_eq!(bits(word, 0, 3), U256::from(0b110u32));
    assert_eq!(bits(word, 4, 4), U256::from(0b1011u32));
    assert_eq!(bits(U256::MAX, 250, 6), U256::from(63u32));
    assert_eq!(bits(U256::MAX, 0, 256), U256::MAX);
    assert_eq!(bits(U256::MAX, 255, 8), U256::from(1u32));
    assert_eq!(bits_u64(U256::MAX, 64, 64), u64::MAX);
}

/// Spec: EVENTS 1.5 (check 3: an address's top 12 bytes are zero)
#[test]
fn an_address_word_needs_zero_high_bytes() {
    let mut word = B256::ZERO;
    word.0[31] = 7;
    assert_eq!(address(word, "E", "a"), Ok(Address::with_last_byte(7)));
    word.0[11] = 1;
    assert_eq!(
        address(word, "E", "a"),
        Err(DecodeError::AddressHighBits {
            event: "E",
            field: "a"
        })
    );
}

/// Spec: EVENTS 1.5 (checks 1 and 2: the topic count and the static data length)
#[test]
fn fixed_shapes() {
    assert!(Fields::fixed(&log(2, vec![0; 64]), "E", 2, 2).is_ok());
    assert_eq!(
        Fields::fixed(&log(3, vec![0; 64]), "E", 2, 2).err(),
        Some(DecodeError::TopicCount {
            event: "E",
            expected: 2,
            got: 3
        })
    );
    assert_eq!(
        Fields::fixed(&log(2, vec![0; 63]), "E", 2, 2).err(),
        Some(DecodeError::DataLength {
            event: "E",
            expected: 64,
            got: 63
        })
    );
}

/// Spec: EVENTS 1.5 (check 3: a uintN fits in N bits; a bool is 0 or 1)
#[test]
fn uints_and_bools() {
    let data = [
        word(U256::from(0xff_ffffu32)),
        word(U256::from(0x100_0000u32)),
        word(U256::from(2u8)),
    ]
    .concat();
    let l = log(1, data);
    let f = Fields::fixed(&l, "E", 1, 3).unwrap();
    assert_eq!(f.uint(0, 24, "a"), Ok(U256::from(0xff_ffffu32)));
    assert_eq!(
        f.uint(1, 24, "b"),
        Err(DecodeError::UintOverflow {
            event: "E",
            field: "b",
            bits: 24
        })
    );
    assert_eq!(
        f.bool(2, "c"),
        Err(DecodeError::Bool {
            event: "E",
            field: "c"
        })
    );
    let flags = log(1, [word(U256::ZERO), word(U256::from(1u8))].concat());
    let f = Fields::fixed(&flags, "E", 1, 2).unwrap();
    assert_eq!((f.bool(0, "x"), f.bool(1, "y")), (Ok(false), Ok(true)));
}

/// The canonical encoding of a head of `head` words, the last the offset, then `value`.
fn bytes_data(head: usize, value: &[u8]) -> Vec<u8> {
    let mut data = vec![0u8; 32 * (head - 1)];
    data.extend(word(U256::from(32 * head)));
    data.extend(word(U256::from(value.len())));
    data.extend_from_slice(value);
    data.resize(32 * (head + 1) + value.len().div_ceil(32) * 32, 0);
    data
}

/// Spec: EVENTS 1.5 (check 2: the canonical encoding of `bytes`)
#[test]
fn canonical_bytes() {
    for len in [0usize, 1, 31, 32, 33, 70] {
        let value: Vec<u8> = (1..=len)
            .map(|i| u8::try_from(i % 251).unwrap() + 1)
            .collect();
        let l = log(2, bytes_data(5, &value));
        let (_, got) = Fields::with_bytes(&l, "E", 2, 5, "b").unwrap();
        assert_eq!(got, &value[..]);
    }
    let fault = |fault| {
        Some(DecodeError::BytesEncoding {
            event: "E",
            field: "b",
            fault,
        })
    };

    let mut moved = bytes_data(1, &[7]);
    moved[31] = 0x40;
    let got = Fields::with_bytes(&log(2, moved), "E", 2, 1, "b").err();
    assert_eq!(
        got,
        fault(BytesFault::Offset {
            offset: U256::from(0x40u8),
            expected: 32
        })
    );

    let mut long = bytes_data(1, &[7]);
    long.extend([0u8; 32]);
    let got = Fields::with_bytes(&log(2, long), "E", 2, 1, "b").err();
    assert_eq!(
        got,
        fault(BytesFault::Length {
            len: U256::from(1u8),
            expected: 96,
            got: 128
        })
    );

    let mut dirty = bytes_data(1, &[7]);
    dirty[95] = 1;
    assert_eq!(
        Fields::with_bytes(&log(2, dirty), "E", 2, 1, "b").err(),
        fault(BytesFault::Padding)
    );

    let mut huge = bytes_data(1, &[]);
    huge[32] = 0xff;
    assert!(matches!(
        Fields::with_bytes(&log(2, huge), "E", 2, 1, "b").err(),
        Some(DecodeError::BytesEncoding {
            fault: BytesFault::Length { .. },
            ..
        })
    ));
}

proptest::proptest! {
    /// Spec: EVENTS 1.5 (any data: a decode error, never a panic)
    #[test]
    fn any_data_reads_or_errs(data in proptest::collection::vec(proptest::num::u8::ANY, 0..200), head in 0usize..6) {
        let l = log(2, data);
        if let Ok((_, value)) = Fields::with_bytes(&l, "E", 2, head, "b") {
            proptest::prop_assert!(value.len() <= l.data.len());
        }
    }
}
