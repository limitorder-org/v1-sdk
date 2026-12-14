//! `BatchUpdated` (EVENTS.md 4.12; OLO_INDEXING 2, 5.2 to 5.4, 7; ALGORITHMS.md 6.1): posts, fills, a kept modify, a
//! claim's split maker part, a cancel, a replace that keeps its place, and the checks. Two hand-worked scenarios:
//!
//! - OI 5.4's worked example: 50 ppm, share 0, a bid of 10,000,001 at P = 0.999997 (tick 34,199,997) escrowed
//!   `quoteUp` = 9,999,971, sold 4,000,000 (open 6,000,001, fee `feeDown` = 199); a batch modify keeping it refunds
//!   `quoteDown(6,000,001)` = 5,999,982, escrows `quoteUp` = 5,999,983 and gives back 1: no escrow moves.
//! - 300 ppm, share 5,000 bps, asks at P = 1 filled 500,000 and 250,000: fees 150 and 75, F = 225, the call's part
//!   `floor(225 / 2)` = 112, split 74 + 37 by fee, the remainder 1 to the larger fee: 75 and 37; the pot 113.

use alloy_primitives::U256;

use super::logs::*;
use super::market::{check, config, listed};
use super::pool::P1;
use crate::protocol::batch_word::BatchKind;
use crate::protocol::ids::{MarketId, Ordinal, Slot, Tick, TokenId, VersionNo};
use crate::state::error::Check;
use crate::state::rows::OrderEventKind;
use crate::state::types::{BatchOrder, BatchStatus};

const T: u32 = 34_199_997;
const SLOT: u16 = 3;

pub(super) fn key() -> (MarketId, VersionNo, alloy_primitives::Address, Slot) {
    (MarketId(1), VersionNo(1), alice(), Slot(SLOT))
}

fn order(chain: &Chain, i: usize) -> BatchOrder {
    chain.state.book().slot(key()).unwrap().orders[i]
        .clone()
        .unwrap()
}

pub(super) fn call(kind: u8, acted: u8, word: U256, set: U256) -> Ev {
    batch_updated(alice(), batch_packed(kind, acted, SLOT, 1, 1), word, set)
}

/// Market 1 at 50 ppm and the global share of 0 (OI 5.4's example).
fn zero_share() -> Chain {
    let mut chain = Chain::new();
    let c = Config {
        fee_ppm: 50,
        maker_bps: 0,
        ..config(1, 1)
    };
    chain.ok(&[vec![
        global_fee_floor_set(50),
        market_listed(1, base_token(), quote_token(), c.word()),
    ]]);
    chain
}

/// The post's queue ordinal: block 101, the only log.
const POSTED: Ordinal = Ordinal {
    block: 101,
    log_index: 0,
    sub_index: 0,
};

/// OI 5.4's bid posted at index 0 and sold 4,000,000; returns the chain and the main word the sale left.
fn posted_and_sold() -> (Chain, U256) {
    let mut chain = zero_share();
    let post = call(
        0,
        0b0001,
        main_word(&[(0, T, 0, 10_000_001, true)]),
        settlement_word(&[(0, 10_000_001)]),
    );
    chain.ok(&[vec![post]]);
    // A sell of 4,000,000: Q = 3,999,988 exactly, the quote floor 3,999,988, the fee ceil(199.9994) = 200.
    let sold = TakeEv {
        key: market_key(1, 1),
        taker: bob(),
        buy: false,
        count: 1,
        base: 4_000_000,
        quote: 3_999_988,
        fee: 200,
        fills: batch_fills(alice(), SLOT, &[(0, 0, 4_000_000)]),
    };
    chain.ok(&[vec![sold.ev()]]);
    (chain, main_word(&[(0, T, 0, 6_000_001, true)]))
}

/// Spec: EVENTS 4.12 (post: a new record, its row seq 1 with the escrow), 4.11 (a batch fill: the main word only,
/// the record's open to unclaimed); OI 5.4 (escrowed quoteUp = 9,999,971)
#[test]
fn oi_5_4_a_bid_posted_and_sold() {
    let mut chain = zero_share();
    let post = call(
        0,
        0b0001,
        main_word(&[(0, T, 0, 10_000_001, true)]),
        settlement_word(&[(0, 10_000_001)]),
    );
    let posted = chain.ok(&[vec![post]]);
    let first = order(&chain, 0);
    assert_eq!(
        (first.incarnation, first.is_bid, first.tick, first.queue),
        (1, true, Tick(T), Some(POSTED))
    );
    assert_eq!(
        (first.placed_amount, first.status),
        (U256::from(10_000_001u32), BatchStatus::Open)
    );
    let row = &posted.rows.order_events[0];
    assert_eq!(
        (row.seq, row.escrow, row.is_bid_before),
        (1, U256::from(9_999_971u32), None)
    );
    let (chain, after_take) = posted_and_sold();
    assert_eq!(chain.state.book().slot(key()).unwrap().word, after_take);
    let sold = order(&chain, 0);
    assert_eq!(
        (sold.open, sold.unclaimed),
        (U256::from(6_000_001u32), U256::from(4_000_000u32))
    );
    // The settlement word moves only in a call (OI 2).
    assert_eq!(
        chain.state.book().slot(key()).unwrap().set,
        settlement_word(&[(0, 10_000_001)])
    );
}

/// Spec: EVENTS 4.12 (since v1-core 8ae05c4: a modify's kept sub-order, `kept_i`, need not meet minQuote; one
/// moved to another tick must); OI 5.4 (the bid at P = 0.999997, 50 ppm), 1.2 (minQuote 1,000,000)
#[test]
fn a_kept_sub_order_need_not_meet_min_quote() {
    let mut chain = zero_share();
    let post = call(
        0,
        0b0001,
        main_word(&[(0, T, 0, 10_000_001, true)]),
        settlement_word(&[(0, 10_000_001)]),
    );
    chain.ok(&[vec![post]]);
    // A sell of 9,500,000: Q = 9,499,971.5 exactly, the quote floor 9,499,971, the fee ceil(474.998575) = 475. Open
    // 500,001 is left, worth 500,000.499997 at P = 0.999997.
    let sold = TakeEv {
        key: market_key(1, 1),
        taker: bob(),
        buy: false,
        count: 1,
        base: 9_500_000,
        quote: 9_499_971,
        fee: 475,
        fills: batch_fills(alice(), SLOT, &[(0, 0, 9_500_000)]),
    };
    chain.ok(&[vec![sold.ev()]]);
    let modify = |tick| {
        call(
            2,
            0b0001,
            main_word(&[(0, tick, 0, 500_001, true)]),
            settlement_word(&[(0, 500_001)]),
        )
    };
    assert_eq!(
        check(chain.refused(&[vec![modify(T + 1)]])),
        Check::BelowMinQuote {
            stored: U256::from(500_001u32),
            tick: Tick(T + 1),
            min_quote: U256::from(1_000_000u32)
        }
    );
    chain.ok(&[vec![modify(T)]]);
    let kept = order(&chain, 0);
    assert_eq!(
        (kept.open, kept.modifications, kept.queue),
        (U256::from(500_001u32), 1, Some(POSTED))
    );
}

/// Spec: EVENTS 4.12 (a kept modify pays its fills, refunds and escrows nothing, gives back 1; the call's row keeps
/// the words before and its exact fee); OI 5.4 (fee feeDown = 199, give-back 1), 7 (the kept place)
#[test]
fn oi_5_4_a_kept_bid_modify() {
    let (mut chain, after_take) = posted_and_sold();
    let out = chain.ok(&[vec![call(
        2,
        0b0001,
        after_take,
        settlement_word(&[(0, 6_000_001)]),
    )]]);
    let kept = order(&chain, 0);
    assert_eq!(
        (kept.incarnation, kept.modifications, kept.queue),
        (1, 1, Some(POSTED))
    );
    let u = U256::from;
    assert_eq!(
        (kept.unclaimed, kept.claimed_total, kept.proceeds_base_total),
        (U256::ZERO, u(4_000_000u32), u(4_000_000u32))
    );
    assert_eq!(kept.status, BatchStatus::PartiallyFilled);
    assert_eq!(chain.state.book().fee_pot(TokenId(2)), u(199u32));
    let [row] = out.rows.order_events.as_slice() else {
        panic!("one row");
    };
    assert_eq!(
        (row.kind, row.seq),
        (OrderEventKind::Batch(BatchKind::Modify), 0)
    );
    assert_eq!(
        (row.filled_paid, row.proceeds, row.fee, row.maker_part),
        (u(4_000_000u32), u(4_000_000u32), u(199u32), U256::ZERO)
    );
    assert_eq!(
        (row.refund, row.escrow, row.give_back),
        (U256::ZERO, U256::ZERO, u(1u32))
    );
    let [update] = out.rows.batch_updates.as_slice() else {
        panic!("one call");
    };
    assert_eq!(
        (update.word_before, update.set_before),
        (after_take, settlement_word(&[(0, 10_000_001)]))
    );
    assert_eq!((update.fee, update.maker_part), (u(199u32), U256::ZERO));
}

/// Two asks posted at P = 1 and bought 500,000 and 250,000 (quote 750,000, fee ceil(225) = 225).
pub(super) fn two_filled_asks() -> Chain {
    let mut chain = listed();
    let word = main_word(&[(0, P1, 0, 2_000_000, false), (1, P1, 0, 1_000_000, false)]);
    chain.ok(&[vec![call(
        0,
        0b0011,
        word,
        settlement_word(&[(0, 2_000_000), (1, 1_000_000)]),
    )]]);
    let bought = TakeEv {
        key: market_key(1, 1),
        taker: bob(),
        buy: true,
        count: 2,
        base: 750_000,
        quote: 750_000,
        fee: 225,
        fills: batch_fills(alice(), SLOT, &[(0, 0, 500_000), (1, 0, 250_000)]),
    };
    chain.ok(&[vec![bought.ev()]]);
    chain
}

/// Spec: EVENTS 4.12 (a claim: K, its fees, the call's part, the pot), ALGORITHMS 6.1 (the split); then a cancel (S:
/// the refund, ended settled after fills, no queue place: OI 7 rule 1) and a replace that keeps its place (rule 3)
#[test]
fn claim_split_cancel_and_replace() {
    let mut chain = two_filled_asks();
    let after_take = main_word(&[(0, P1, 0, 1_500_000, false), (1, P1, 0, 750_000, false)]);
    let claimed = settlement_word(&[(0, 1_500_000), (1, 750_000)]);
    let out = chain.ok(&[vec![call(4, 0b0011, after_take, claimed)]]);
    let shares: Vec<_> = out
        .rows
        .order_events
        .iter()
        .map(|row| (row.sub_index, row.filled_paid, row.fee, row.maker_part))
        .collect();
    let u = U256::from;
    assert_eq!(
        shares,
        vec![
            (0, u(500_000u32), u(150u32), u(75u32)),
            (1, u(250_000u32), u(75u32), u(37u32))
        ]
    );
    assert_eq!(
        (
            out.rows.batch_updates[0].fee,
            out.rows.batch_updates[0].maker_part
        ),
        (u(225u32), u(112u32))
    );
    assert_eq!(chain.state.book().fee_pot(TokenId(2)), u(113u32));
    assert_eq!(
        (
            order(&chain, 0).maker_part_total,
            order(&chain, 1).maker_part_total
        ),
        (u(75u32), u(37u32))
    );
    assert_eq!(order(&chain, 1).proceeds_quote_total, u(250_000u32));

    let one = main_word(&[(0, P1, 0, 1_500_000, false)]);
    let out = chain.ok(&[vec![call(3, 0b0010, one, claimed)]]);
    let cancelled = order(&chain, 1);
    assert_eq!(
        (cancelled.status, cancelled.queue, cancelled.crossing),
        (BatchStatus::Settled, None, None)
    );
    assert_eq!(
        (cancelled.open, cancelled.refunded_base_total),
        (U256::ZERO, u(750_000u32))
    );
    assert_eq!(
        (
            out.rows.order_events[0].refund,
            out.rows.order_events[0].is_bid_after
        ),
        (u(750_000u32), None)
    );

    let placed_at = order(&chain, 0).queue;
    let smaller = main_word(&[(0, P1, 0, 1_000_000, false)]);
    let out = chain.ok(&[vec![call(
        1,
        0b0001,
        smaller,
        settlement_word(&[(0, 1_000_000), (1, 750_000)]),
    )]]);
    let replaced = order(&chain, 0);
    assert_eq!(
        (replaced.incarnation, replaced.queue, replaced.open),
        (2, placed_at, u(1_000_000u32))
    );
    assert_eq!(replaced.crossing, Some(false));
    let rows: Vec<_> = out
        .rows
        .order_events
        .iter()
        .map(|row| (row.seq, row.incarnation, row.refund, row.escrow))
        .collect();
    assert_eq!(
        rows,
        vec![
            (0, 1, u(1_500_000u32), U256::ZERO),
            (1, 2, U256::ZERO, u(1_000_000u32))
        ]
    );
}

/// The two filled asks' claim (block 103), then the cancel of index 1 (block 104): index 1 holds an ended record.
fn claimed_and_cancelled() -> Chain {
    let mut chain = two_filled_asks();
    let after_take = main_word(&[(0, P1, 0, 1_500_000, false), (1, P1, 0, 750_000, false)]);
    let claimed = settlement_word(&[(0, 1_500_000), (1, 750_000)]);
    chain.ok(&[vec![call(4, 0b0011, after_take, claimed)]]);
    let one = main_word(&[(0, P1, 0, 1_500_000, false)]);
    chain.ok(&[vec![call(3, 0b0010, one, claimed)]]);
    chain
}

/// Spec: EVENTS 4.12 ("Rows": a modify or a replace that rests at an index with nothing live there writes the new
/// record's row alone, seq 1, as a post does; a replace ends every live index, its row seq 0), 1.8 (the ended record
/// has no queue place); STATE 2 (the slot keeps the ended record)
#[test]
fn a_rest_at_an_index_with_nothing_live_writes_seq_1_alone() {
    let u = U256::from;
    let shape = |out: &crate::state::BlockOutput| -> Vec<(u32, u8, u32, U256)> {
        (out.rows.order_events.iter())
            .map(|row| (row.sub_index, row.seq, row.incarnation, row.escrow))
            .collect()
    };
    let set = settlement_word(&[(0, 1_500_000), (1, 1_000_000)]);
    let mut chain = claimed_and_cancelled();
    let both = main_word(&[(0, P1, 0, 1_500_000, false), (1, P1, 0, 1_000_000, false)]);
    let out = chain.ok(&[vec![call(2, 0b0010, both, set)]]);
    assert_eq!(shape(&out), vec![(1, 1, 2, u(1_000_000u32))]);
    assert_eq!(order(&chain, 0).status, BatchStatus::PartiallyFilled);

    let mut chain = claimed_and_cancelled();
    let only = main_word(&[(1, P1, 0, 1_000_000, false)]);
    let out = chain.ok(&[vec![call(1, 0b0010, only, set)]]);
    assert_eq!(
        shape(&out),
        vec![(0, 0, 1, U256::ZERO), (1, 1, 2, u(1_000_000u32))]
    );
    assert_eq!(
        (order(&chain, 1).incarnation, order(&chain, 1).status),
        (2, BatchStatus::Open)
    );
    // STATE.md 2: a slot keeps each index's latest record, live or ended; the replace ended index 0 after fills.
    let ended = order(&chain, 0);
    assert_eq!((ended.status, ended.queue), (BatchStatus::Settled, None));
}

/// Spec: EVENTS 4.12 (checks: post on an empty slot, claim exactly the filled, cancel live indices, the expected
/// words, a modify that changes something without fills, the current version)
#[test]
fn batch_checks() {
    let mut chain = two_filled_asks();
    let w = main_word(&[(0, P1, 0, 1_500_000, false), (1, P1, 0, 750_000, false)]);
    let b = settlement_word(&[(0, 2_000_000), (1, 1_000_000)]);
    let refuse = |chain: &mut Chain, ev| check(chain.refused(&[vec![ev]]));
    let acted = |acted, live, filled| Check::BatchActed {
        acted,
        live,
        filled,
    };
    assert_eq!(
        refuse(&mut chain, call(0, 0b0100, w, b)),
        acted(0b0100, 0b0011, 0b0011)
    );
    assert_eq!(
        refuse(&mut chain, call(4, 0b0001, w, b)),
        acted(0b0001, 0b0011, 0b0011)
    );
    assert_eq!(
        refuse(&mut chain, call(3, 0b0100, w, b)),
        acted(0b0100, 0b0011, 0b0011)
    );
    assert!(matches!(
        refuse(&mut chain, call(4, 0b0011, w, b)),
        Check::BatchWord {
            what: "settlement",
            ..
        }
    ));
    let wrong = main_word(&[(0, P1, 0, 1_400_000, false), (1, P1, 0, 750_000, false)]);
    assert!(matches!(
        refuse(&mut chain, call(4, 0b0011, wrong, b)),
        Check::BatchWord { what: "main", .. }
    ));

    let mut fresh = listed();
    let word = main_word(&[(0, P1, 0, 2_000_000, false)]);
    let set = settlement_word(&[(0, 2_000_000)]);
    fresh.ok(&[vec![call(0, 0b0001, word, set)]]);
    assert_eq!(
        refuse(&mut fresh, call(2, 0b0001, word, set)),
        Check::BatchUnchanged { index: 0 }
    );
    let fee = Config {
        fee_ppm: 500,
        ..config(1, 2)
    };
    fresh.ok(&[vec![market_config_set(1, 2, fee.word())]]);
    assert_eq!(
        refuse(
            &mut fresh,
            call(2, 0b0001, main_word(&[(0, P1, 0, 1_000_000, false)]), set)
        ),
        Check::NotCurrentVersion {
            version: VersionNo(1),
            current: VersionNo(2)
        }
    );
}
