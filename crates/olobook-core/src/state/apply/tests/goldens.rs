//! Encodings and hash terms written byte by byte from the documents: STATE.md 2's field order and 8.1's encoding for
//! `Broker`, `FlipStrategy`, `HostingTotal`, `Market` and `WindowTake`; 9.1's terms of tags 21 to 27 and 30 to 32
//! (with 2, 5 and 7, which the same entities carry). Every field holds a value no other field of its type holds, so
//! two fields swapped show.

use alloy_primitives::{Address, B256, U256};

use super::bytes::{Bytes, term};
use crate::protocol::ids::{MarketId, Ordinal, Pos, Slot, Tick, TokenId, VersionNo};
use crate::state::encoding::encode;
use crate::state::hash::{self, StateHashes, Terms};
use crate::state::types::{
    BatchSlot, Broker, Delegate, FlipPair, FlipStrategy, HostingTotal, Inflow, Market, Token,
    WarmRange, WindowTake,
};

fn a(byte: u8) -> Address {
    Address::repeat_byte(byte)
}
fn w(n: u64) -> U256 {
    U256::from(n)
}
fn at(block: u64, log_index: u32, sub_index: u32) -> Ordinal {
    Ordinal {
        block,
        log_index,
        sub_index,
    }
}

pub(super) const T: u64 = 1_700_000_036;

pub(super) fn broker() -> Broker {
    Broker {
        clone: a(0xc1),
        owner: a(0x0a),
        paused: true,
        strategy: Some(a(0x5a)),
        home_market_id: Some(MarketId(3)),
        home_tick: Some(Tick(34_200_000)),
        unknown_transfers: 2,
        created_block: 101,
        created_time: T,
    }
}
pub(super) fn broker_bytes() -> Vec<u8> {
    Bytes::new()
        .addr(a(0xc1))
        .addr(a(0x0a))
        .bool(true)
        .some()
        .addr(a(0x5a))
        .some()
        .u32(3)
        .some()
        .u32(34_200_000)
        .u32(2)
        .u64(101)
        .u64(T)
        .done()
}

pub(super) fn strategy() -> FlipStrategy {
    FlipStrategy {
        strategy: a(0x5a),
        broker: a(0xc1),
        owner: a(0x0a),
        enabled: false,
        min_eligible_filled: w(9),
        retired_flips: 4,
        retired_round_trips: 1,
        created_block: 101,
    }
}
pub(super) fn strategy_bytes() -> Vec<u8> {
    Bytes::new()
        .addr(a(0x5a))
        .addr(a(0xc1))
        .addr(a(0x0a))
        .bool(false)
        .word(9)
        .u64(4)
        .u64(1)
        .u64(101)
        .done()
}

/// Strategy S's pair 3 in market 1's version 2: its bid at position 9, its ask at 10.
pub(super) fn pair() -> FlipPair {
    FlipPair {
        strategy: a(0x5a),
        pair_id: 3,
        market_id: MarketId(1),
        version: VersionNo(2),
        bid_pos: Pos(9),
        ask_pos: Pos(10),
        bid_tick: Tick(34_200_001),
        ask_tick: Tick(34_300_000),
        bid_flips: 5,
        ask_flips: 2,
    }
}
pub(super) fn pair_bytes() -> Vec<u8> {
    Bytes::new()
        .addr(a(0x5a))
        .u32(3)
        .u32(1)
        .u16(2)
        .u32(9)
        .u32(10)
        .u32(34_200_001)
        .u32(34_300_000)
        .u64(5)
        .u64(2)
        .done()
}
/// The pair's key, `(strategy, pair id)`.
pub(super) fn pair_key_bytes() -> Vec<u8> {
    Bytes::new().addr(a(0x5a)).u32(3).done()
}
/// The binding of the pair's bid position, `(strategy, market id, version, pos)`.
pub(super) fn binding_key_bytes() -> Vec<u8> {
    Bytes::new().addr(a(0x5a)).u32(1).u16(2).u32(9).done()
}

pub(super) fn total() -> HostingTotal {
    HostingTotal {
        deposited: w(5_000_000),
        withdrawn: w(1_000_000),
        deposited_value: Some(w(4_750_000)),
        withdrawn_value: None,
    }
}
pub(super) fn total_bytes() -> Vec<u8> {
    Bytes::new()
        .word(5_000_000)
        .word(1_000_000)
        .some()
        .word(4_750_000)
        .none()
        .done()
}

pub(super) fn market() -> Market {
    Market {
        market_id: MarketId(1),
        key: w(0xabc),
        base_id: TokenId(1),
        quote_id: TokenId(2),
        spacing: 10,
        min_quote: w(1_000_000),
        proprietary: true,
        proprietary_lister: Some(a(0x11)),
        proprietary_policy: None,
        current_version: VersionNo(2),
        listing_fee_paid: w(10_000_000_000_000_000),
        listed: at(100, 3, 0),
        listed_tx: B256::repeat_byte(0x33),
        listed_time: T,
    }
}
pub(super) fn market_bytes() -> Vec<u8> {
    Bytes::new()
        .u32(1)
        .word(0xabc)
        .u32(1)
        .u32(2)
        .u32(10)
        .word(1_000_000)
        .bool(true)
        .some()
        .addr(a(0x11))
        .none()
        .u16(2)
        .word(10_000_000_000_000_000)
        .ordinal(100, 3, 0)
        .b256(B256::repeat_byte(0x33))
        .u64(T)
        .done()
}

pub(super) fn take(block: u64) -> WindowTake {
    WindowTake {
        ordinal: at(block, 2, 0),
        time: T,
        version: VersionNo(1),
        is_buy: true,
        base: w(2_000_000),
        quote: w(4_000_000),
        fee: w(1_200),
        first_tick: Tick(34_300_000),
        last_tick: Tick(34_300_001),
    }
}
pub(super) fn take_bytes(block: u64) -> Vec<u8> {
    Bytes::new()
        .ordinal(block, 2, 0)
        .u64(T)
        .u16(1)
        .bool(true)
        .word(2_000_000)
        .word(4_000_000)
        .word(1_200)
        .u32(34_300_000)
        .u32(34_300_001)
        .done()
}

/// Spec: STATE 8.1 (integers big-endian, `Option` tagged, a struct its fields in the order of section 2), 2
/// (`Broker` without `delegates` and `hosting`, `FlipStrategy`, `FlipPair`, `HostingTotal`, `Market` without
/// `versions` and `window`, `WindowTake`)
#[test]
fn six_types_are_their_bytes() {
    assert_eq!(encode(&broker()), broker_bytes());
    assert_eq!(encode(&strategy()), strategy_bytes());
    assert_eq!(encode(&pair()), pair_bytes());
    assert_eq!(encode(&total()), total_bytes());
    assert_eq!(encode(&market()), market_bytes());
    assert_eq!(encode(&take(105)), take_bytes(105));
}

/// The hashes of one entity's terms alone.
fn hashes(terms: Terms) -> StateHashes {
    let mut hashes = StateHashes::default();
    hashes.replace(Terms::default(), terms);
    hashes
}

fn full_only(full: U256) -> StateHashes {
    StateHashes {
        book: U256::ZERO,
        full,
    }
}

/// Spec: STATE 9.1 (each term `keccak256(tag | key | value)`: tags 21 to 27, 30 to 32, 34 and 35 in the full hash
/// only; the
/// slot's words, the token's address and the warm ranges in both, tags 7, 2 and 5)
#[test]
fn full_only_terms_are_their_bytes() {
    let clone = Bytes::new().addr(a(0xc1)).done();
    assert_eq!(
        hashes(hash::broker_terms(a(0xc1), &broker())),
        full_only(term(22, &clone, &broker_bytes()))
    );
    let seat = Delegate {
        generation: 1,
        expiry: u64::MAX,
        actions: 9,
        all_markets: true,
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
    };
    let seat_bytes = Bytes::new()
        .u64(1)
        .u64(u64::MAX)
        .u16(9)
        .bool(true)
        .bool(false)
        .count(1)
        .u32(1)
        .bool(true)
        .count(1)
        .addr(a(0xb2))
        .word(500)
        .bool(true)
        .done();
    let key = Bytes::new().addr(a(0xc1)).addr(a(0x5a)).done();
    assert_eq!(
        hashes(hash::delegate_terms((a(0xc1), a(0x5a)), &seat)),
        full_only(term(23, &key, &seat_bytes))
    );
    let key = Bytes::new().addr(a(0x5a)).done();
    assert_eq!(
        hashes(hash::strategy_terms(a(0x5a), &strategy())),
        full_only(term(24, &key, &strategy_bytes()))
    );
    assert_eq!(
        hashes(hash::flip_pair_terms((a(0x5a), 3), &pair())),
        full_only(term(34, &pair_key_bytes(), &pair_bytes()))
    );
    assert_eq!(
        hashes(hash::binding_terms(
            (a(0x5a), MarketId(1), VersionNo(2), Pos(9)),
            &3
        )),
        full_only(term(35, &binding_key_bytes(), &Bytes::new().u32(3).done()))
    );
    let key = Bytes::new().u32(1).ordinal(105, 2, 0).done();
    assert_eq!(
        hashes(hash::window_take_terms(MarketId(1), &take(105))),
        full_only(term(25, &key, &take_bytes(105)))
    );
    let key = Bytes::new().addr(a(0xc1)).u32(2).done();
    assert_eq!(
        hashes(hash::hosting_terms((a(0xc1), TokenId(2)), &total())),
        full_only(term(26, &key, &total_bytes()))
    );
    let key = Bytes::new().u32(1).done();
    assert_eq!(
        hashes(hash::window_before_terms(MarketId(1), &take(104))),
        full_only(term(27, &key, &take_bytes(104)))
    );
    let key = Bytes::new().addr(a(0x0a)).u32(1).u64(1_699_999_200).done();
    assert_eq!(
        hashes(hash::hourly_terms(
            (a(0x0a), MarketId(1), 1_699_999_200),
            &w(1_500_000)
        )),
        full_only(term(32, &key, &Bytes::new().word(1_500_000).done()))
    );
}

/// Spec: STATE 9.1 (tag 21, the whole slot, beside tag 7, its words; tag 30, a token's registration block, beside tag
/// 2, its address; tag 31, the warm ranges' `made`, beside tag 5, their `(from, n)`)
#[test]
fn split_terms_are_their_bytes() {
    let slot = BatchSlot {
        maker: a(0xc1),
        slot: Slot(7),
        word: w(0x1234),
        set: w(0x5678),
        update_count: 3,
        orders: Default::default(),
    };
    let key = Bytes::new().u32(1).u16(1).addr(a(0xc1)).u16(7).done();
    let whole = Bytes::new()
        .addr(a(0xc1))
        .u16(7)
        .word(0x1234)
        .word(0x5678)
        .u32(3)
        .count(4)
        .none()
        .none()
        .none()
        .none()
        .done();
    let book = term(7, &key, &Bytes::new().word(0x1234).word(0x5678).done());
    let slot_key = (MarketId(1), VersionNo(1), a(0xc1), Slot(7));
    assert_eq!(
        hashes(hash::slot_terms(slot_key, &slot)),
        StateHashes {
            book,
            full: book.wrapping_add(term(21, &key, &whole))
        }
    );
    let token = Token {
        address: a(0xb2),
        symbol: Some("Q".to_owned()),
        name: None,
        decimals: Some(6),
        registered_block: 100,
        metadata_block: 0,
    };
    let key = Bytes::new().u32(2).done();
    let book = term(2, &key, &Bytes::new().addr(a(0xb2)).done());
    let registered = term(30, &key, &Bytes::new().u64(100).done());
    assert_eq!(
        hashes(hash::token_terms(TokenId(2), &token)),
        StateHashes {
            book,
            full: book.wrapping_add(registered)
        }
    );
    let ranges = [
        WarmRange {
            from: 5,
            n: 10,
            made: at(100, 4, 0),
        },
        WarmRange {
            from: 20,
            n: 3,
            made: at(101, 0, 0),
        },
    ];
    let key = Bytes::new().u32(1).u16(1).done();
    let spans = Bytes::new().count(2).u32(5).u64(10).u32(20).u64(3).done();
    let made = Bytes::new()
        .count(2)
        .ordinal(100, 4, 0)
        .ordinal(101, 0, 0)
        .done();
    let book = term(5, &key, &spans);
    assert_eq!(
        hashes(hash::warm_terms((MarketId(1), VersionNo(1)), &ranges)),
        StateHashes {
            book,
            full: book.wrapping_add(term(31, &key, &made))
        }
    );
}
