//! The params words against OLO_INDEXING's own example words (1.1, 1.4, 3's mixed sides table).

use alloy_primitives::{U256, uint};

use super::*;

const C1: U256 = uint!(0x000000010001000c8000000000000000000000003d0900010000000200000001_U256);
const K1: U256 = uint!(0x00000001000000000000000000000000000000003d0900010000000200000001_U256);
const C3: U256 = uint!(0x000000010003004b04e2000000000000000000003d0900010000000200000001_U256);

fn tag(maker_bps: u32, fee_ppm: u32, version: u16) -> Tag {
    Tag {
        maker_bps,
        fee_ppm,
        version: VersionNo(version),
    }
}

/// Spec: OLO_INDEXING 1.1 (market 1 at 200 ppm, share 0, version 1: C and K as given; version 3 after a fee of 1,200
/// ppm and a share of 5,000 bps; the tag makerBps | feePpm << 14 | version << 34 is C's bits 174-223)
#[test]
fn a_versions_c_is_its_key_and_its_tag() {
    assert_eq!(Tag::of_config(C1), tag(0, 200, 1));
    assert_eq!(Tag::of_config(C3), tag(5_000, 1_200, 3));
    assert_eq!(config_of(K1, tag(0, 200, 1)).unwrap(), C1);
    assert_eq!(config_of(C1, tag(5_000, 1_200, 3)).unwrap(), C3);
    assert_eq!(Tag::of_config(K1), Tag::default());
    assert!(Tag::of_config(K1).is_none());
}

/// Spec: OLO_INDEXING 1.4 (position 7 of version 1 of market 1 is 0x0001000c8...07, of its version 3
/// 0x0003004b04e2...07: `pos | tag << 206`)
#[test]
fn an_order_id_is_its_position_and_its_versions_tag() {
    let v1 = uint!(0x0001000c80000000000000000000000000000000000000000000000000000007_U256);
    let v3 = uint!(0x0003004b04e20000000000000000000000000000000000000000000000000007_U256);
    assert_eq!(order_id(Pos(7), Tag::of_config(C1)).unwrap(), v1);
    assert_eq!(order_id(Pos(7), Tag::of_config(C3)).unwrap(), v3);
    assert_eq!(Tag::carried_by(v3), tag(5_000, 1_200, 3));
    // cancel and claim take the order id with the flags at 32-39.
    let p = SettleParams {
        pos: Pos(7),
        flags: 0x02,
        tag: tag(5_000, 1_200, 3),
    };
    assert_eq!(p.encode().unwrap(), v3 | U256::from(0x02u64 << 32));
    assert_eq!(SettleParams::decode(p.encode().unwrap()).unwrap(), p);
}

/// Slot 7's two orders of OLO_INDEXING 3's mixed sides table: an ask at 34,200,100 and a bid at 34,190,000.
const ASK_TICK: Tick = Tick(34_200_100);
const BID_TICK: Tick = Tick(34_190_000);

/// Spec: OLO_INDEXING 3 (mixed sides, worked: "post both" p 0x020000000000000826cac209da2400000070, amountWords[0]
/// 0x1e848000000000000000000000000f4240 for an ask of 1,000,000 and a bid of 2,000,000)
#[test]
fn a_post_of_an_ask_and_a_bid() {
    let post = BatchParams {
        kind: BatchKind::Post,
        slot: Slot(7),
        flags: 0,
        mask: 0,
        ticks: [ASK_TICK, BID_TICK, Tick(0), Tick(0)],
        sides: [false, true, false, false],
        tag: Tag::default(),
    };
    let p = uint!(0x020000000000000826cac209da2400000070_U256);
    assert_eq!(post.encode().unwrap(), p);
    assert_eq!(BatchParams::decode(p).unwrap(), post);
    let words = amount_words([
        U256::from(1_000_000u64),
        U256::from(2_000_000u64),
        U256::ZERO,
        U256::ZERO,
    ])
    .unwrap();
    assert_eq!(
        words,
        [uint!(0x1e848000000000000000000000000f4240_U256), U256::ZERO]
    );
}

/// Spec: OLO_INDEXING 3 (mixed sides, worked: "modify order 1 to 3,000,000, s_1 = 1" p
/// 0x020000000000000826cac000000020000072 and "the same modify with s_1 = 0" 0x0000...20000072, amountWords[0]
/// 0x2dc6c00000000000000000000000000000; every kind but a post sends p | tag << 206)
#[test]
fn a_modify_names_its_mask_and_each_orders_side() {
    let keep = BatchParams {
        kind: BatchKind::Modify,
        slot: Slot(7),
        flags: 0,
        mask: 0b0010,
        ticks: [Tick(0), BID_TICK, Tick(0), Tick(0)],
        sides: [false, true, false, false],
        tag: Tag::default(),
    };
    assert_eq!(
        keep.encode().unwrap(),
        uint!(0x020000000000000826cac000000020000072_U256)
    );
    let flip = BatchParams {
        sides: [false; 4],
        ..keep
    };
    assert_eq!(
        flip.encode().unwrap(),
        uint!(0x000000000000000826cac000000020000072_U256)
    );
    let words =
        amount_words([U256::ZERO, U256::from(3_000_000u64), U256::ZERO, U256::ZERO]).unwrap();
    assert_eq!(words[0], uint!(0x2dc6c00000000000000000000000000000_U256));
    assert_eq!(amounts_of(words).unwrap()[1], U256::from(3_000_000u64));
    // With the slot's version's tag in bits 206-255.
    let tagged = BatchParams {
        tag: Tag::of_config(C3),
        ..keep
    };
    let word = tagged.encode().unwrap();
    assert_eq!(
        word,
        keep.encode().unwrap() | Tag::of_config(C3).carried().unwrap()
    );
    assert_eq!(BatchParams::decode(word).unwrap(), tagged);
}

/// Spec: OLO_INDEXING 3 (mixed sides, worked: a post 0x0209b2b000000078 with bit 3 set, read as a slot-wide side, is
/// kind 8: BadBatch; kinds 5-15 name no operation)
#[test]
fn a_slot_wide_side_bit_is_no_batch_kind() {
    assert_eq!(
        BatchParams::decode(uint!(0x0209b2b000000078_U256)),
        Err(ParamsError::BatchKind(8))
    );
    assert_eq!(
        BatchParams::decode(U256::from(5u8)),
        Err(ParamsError::BatchKind(5))
    );
}

/// Spec: OLO_INDEXING 3 (place: isBid 0 | tick 1-26 | amount 27-138 | pos 139-170 | flags 171-178, no tag; takeThenRest
/// 179-205 not read; manageBatchSubs 140-205 not read and amount words' 224-255 not read: a strict reader refuses a
/// set bit there)
#[test]
fn a_bit_outside_every_field_is_refused() {
    let place = PlaceParams {
        is_bid: true,
        tick: Tick(34_200_000),
        amount: U256::from(1_000_000u64),
        pos: Pos(9),
        flags: 0x12,
    };
    let word = place.encode().unwrap();
    assert_eq!(PlaceParams::decode(word).unwrap(), place);
    let unread = |bit: usize| word | (U256::from(1u8) << bit);
    assert_eq!(
        PlaceParams::decode(unread(179)),
        Err(ParamsError::Unread { entry: "place" })
    );
    assert_eq!(
        PlaceParams::decode(unread(206)),
        Err(ParamsError::Unread { entry: "place" })
    );
    let rest = RestParams {
        buy_base: true,
        amount: U256::from(5u8),
        mode: 0x71,
        limit_tick: Tick(34_200_000),
        pos: Pos(3),
        tag: Tag::of_config(C1),
    };
    let word = rest.encode().unwrap();
    assert_eq!(RestParams::decode(word).unwrap(), rest);
    assert!(RestParams::decode(word | (U256::from(1u8) << 190)).is_err());
    let batch = BatchParams::decode(uint!(0x020000000000000826cac209da2400000070_U256)).unwrap();
    assert!(BatchParams::decode(batch.encode().unwrap() | (U256::from(1u8) << 140)).is_err());
    assert!(amounts_of([U256::from(1u8) << 224, U256::ZERO]).is_err());
}

/// Spec: OLO_INDEXING 3 (amount 112 bits, tick 26 bits, maxLeft 77 bits); 1.2 (an amount below 2^112)
#[test]
fn a_field_past_its_width_is_refused() {
    let place = PlaceParams {
        is_bid: false,
        tick: Tick(1 << 26),
        amount: U256::ZERO,
        pos: Pos(0),
        flags: 0,
    };
    assert_eq!(
        place.encode(),
        Err(ParamsError::Width {
            field: "tick",
            bits: 26
        })
    );
    let take = TakeParams {
        buy_base: true,
        amount: U256::from(1u8) << 112,
        mode: mode::FOK,
        max_left: U256::ZERO,
        router: 0,
        tag: Tag::default(),
    };
    assert_eq!(
        take.encode(),
        Err(ParamsError::Width {
            field: "amount",
            bits: 112
        })
    );
    let take = TakeParams {
        amount: (U256::from(1u8) << 112) - U256::from(1u8),
        max_left: U256::from(1u8) << 77,
        ..take
    };
    assert_eq!(
        take.encode(),
        Err(ParamsError::Width {
            field: "maxLeft",
            bits: 77
        })
    );
    let tag = Tag {
        maker_bps: 1 << 14,
        ..Tag::default()
    };
    assert_eq!(
        tag.bits(),
        Err(ParamsError::Width {
            field: "makerBps",
            bits: 14
        })
    );
}

/// Spec: OLO_ROUTER Interface (a hop's take word: bits 198-205 the router's, FROM_PAYER 198, TO_RECIPIENT 199, FLIPS
/// 200; the router writes the tag); OLO_INDEXING 3 (take: 198-205 not read by the book)
#[test]
fn a_hops_take_word_carries_the_routers_bits() {
    let hop = TakeParams {
        buy_base: false,
        amount: U256::ZERO,
        mode: mode::QUOTE,
        max_left: U256::ZERO,
        router: hop::FROM_PAYER | hop::FLIPS,
        tag: Tag::default(),
    };
    let word = hop.encode().unwrap();
    assert_eq!(
        word,
        (U256::from(0x02u8) << 113) | (U256::from(1u8) << 198) | (U256::from(1u8) << 200)
    );
    assert_eq!(TakeParams::decode(word).unwrap(), hop);
}
