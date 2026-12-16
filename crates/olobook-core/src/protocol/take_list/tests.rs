//! Take lists, worked out from OLO_INDEXING 3.1's layout.

use alloy_primitives::{address, hex};

use super::*;

fn entry(pos: u32, tick: u32) -> PoolEntry {
    PoolEntry {
        pos: Pos(pos),
        tick,
    }
}

fn group(mask: u8, ticks: &[u32]) -> BatchGroup {
    BatchGroup {
        maker: address!("00000000000000000000000000000000000000aa"),
        slot: Slot(0x0102),
        mask,
        ticks: ticks.to_vec(),
    }
}

/// Spec: OLO_INDEXING 3.1 (segments `kind u8 | len u16 | bytes`; kind 0 `pos u32 | tick u32`; kind 1 `maker 20 | slot
/// u16 | mask u8 | a tick u32 per bit of mask`, 23 + 4 × popcount(mask) bytes)
#[test]
fn a_pool_run_then_a_batch_group() {
    let list = TakeList::of([
        ListItem::Pool(entry(7, 0xffff_ffff)),
        // 34,200,000 = 0x0209d9c0.
        ListItem::Pool(entry(9, 34_200_000)),
        ListItem::Batch(group(0b0101, &[1, 2])),
    ])
    .unwrap();
    let bytes = list.encode().unwrap();
    let expected = hex!(
        "00 0010 00000007 ffffffff 00000009 0209d9c0"
        "01 001f 00000000000000000000000000000000000000aa 0102 05 00000001 00000002"
    );
    assert_eq!(bytes, expected.to_vec());
    assert_eq!(TakeList::decode(&bytes).unwrap(), list);
    assert_eq!(pool_entry_offsets(&list).unwrap(), vec![3, 11]);
    assert_eq!(list.items().count(), 3);
}

/// Spec: OLO_INDEXING 3.1 (at most 8,191 pool entries a segment; a longer pool list takes several segments)
#[test]
fn a_long_pool_run_takes_two_segments() {
    let list = TakeList::pool((0..8_192).map(|i| entry(i, 1))).unwrap();
    assert_eq!(list.segments.len(), 2);
    let bytes = list.encode().unwrap();
    // 8,191 × 8 = 65,528 = 0xfff8 bytes, then one entry.
    assert_eq!(&bytes[..3], &[0x00, 0xff, 0xf8]);
    let second = 3 + 65_528;
    assert_eq!(&bytes[second..second + 3], &[0x00, 0x00, 0x08]);
    assert_eq!(pool_entry_offsets(&list).unwrap()[8_191], second + 3);
    assert_eq!(TakeList::decode(&bytes).unwrap(), list);
    let too_long = TakeList {
        segments: vec![Segment::Pool((0..8_192).map(|i| entry(i, 1)).collect())],
    };
    assert!(matches!(
        too_long.encode(),
        Err(TakeListError::SegmentTooLong { .. })
    ));
}

/// Spec: OLO_INDEXING 3.1 (BadTakeList: an unknown kind, a segment whose len runs past the list, a kind 0 segment
/// whose length is not a multiple of 8, a batch group with mask 0, mask above 15 or running past its segment)
#[test]
fn every_bad_take_list_is_refused() {
    assert_eq!(
        TakeList::decode(&hex!("02 0000")),
        Err(TakeListError::Kind { at: 0, kind: 2 })
    );
    assert_eq!(
        TakeList::decode(&hex!("00 0008 00000001")),
        Err(TakeListError::SegmentPastEnd { at: 0 })
    );
    assert_eq!(
        TakeList::decode(&hex!("00 00")),
        Err(TakeListError::SegmentPastEnd { at: 0 })
    );
    assert_eq!(
        TakeList::decode(&hex!("00 0004 00000001")),
        Err(TakeListError::PoolLength { at: 0, len: 4 })
    );
    let group0 = hex!("01 0017 00000000000000000000000000000000000000aa 0102 00");
    assert_eq!(
        TakeList::decode(&group0),
        Err(TakeListError::Mask { at: 3, mask: 0 })
    );
    let group16 = hex!("01 0017 00000000000000000000000000000000000000aa 0102 10");
    assert_eq!(
        TakeList::decode(&group16),
        Err(TakeListError::Mask { at: 3, mask: 16 })
    );
    // Mask 3 names two ticks; the segment holds one.
    let short = hex!("01 001b 00000000000000000000000000000000000000aa 0102 03 00000001");
    assert_eq!(
        TakeList::decode(&short),
        Err(TakeListError::GroupPastSegment { at: 3 })
    );
    // A bad segment after a good one is refused too, at its own offset.
    let late = hex!("00 0008 00000001 00000002 05 0000");
    assert_eq!(
        TakeList::decode(&late),
        Err(TakeListError::Kind { at: 11, kind: 5 })
    );
    // The empty list is a list.
    assert_eq!(TakeList::decode(&[]).unwrap(), TakeList::default());
}

/// Spec: OLO_INDEXING 3.1 (a group's ticks: one per bit of mask, in index order)
#[test]
fn a_group_needs_a_tick_per_mask_bit() {
    let list = TakeList::of([ListItem::Batch(group(0b1111, &[1, 2, 3]))]).unwrap();
    assert_eq!(
        list.encode(),
        Err(TakeListError::GroupTicks { mask: 15, ticks: 3 })
    );
}
