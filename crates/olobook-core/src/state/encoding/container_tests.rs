//! Tests of the canonical encoding (STATE.md 8.1) of strings, sequences, maps and arrays, and of the state's other
//! records (STATE.md 2), with bytes assembled by hand.

use alloy_primitives::{Address, U256, hex};
use std::collections::{BTreeMap, VecDeque};

use super::{decode, encode};
use crate::protocol::ids::{MarketId, Ordinal, Slot, Tick, VersionNo};
use crate::state::error::CanonicalError;
use crate::state::types::{
    BatchOrder, BatchSlot, BatchStatus, Delegate, Inflow, PairDefaults, TakeWindow, Token,
    WindowTake,
};

/// Spec: STATE 8.1 (`String`: u32 length then UTF-8; `Vec`: u32 count then each; `BTreeMap`: u32 count then each
/// pair in ascending key order; an array as a `Vec`)
#[test]
fn containers_golden() {
    assert_eq!(
        encode(&"ok".to_owned()),
        hex::decode("000000026f6b").unwrap()
    );
    assert_eq!(
        encode(&vec![1u16, 2]),
        hex::decode("0000000200010002").unwrap()
    );
    let map = BTreeMap::from([(2u8, true), (1u8, false)]);
    assert_eq!(encode(&map), hex::decode("0000000201000201").unwrap());
    assert_eq!(encode(&[7u8; 4]), hex::decode("0000000407070707").unwrap());
    assert_eq!(
        encode(&VecDeque::from([5u32])),
        hex::decode("0000000100000005").unwrap()
    );
}

/// Spec: STATE 8.1 (refused: a string that is not UTF-8, map keys that do not strictly ascend, an array whose count is
/// not its length)
#[test]
fn non_canonical_containers_are_refused() {
    assert_eq!(
        decode::<String>(&hex::decode("00000001ff").unwrap()),
        Err(CanonicalError::InvalidUtf8 { at: 0 })
    );
    let descending = hex::decode("0000000202000101").unwrap();
    assert_eq!(
        decode::<BTreeMap<u8, bool>>(&descending),
        Err(CanonicalError::KeysNotAscending { at: 6 })
    );
    let repeated = hex::decode("0000000201000100").unwrap();
    assert_eq!(
        decode::<BTreeMap<u8, bool>>(&repeated),
        Err(CanonicalError::KeysNotAscending { at: 6 })
    );
    assert_eq!(
        decode::<[u8; 4]>(&hex::decode("00000003070707").unwrap()),
        Err(CanonicalError::ArrayLength {
            at: 0,
            expected: 4,
            found: 3
        })
    );
}

/// Spec: STATE 8.1, 2 (`PairDefaults`: floor u32, floor_set bool, share u32, share_set bool)
#[test]
fn pair_defaults_golden() {
    let defaults = PairDefaults {
        floor_ppm: 777,
        floor_set: true,
        maker_bps: 4_321,
        share_set: false,
    };
    assert_eq!(
        encode(&defaults),
        hex::decode("0000030901000010e100").unwrap()
    );
}

fn ordinal(block: u64) -> Ordinal {
    Ordinal {
        block,
        log_index: 2,
        sub_index: 1,
    }
}

fn batch_order() -> BatchOrder {
    BatchOrder {
        idx: 1,
        incarnation: 2,
        owner: Address::repeat_byte(0x11),
        is_bid: true,
        tick: Tick(34_200_000),
        q: 3,
        placed_tick: Tick(34_100_000),
        placed_amount: U256::from(9_000u32),
        open: U256::from(4_000u32),
        unclaimed: U256::from(1_000u32),
        filled_total: U256::from(5_000u32),
        claimed_total: U256::from(4_000u32),
        proceeds_base_total: U256::from(4_000u32),
        proceeds_quote_total: U256::ZERO,
        refunded_base_total: U256::ZERO,
        refunded_quote_total: U256::from(7u8),
        maker_part_total: U256::from(3u8),
        status: BatchStatus::PartiallyFilled,
        modifications: 1,
        queue: Some(ordinal(9)),
        crossing: Some(true),
        last_fill: None,
        created: ordinal(8),
        created_tx: alloy_primitives::B256::repeat_byte(0x33),
        created_time: 1_700_000_000,
        closed: None,
    }
}

/// Spec: STATE 8.1, 2 (each record decodes to itself: `BatchSlot` with its four-element `orders`, `Token`, `Delegate`
/// with its maps, `TakeWindow`)
#[test]
fn records_round_trip() {
    let slot = BatchSlot {
        maker: Address::repeat_byte(0x22),
        slot: Slot(5),
        word: U256::from(2u8),
        set: U256::from(1u8) << 255,
        update_count: 3,
        orders: [None, Some(batch_order()), None, None],
    };
    assert_eq!(decode::<BatchSlot>(&encode(&slot)), Ok(slot));
    let token = Token {
        address: Address::repeat_byte(0x44),
        symbol: Some("USDC".to_owned()),
        name: None,
        decimals: Some(6),
        registered_block: 100,
        metadata_block: 120,
    };
    assert_eq!(decode::<Token>(&encode(&token)), Ok(token));
    let delegate = Delegate {
        generation: 4,
        expiry: 1_800_000_000,
        actions: 0b101,
        all_markets: false,
        retired: false,
        market_permissions: BTreeMap::from([(MarketId(1), true), (MarketId(3), false)]),
        inflow: BTreeMap::from([(
            Address::repeat_byte(0x55),
            Inflow {
                remaining: U256::from(10u8),
                set: true,
            },
        )]),
    };
    assert_eq!(decode::<Delegate>(&encode(&delegate)), Ok(delegate));
    let take = WindowTake {
        ordinal: ordinal(7),
        time: 1_700_000_100,
        version: VersionNo(2),
        is_buy: true,
        base: U256::from(3u8),
        quote: U256::from(2u8),
        fee: U256::from(1u8),
        first_tick: Tick(34_199_997),
        last_tick: Tick(34_199_997),
    };
    let window = TakeWindow {
        takes: VecDeque::from([take]),
        before: Some(take),
    };
    assert_eq!(decode::<TakeWindow>(&encode(&window)), Ok(window));
}
