//! Tests of the fills parser (EVENTS.md 3.1.4; OLO_INDEXING 4.4), with fills assembled byte by byte.

use alloy_primitives::{Address, U256};

use super::*;

fn segment(kind: u8, body: &[u8]) -> Vec<u8> {
    let len = u32::try_from(body.len()).unwrap().to_be_bytes();
    [&[kind, len[1], len[2], len[3]][..], body].concat()
}

fn pool(pos: u32, q: u8, units: u32) -> Vec<u8> {
    [
        pos.to_be_bytes().to_vec(),
        vec![q],
        units.to_be_bytes().to_vec(),
    ]
    .concat()
}

fn group(maker: u8, slot: u16, records: &[(u8, u8, u32)]) -> Vec<u8> {
    let mut bytes = [
        vec![maker; 20],
        slot.to_be_bytes().to_vec(),
        vec![u8::try_from(records.len()).unwrap()],
    ]
    .concat();
    for (index, q, units) in records {
        bytes.extend([*index, *q]);
        bytes.extend(units.to_be_bytes());
    }
    bytes
}

fn count(n: usize) -> U256 {
    U256::from(n)
}

/// Spec: EVENTS 3.1.4 (segments of pool records and batch groups, in list order)
#[test]
fn parses_pool_and_batch_records() {
    let fills = [
        segment(0, &[pool(7, 10, 3), pool(8, 0, 1)].concat()),
        segment(
            1,
            &[
                group(0xaa, 2, &[(0, 4, 5), (3, 4, 6)]),
                group(0xbb, 9, &[(1, 0, 1)]),
            ]
            .concat(),
        ),
        segment(0, &pool(1, 25, 2)),
    ]
    .concat();
    let records = parse_fills(&fills, count(6)).unwrap();
    let maker = |byte| Address::repeat_byte(byte);
    assert_eq!(
        records,
        vec![
            FillRecord::Pool {
                pos: Pos(7),
                q: 10,
                units: 3
            },
            FillRecord::Pool {
                pos: Pos(8),
                q: 0,
                units: 1
            },
            FillRecord::Batch {
                maker: maker(0xaa),
                slot: Slot(2),
                index: 0,
                q: 4,
                units: 5
            },
            FillRecord::Batch {
                maker: maker(0xaa),
                slot: Slot(2),
                index: 3,
                q: 4,
                units: 6
            },
            FillRecord::Batch {
                maker: maker(0xbb),
                slot: Slot(9),
                index: 1,
                q: 0,
                units: 1
            },
            FillRecord::Pool {
                pos: Pos(1),
                q: 25,
                units: 2
            },
        ]
    );
}

/// Spec: EVENTS 3.1.4 (a segment with len 0 is a decode error, of either kind, wherever it is)
#[test]
fn empty_segments_are_refused() {
    assert_eq!(
        parse_fills(&segment(0, &[]), count(1)),
        Err(FillsError::EmptySegment { at: 0 })
    );
    assert_eq!(
        parse_fills(&segment(1, &[]), count(1)),
        Err(FillsError::EmptySegment { at: 0 })
    );
    let after = [segment(0, &pool(7, 0, 1)), segment(1, &[])].concat();
    assert_eq!(
        parse_fills(&after, count(1)),
        Err(FillsError::EmptySegment { at: 13 })
    );
}

/// Spec: EVENTS 3.1.4; OI 4.3 (a take that fills nothing logs nothing: `count` 0 is a decode error, even with no
/// bytes)
#[test]
fn a_take_of_no_record_is_refused() {
    assert_eq!(parse_fills(&[], count(0)), Err(FillsError::NoRecords));
    assert_eq!(
        parse_fills(&segment(0, &pool(7, 0, 1)), count(0)),
        Err(FillsError::NoRecords)
    );
}

/// Spec: EVENTS 3.1.4 (decode errors)
#[test]
fn decode_errors() {
    let one = segment(0, &pool(7, 0, 1));
    assert_eq!(
        parse_fills(&one, count(2)),
        Err(FillsError::CountMismatch {
            count: count(2),
            records: 1
        })
    );
    assert_eq!(
        parse_fills(&[0, 0], count(1)),
        Err(FillsError::HeaderPastEnd { at: 0 })
    );
    assert_eq!(
        parse_fills(&segment(2, &[0]), count(1)),
        Err(FillsError::UnknownKind { at: 0, kind: 2 })
    );
    let mut past = one.clone();
    past.pop();
    assert_eq!(
        parse_fills(&past, count(1)),
        Err(FillsError::SegmentPastEnd { at: 0 })
    );
    let ten = segment(0, &[pool(7, 0, 1), vec![0]].concat());
    assert_eq!(
        parse_fills(&ten, count(1)),
        Err(FillsError::PoolLength { at: 0, len: 10 })
    );
    assert_eq!(
        parse_fills(&segment(0, &pool(7, 0, 0)), count(1)),
        Err(FillsError::ZeroUnits { at: 4 })
    );
    assert_eq!(
        parse_fills(&segment(0, &pool(7, 26, 1)), count(1)),
        Err(FillsError::QAbove25 { at: 4, q: 26 })
    );
    assert_eq!(
        parse_fills(&segment(1, &group(1, 1, &[])), count(1)),
        Err(FillsError::EmptyGroup { at: 4 })
    );
    let index4 = segment(1, &group(1, 1, &[(4, 0, 1)]));
    assert_eq!(
        parse_fills(&index4, count(1)),
        Err(FillsError::IndexAbove3 { at: 27, index: 4 })
    );
    let mut cut_group = group(1, 1, &[(0, 0, 1), (1, 0, 1)]);
    cut_group.truncate(cut_group.len() - 2);
    let wrapped = [segment(1, &cut_group), segment(0, &pool(1, 0, 1))].concat();
    assert_eq!(
        parse_fills(&wrapped, count(3)),
        Err(FillsError::GroupPastSegment { at: 4 })
    );
}

proptest::proptest! {
    /// Spec: EVENTS 1.5 (any bytes: a decode error, never a panic)
    #[test]
    fn any_bytes_parse_or_err(bytes in proptest::collection::vec(proptest::num::u8::ANY, 0..120), n in 0usize..20) {
        if let Ok(records) = parse_fills(&bytes, count(n)) {
            proptest::prop_assert_eq!(records.len(), n);
        }
    }
}
