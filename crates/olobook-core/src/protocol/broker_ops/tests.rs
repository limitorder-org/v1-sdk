//! Bulk streams, worked out from IBROKER's `runBulk` layout.

use alloy_primitives::{U256, uint};

use super::*;
use crate::protocol::batch_word::BatchKind;
use crate::protocol::ids::{Pos, Slot, Tick, VersionNo};
use crate::protocol::params::Tag;
use crate::protocol::take_list::PoolEntry;

const K: U256 = uint!(0x00000001000000000000000000000000000000003d0900010000000200000001_U256);

fn place(pos: u32) -> MarketOp {
    MarketOp::Place {
        k: K,
        p: PlaceParams {
            is_bid: false,
            tick: Tick(34_200_000),
            amount: U256::from(1_000_000u64),
            pos: Pos(pos),
            flags: 0x04,
        },
    }
}

/// Spec: IBROKER runBulk (a header byte: OpKind in bits 0-6, SAME_KEY bit 7 when the key is the operation before's;
/// K 32 bytes unless SAME_KEY; the params word; "a place is 65 bytes, 33 on the key before")
#[test]
fn two_places_on_one_key() {
    let ops = vec![place(1), place(2)];
    let bytes = encode_bulk(&ops).unwrap();
    assert_eq!(bytes.len(), 65 + 33);
    assert_eq!(bytes[0], 0x00);
    assert_eq!(&bytes[1..33], &K.to_be_bytes::<32>());
    assert_eq!(
        &bytes[33..65],
        &ops[0].params().unwrap().to_be_bytes::<32>()
    );
    assert_eq!(bytes[65], 0x80);
    assert_eq!(
        &bytes[66..98],
        &ops[1].params().unwrap().to_be_bytes::<32>()
    );
    assert_eq!(decode_bulk(&bytes).unwrap(), ops);
    // A repeated key sent in full reads the same.
    let mut full = bytes[..65].to_vec();
    full.push(0x00);
    full.extend_from_slice(&K.to_be_bytes::<32>());
    full.extend_from_slice(&bytes[66..]);
    assert_eq!(decode_bulk(&full).unwrap(), ops);
}

/// Spec: IBROKER runBulk (a Batch's two amount words after its params; a Take's list as a 3-byte length and its bytes;
/// OpKind Take 4, Batch 6)
#[test]
fn a_take_and_a_batch() {
    let tag = Tag {
        maker_bps: 0,
        fee_ppm: 200,
        version: VersionNo(1),
    };
    let take = MarketOp::Take {
        k: K,
        list: TakeList::pool([PoolEntry {
            pos: Pos(7),
            tick: u32::MAX,
        }])
        .unwrap(),
        p: TakeParams {
            buy_base: true,
            amount: U256::from(5u8),
            mode: 0x04,
            max_left: U256::ZERO,
            router: 0,
            tag,
        },
    };
    let batch = MarketOp::Batch {
        k: K,
        p: BatchParams {
            kind: BatchKind::Cancel,
            slot: Slot(3),
            flags: 0,
            mask: 0b0001,
            ticks: [Tick(0); 4],
            sides: [false; 4],
            tag,
        },
        amounts: [U256::ZERO; 4],
    };
    let ops = vec![take, batch];
    let bytes = encode_bulk(&ops).unwrap();
    // Take: 1 + 32 + 32 + 3 + 11 (one 8-byte pool entry in a 3-byte segment); Batch: 1 + 32 + 64.
    assert_eq!(bytes.len(), 79 + 97);
    assert_eq!(&bytes[65..68], &[0, 0, 11]);
    assert_eq!(bytes[79], 0x86);
    assert_eq!(decode_bulk(&bytes).unwrap(), ops);
}

/// Spec: IBROKER (BadOps: a header byte of no kind, a first operation that names no key, an operation cut short;
/// EmptyBulk; BulkTooLarge above 64 operations)
#[test]
fn what_no_bulk_holds_is_refused() {
    let one = encode_bulk(&[place(1)]).unwrap();
    let mut seven = one.clone();
    seven[0] = 7;
    assert_eq!(decode_bulk(&seven), Err(BulkError::Kind { at: 0, kind: 7 }));
    let mut first_same = vec![0x80];
    first_same.extend_from_slice(&one[33..]);
    assert_eq!(decode_bulk(&first_same), Err(BulkError::FirstSameKey));
    assert_eq!(decode_bulk(&one[..64]), Err(BulkError::Truncated { at: 0 }));
    assert_eq!(decode_bulk(&[]), Err(BulkError::Empty));
    assert_eq!(encode_bulk(&[]), Err(BulkError::Empty));
    let many: Vec<_> = (0..65).map(place).collect();
    assert_eq!(encode_bulk(&many), Err(BulkError::TooLarge { ops: 65 }));
    assert!(encode_bulk(&many[..64]).is_ok());
    // A params word with a bit outside its fields.
    let mut loose = one;
    loose[33] = 0xff;
    assert!(matches!(
        decode_bulk(&loose),
        Err(BulkError::Params { op: 0, .. })
    ));
}
