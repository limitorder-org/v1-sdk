//! Tests of the batch words against OLO_INDEXING 2's layout, assembled by hand.

use alloy_primitives::U256;

use super::*;

fn one(bit: usize) -> U256 {
    U256::from(1u8) << bit
}

/// OLO_INDEXING 3's mixed-sides slot after its post: an ask (index 0) at tick 34,200,100 of 1,000,000 base wei and a
/// bid (index 1) at 34,190,000 of 2,000,000, both q 0.
fn mixed() -> (U256, U256) {
    let sub0 = U256::from(34_200_100u32) | (U256::from(1_000_000u32) << 31);
    let sub1 = U256::from(34_190_000u32) | (U256::from(2_000_000u32) << 31);
    let word = one(1) | (sub0 << 2) | (sub1 << 63) | one(247);
    let set = one(255) | U256::from(1_000_000u32) | (U256::from(2_000_000u32) << 30);
    (word, set)
}

/// Spec: OI 2 (the main and settlement words); OI 3 ("Mixed sides, worked": post both, sides ask and bid)
#[test]
fn decodes_and_encodes_a_mixed_slot() {
    let (word, set) = mixed();
    let main = MainWord::decode(word, "BatchUpdated").unwrap();
    assert!(main.used);
    assert_eq!(
        main.subs[0],
        SubOrder {
            tick: Tick(34_200_100),
            q: 0,
            open_units: 1_000_000
        }
    );
    assert_eq!(
        main.subs[1],
        SubOrder {
            tick: Tick(34_190_000),
            q: 0,
            open_units: 2_000_000
        }
    );
    assert!(main.subs[2].is_empty() && main.subs[3].is_empty());
    assert_eq!(main.sides, [false, true, false, false]);
    assert_eq!(main.live_mask(), 0b0011);
    assert_eq!(main.encode(), Ok(word));
    let settlement = SettlementWord::decode(set, "BatchUpdated").unwrap();
    assert_eq!(
        settlement,
        SettlementWord {
            used: true,
            bases: [1_000_000, 2_000_000, 0, 0]
        }
    );
    assert_eq!(settlement.encode(), Ok(set));
    assert_eq!(filled_mask(&main, &settlement), 0);
}

/// Spec: OI 2 (a take writes the main word only; filledMask is the live indices with base ≠ open)
#[test]
fn fills_show_in_the_filled_mask() {
    let (word, set) = mixed();
    let mut main = MainWord::decode(word, "E").unwrap();
    main.subs[1].open_units = 1_500_000;
    let settlement = SettlementWord::decode(set, "E").unwrap();
    assert_eq!(filled_mask(&main, &settlement), 0b0010);
    main.subs[1] = SubOrder::default();
    main.sides[1] = false;
    assert_eq!(
        filled_mask(&main, &settlement),
        0,
        "an empty index's left-over base means nothing"
    );
}

/// Spec: EVENTS 3.1.2 (reserved bits of the packed word, W and B are zero; kind ≤ 4)
#[test]
fn reserved_bits_and_kinds() {
    let packed = U256::from(2u8)
        | (U256::from(0b0011u8) << 8)
        | (U256::from(7u8) << 128)
        | (U256::from(3u8) << 144)
        | (U256::from(9u8) << 160);
    let decoded = BatchPacked::decode(packed).unwrap();
    assert_eq!(
        decoded,
        BatchPacked {
            kind: BatchKind::Modify,
            acted: 0b0011,
            slot: Slot(7),
            version: VersionNo(3),
            market_id: MarketId(9)
        }
    );
    for bit in [3usize, 7, 12, 127, 192, 255] {
        let err = BatchPacked::decode(packed | one(bit));
        assert_eq!(
            err,
            Err(DecodeError::ReservedBits {
                event: "BatchUpdated",
                field: "packed"
            }),
            "bit {bit}"
        );
    }
    let kind5 = (packed & !U256::from(7u8)) | U256::from(5u8);
    let fault = FieldFault::BatchKind { kind: 5 };
    assert_eq!(
        BatchPacked::decode(kind5),
        Err(DecodeError::Field {
            event: "BatchUpdated",
            field: "packed",
            fault
        })
    );
    let (word, set) = mixed();
    for bit in [0usize, 250, 255] {
        assert_eq!(
            MainWord::decode(word | one(bit), "E"),
            Err(DecodeError::ReservedBits {
                event: "E",
                field: "word"
            })
        );
    }
    for bit in [120usize, 200, 254] {
        assert_eq!(
            SettlementWord::decode(set | one(bit), "E"),
            Err(DecodeError::ReservedBits {
                event: "E",
                field: "set"
            })
        );
    }
}

/// Spec: OI 2 (field widths: a value wider than its place is refused, never spilled)
#[test]
fn encoding_refuses_wide_fields() {
    let (word, _) = mixed();
    let mut main = MainWord::decode(word, "E").unwrap();
    main.subs[3].q = 26;
    assert_eq!(main.encode(), Err(UnitsError::QAbove25 { q: 26 }));
    main.subs[3] = SubOrder {
        tick: Tick(1 << 26),
        q: 0,
        open_units: 1,
    };
    assert_eq!(
        main.encode(),
        Err(UnitsError::TickTooWide { tick: 1 << 26 })
    );
    let set = SettlementWord {
        used: true,
        bases: [0, 1 << 30, 0, 0],
    };
    assert_eq!(set.encode(), Err(UnitsError::TooManyUnits { q: 0 }));
}

proptest::proptest! {
    /// Spec: OI 2 (every word whose reserved bits are zero decodes to fields that encode it back)
    #[test]
    fn main_words_round_trip(limbs in proptest::array::uniform4(proptest::num::u64::ANY)) {
        let reserved: U256 = one(0) | (U256::from(63u8) << 250);
        let word = U256::from_limbs(limbs) & !reserved;
        let main = MainWord::decode(word, "E").unwrap();
        if main.subs.iter().all(|sub| sub.q <= 25) {
            proptest::prop_assert_eq!(main.encode(), Ok(word));
        }
        let reserved: U256 = (one(135) - U256::from(1u8)) << 120;
        let set = U256::from_limbs(limbs) & !reserved;
        let settlement = SettlementWord::decode(set, "E").unwrap();
        proptest::prop_assert_eq!(settlement.encode(), Ok(set));
    }
}
