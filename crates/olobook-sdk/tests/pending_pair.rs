//! The result of a strategy's `amendPair` for an amend of one leg (BACKEND_API 4.2), read from logs written by hand as
//! EVENTS.md 3.1.1 and 3.5 give their words: pair 12 of a clone on market 1, version 3, its bid leg in position 9 and its
//! ask leg in position 20. What the contracts log is read in tests/pair_amend.rs.

#![cfg(test)]

use alloy_primitives::{Address, B256, U256};
use olobook_core::protocol::calls::{AmendPair, Call};
use olobook_core::protocol::events::RawLog;
use olobook_core::protocol::ids::{MarketId, Pos, Tick, VersionNo};
use olobook_core::protocol::intent::{Action, ApprovalMode, Funding, Intent, OrderRef};
use olobook_core::protocol::topics;
use olobook_core::protocol::verify::TxKind;
use olobook_sdk::pending::{Entry, OrderStatus, Outcome, PendingTx, outcome};
use olobook_sdk::rpc::Receipt;

const BOOK: Address = Address::repeat_byte(0xb0);
const ROUTER: Address = Address::repeat_byte(0x77);
const CLONE: Address = Address::repeat_byte(0xcc);
const STRATEGY: Address = Address::repeat_byte(0x5a);
const USER: Address = Address::repeat_byte(0xaa);
const BID_TICK: u32 = 34_299_000;
const ASK_TICK: u32 = 34_315_000;

fn u(v: u64) -> U256 {
    U256::from(v)
}

fn log(address: Address, topics: Vec<B256>, data: &[U256]) -> RawLog {
    RawLog {
        address,
        topics,
        data: data
            .iter()
            .flat_map(|word| word.to_be_bytes::<32>())
            .collect(),
        log_index: 0,
        tx_hash: B256::ZERO,
        tx_index: 0,
    }
}

/// `PairSet(uint32 indexed pairId, uint256 pair)` of the strategy: bidPos | askPos << 32 | bidTick << 64 | askTick << 90
/// | marketId << 176 | version << 208.
fn pair_set(pair_id: u32, market: u32, (bid_pos, ask_pos): (u32, u32)) -> RawLog {
    let word = U256::from(bid_pos)
        | (U256::from(ask_pos) << 32)
        | (U256::from(BID_TICK) << 64)
        | (U256::from(ASK_TICK) << 90)
        | (U256::from(market) << 176)
        | (U256::from(3u8) << 208);
    let id = B256::from(U256::from(pair_id).to_be_bytes::<32>());
    log(STRATEGY, vec![topics::PAIR_SET, id], &[word])
}

/// `Claimed(address indexed maker, uint256 word, uint256 amount)` of the clone's order in `pos`: tick | isBid << 26 |
/// amount << 32 | pos << 144 | version << 176 | marketId << 192.
fn claimed(is_bid: bool, pos: u32) -> RawLog {
    let word = U256::from(34_310_000u32)
        | (U256::from(u8::from(is_bid)) << 26)
        | (U256::from(1_000u32) << 32)
        | (U256::from(pos) << 144)
        | (U256::from(3u8) << 176)
        | (U256::from(1u8) << 192);
    log(
        BOOK,
        vec![topics::CLAIMED, CLONE.into_word()],
        &[word, u(1_000)],
    )
}

fn amend(bid_amount: U256, ask_amount: U256) -> Call {
    Call::Strategy(AmendPair {
        c: U256::ZERO,
        pair_id: 12,
        bid_tick: Tick(BID_TICK),
        bid_amount,
        ask_tick: Tick(ASK_TICK),
        ask_amount,
        flags: 0x74,
    })
}

/// The result of the amend of the order in `pos` by `call`, its receipt's logs `logs`.
fn result(pos: u32, call: &Call, logs: Vec<RawLog>) -> Outcome {
    let order = OrderRef::Pool {
        version: VersionNo(3),
        pos: Pos(pos),
    };
    let intent = Intent {
        chain_id: 31_337,
        from: USER,
        market: MarketId(1),
        action: Action::Amend {
            order,
            new_tick: Tick(ASK_TICK),
            new_quantity: u(1),
        },
        funding: Funding::BookThenWallet,
        via: Some(CLONE),
        release: None,
        approval: ApprovalMode::Exact,
        native_in: false,
        native_out: false,
        recipient: None,
        max_flips: None,
    };
    let tx = PendingTx {
        hash: B256::ZERO,
        from: USER,
        nonce: 0,
        kind: TxKind::Main,
        entry: Entry::of(call),
        intent,
        value: U256::ZERO,
    };
    let receipt = Receipt {
        success: true,
        block_number: 1,
        block_hash: B256::ZERO,
        logs,
    };
    outcome(&tx, BOOK, ROUTER, &receipt)
}

/// The order a result says the call left: its status, side, position and amount; its tick and its version the pair's.
fn left(outcome: &Outcome) -> (OrderStatus, bool, u32, U256) {
    let Outcome::Modified { status, order } = outcome else {
        panic!("{outcome:?}")
    };
    let tick = if order.is_bid { BID_TICK } else { ASK_TICK };
    let id = order.id;
    assert_eq!(
        (id.market, id.version, order.tick),
        (MarketId(1), VersionNo(3), Tick(tick))
    );
    (*status, order.is_bid, id.pos.0, order.amount)
}

/// Spec: BACKEND_API 4.2 (a strategy's `amendPair`: PARTIALLY_FILLED when the call paid fills of the order, a `Claimed`
/// of it, else NEW; the order at the position and tick `PairSet` gives its side, resting the call's quantity as the book
/// stores it; a leg placed again may take another position); OLO_INDEXING 1.5 (what the book stores of an amount)
#[test]
fn an_amended_legs_result() {
    let ask = amend(U256::ZERO, u(2_000_000));
    let both = (9, 20);
    let new = (OrderStatus::New, false, 20, u(2_000_000));
    assert_eq!(left(&result(20, &ask, vec![pair_set(12, 1, both)])), new);
    // The other leg's fills paid, and not the order's.
    let logs = vec![claimed(true, 9), pair_set(12, 1, both)];
    assert_eq!(left(&result(20, &ask, logs)), new);
    // One of the same side elsewhere is not the order's either.
    let logs = vec![claimed(false, 21), pair_set(12, 1, both)];
    assert_eq!(left(&result(20, &ask, logs)), new);
    let logs = vec![claimed(false, 20), pair_set(12, 1, both)];
    let paid = (OrderStatus::PartiallyFilled, false, 20, u(2_000_000));
    assert_eq!(left(&result(20, &ask, logs)), paid);
    // Filled whole and placed again, past its busy position.
    let logs = vec![claimed(false, 20), pair_set(12, 1, (9, 22))];
    let moved = (OrderStatus::PartiallyFilled, false, 22, u(2_000_000));
    assert_eq!(left(&result(20, &ask, logs)), moved);
    // The bid's: 12,345,678,901 is past 2^30 units, so its last digits are not stored, 12,345,678,900.
    let bid = amend(u(12_345_678_901), U256::ZERO);
    assert_eq!(
        left(&result(9, &bid, vec![pair_set(12, 1, both)])),
        (OrderStatus::New, true, 9, u(12_345_678_900))
    );
    // A `PairSet` before the call's own is another's.
    let logs = vec![pair_set(13, 1, (1, 2)), pair_set(12, 1, both)];
    assert_eq!(left(&result(20, &ask, logs)), new);
}

/// Spec: BACKEND_API 4.2 (a successful receipt without its entry's logs is UNKNOWN_RESULT); TRANSACTIONS 5 (check 5: an
/// amend's `amendPair` gives one leg an amount, the other 0)
#[test]
fn an_amend_pair_whose_logs_are_not_its_own_is_unknown() {
    let ask = amend(U256::ZERO, u(2_000_000));
    for logs in [
        vec![],
        vec![claimed(false, 20)],
        vec![pair_set(13, 1, (9, 20))],
        vec![pair_set(12, 2, (9, 20))],
    ] {
        assert_eq!(result(20, &ask, logs), Outcome::UnknownResult);
    }
    for (bid, ask) in [(U256::ZERO, U256::ZERO), (u(1), u(1))] {
        assert_eq!(Entry::of(&amend(bid, ask)), Entry::Other);
    }
}
