//! Pool order events (EVENTS.md 4.7 to 4.9, 4.13; 1.7, 1.8): settles, cancels and modifies, their records, rows and
//! the fee pot (OLO_INDEXING 5.4, 5.5). Market 1 charges 300 ppm with a 5,000 bps share; tick 34,200,000 is P = 1
//! (decade 38, mantissa 100,000) and 34,300,000 is P = 2 (mantissa 200,000), so every amount is worked by hand:
//! a fill of 500,000 at P = 1 pays fee `floor(500,000 × 300 / 10^6) = 150`, part `floor(150 × 5,000 / 10^4) = 75`,
//! the pot 75, an ask's proceeds `quoteDown(500,000) = 500,000`.

use alloy_primitives::U256;

use super::logs::*;
use super::market::{check, config, listed};
use crate::protocol::ids::{MarketId, Ordinal, Pos, Tick, TokenId, VersionNo};
use crate::state::error::Check;
use crate::state::rows::{OrderEventKind, OrderEventRow, RowOrder};
use crate::state::types::{PoolOrder, PoolStatus};

pub(super) const P1: u32 = 34_200_000;
pub(super) const P2: u32 = 34_300_000;

fn record(chain: &Chain, pos: u32) -> PoolOrder {
    chain
        .state
        .book()
        .position((MarketId(1), VersionNo(1), Pos(pos)))
        .unwrap()
        .clone()
}

/// A buy of `units` of the ask at `pos`, all at P = 1: quote `ceil(units)`, fee `ceil(units × 300 / 10^6)`.
pub(super) fn buy(pos: u32, units: u32) -> Ev {
    let base = u64::from(units);
    TakeEv {
        key: market_key(1, 1),
        taker: bob(),
        buy: true,
        count: 1,
        base,
        quote: base,
        fee: (base * 300).div_ceil(1_000_000),
        fills: pool_fills(&[(pos, 0, units)]),
    }
    .ev()
}

/// Alice's ask of 2,000,000 at P = 1 at position `pos`, half a million of it bought.
fn half_filled(pos: u32) -> Chain {
    let mut chain = listed();
    chain.ok(&[vec![placed(
        alice(),
        Word::new(P1, false, 2_000_000, pos).word(),
    )]]);
    chain.ok(&[vec![buy(pos, 500_000)]]);
    chain
}

/// A row's side, tick and open before and after; what it settled; refund and escrow.
type Shape = (
    (Option<bool>, Option<u32>, u64),
    (Option<bool>, Option<u32>, u64),
    (u64, u64, u64, u64),
    (u64, u64),
);

fn shape(row: &OrderEventRow) -> Shape {
    let n = |v: U256| u64::try_from(v).unwrap();
    (
        (
            row.is_bid_before,
            row.tick_before.map(|t| t.0),
            n(row.open_before),
        ),
        (
            row.is_bid_after,
            row.tick_after.map(|t| t.0),
            n(row.open_after),
        ),
        (
            n(row.filled_paid),
            n(row.proceeds),
            n(row.fee),
            n(row.maker_part),
        ),
        (n(row.refund), n(row.escrow)),
    )
}

/// Spec: EVENTS 4.11 (a pool fill), 4.7 (settle: fee, part, pot, proceeds); 1.7 (statuses); 4.13 (the claim row)
#[test]
fn a_claim_settles_the_fills() {
    let mut chain = half_filled(1);
    let r = record(&chain, 1);
    assert_eq!(
        (r.open, r.unclaimed, r.filled_total),
        (
            U256::from(1_500_000u32),
            U256::from(500_000u32),
            U256::from(500_000u32)
        )
    );
    assert_eq!(r.status, PoolStatus::PartiallyFilled);
    let fill = Ordinal {
        block: 102,
        log_index: 0,
        sub_index: 0,
    };
    assert_eq!(r.last_fill.map(|f| f.ordinal), Some(fill));
    let word = Word::new(P1, false, 500_000, 1).word();
    let out = chain.ok(&[vec![claimed(alice(), word, U256::from(500_000u32))]]);
    let r = record(&chain, 1);
    assert_eq!(
        (r.unclaimed, r.claimed_total),
        (U256::ZERO, U256::from(500_000u32))
    );
    assert_eq!(
        (r.proceeds_quote_total, r.maker_part_total),
        (U256::from(500_000u32), U256::from(75u8))
    );
    assert_eq!(r.status, PoolStatus::PartiallyFilled);
    assert_eq!(chain.state.book().fee_pot(TokenId(2)), U256::from(75u8));
    let [row] = out.rows.order_events.as_slice() else {
        panic!("one row");
    };
    assert_eq!(
        (row.kind, row.seq, row.call_log_index),
        (OrderEventKind::Claim, 0, 0)
    );
    assert_eq!(row.order, RowOrder::Pool { pos: Pos(1) });
    assert_eq!(
        shape(row),
        (
            (Some(false), Some(P1), 1_500_000),
            (Some(false), Some(P1), 1_500_000),
            (500_000, 500_000, 150, 75),
            (0, 0)
        )
    );
}

/// Spec: EVENTS 4.7 (checks: the order live, its unclaimed the packed amount, the amount the settle's proceeds)
#[test]
fn claim_checks() {
    let mut chain = half_filled(1);
    let word = |amount| Word::new(P1, false, amount, 1).word();
    let refuse = |chain: &mut Chain, w, amount: u32| {
        check(chain.refused(&[vec![claimed(alice(), w, U256::from(amount))]]))
    };
    assert_eq!(
        refuse(&mut chain, word(400_000), 500_000),
        Check::Amount {
            what: "claimed amount",
            logged: U256::from(400_000u32),
            expected: U256::from(500_000u32)
        }
    );
    assert_eq!(
        refuse(&mut chain, word(500_000), 499_999),
        Check::Amount {
            what: "claim proceeds",
            logged: U256::from(499_999u32),
            expected: U256::from(500_000u32)
        }
    );
    assert_eq!(
        refuse(&mut chain, Word::new(P1, false, 500_000, 2).word(), 500_000),
        Check::PositionNotLive { pos: Pos(2) }
    );
    chain.ok(&[vec![claimed(
        alice(),
        word(500_000),
        U256::from(500_000u32),
    )]]);
    assert_eq!(
        refuse(&mut chain, word(0), 0),
        Check::NothingUnclaimed { pos: Pos(1) }
    );
}

/// Spec: EVENTS 4.8 (a Cancelled with fills and no Claimed before it: the cancel's row carries the settle; the refund
/// is an ask's open); 1.8 (end)
#[test]
fn a_cancel_settles_and_refunds() {
    let mut chain = half_filled(1);
    assert_eq!(
        check(chain.refused(&[vec![cancelled(
            alice(),
            Word::new(P1, false, 2_000_000, 1).word()
        )]])),
        Check::Amount {
            what: "cancelled amount",
            logged: U256::from(2_000_000u32),
            expected: U256::from(1_500_000u32)
        }
    );
    let out = chain.ok(&[vec![cancelled(
        alice(),
        Word::new(P1, false, 1_500_000, 1).word(),
    )]]);
    let r = record(&chain, 1);
    assert_eq!(
        (r.status, r.open, r.unclaimed),
        (PoolStatus::Cancelled, U256::ZERO, U256::ZERO)
    );
    assert_eq!(
        (r.refunded_base_total, r.proceeds_quote_total),
        (U256::from(1_500_000u32), U256::from(500_000u32))
    );
    let closed = Ordinal {
        block: 103,
        log_index: 0,
        sub_index: 0,
    };
    assert_eq!((r.closed, r.crossing), (Some((closed, T0 + 48)), None));
    assert_eq!(chain.state.book().fee_pot(TokenId(2)), U256::from(75u8));
    let [row] = out.rows.order_events.as_slice() else {
        panic!("one row");
    };
    assert_eq!((row.kind, row.seq), (OrderEventKind::Cancel, 0));
    assert_eq!(
        shape(row),
        (
            (Some(false), Some(P1), 1_500_000),
            (None, None, 0),
            (500_000, 500_000, 150, 75),
            (1_500_000, 0)
        )
    );
}

/// Spec: EVENTS 1.8 ("just claimed"), 4.8, 4.13 (a cancel of a fully filled order logs Claimed, then Cancelled of 0:
/// the Cancelled decides, and both rows share the Claimed's log index); OI 5.3
#[test]
fn a_cancel_after_its_claim_continues_the_order() {
    let mut chain = listed();
    chain.ok(&[vec![placed(
        alice(),
        Word::new(P1, false, 2_000_000, 1).word(),
    )]]);
    chain.ok(&[vec![buy(1, 2_000_000)]]);
    assert_eq!(record(&chain, 1).status, PoolStatus::Filled);
    let claim = claimed(
        alice(),
        Word::new(P1, false, 2_000_000, 1).word(),
        U256::from(2_000_000u32),
    );
    let cancel = cancelled(alice(), Word::new(P1, false, 0, 1).word());
    // Without the Claimed just before it, the ended order is no order to cancel.
    let mut apart = listed();
    apart.ok(&[vec![placed(
        alice(),
        Word::new(P1, false, 2_000_000, 1).word(),
    )]]);
    apart.ok(&[vec![buy(1, 2_000_000)]]);
    assert_eq!(
        check(apart.refused(&[vec![claim.clone()], vec![cancel.clone()]])),
        Check::PositionNotLive { pos: Pos(1) }
    );
    let out = chain.ok(&[vec![claim, cancel]]);
    let r = record(&chain, 1);
    assert_eq!(
        (r.status, r.claimed_total),
        (PoolStatus::Cancelled, U256::from(2_000_000u32))
    );
    let closed = Ordinal {
        block: 103,
        log_index: 1,
        sub_index: 0,
    };
    assert_eq!(r.closed.map(|(at, _)| at), Some(closed));
    let [claim_row, cancel_row] = out.rows.order_events.as_slice() else {
        panic!("two rows");
    };
    assert_eq!(
        (claim_row.kind, claim_row.call_log_index),
        (OrderEventKind::Claim, 0)
    );
    assert_eq!(
        (
            cancel_row.kind,
            cancel_row.log_index,
            cancel_row.call_log_index
        ),
        (OrderEventKind::Cancel, 1, 0)
    );
    // 2,000,000 at P = 1: fee 600, part 300, the pot 300.
    assert_eq!(shape(claim_row).2, (2_000_000, 2_000_000, 600, 300));
    assert_eq!(
        shape(cancel_row),
        (
            (Some(false), Some(P1), 0),
            (None, None, 0),
            (0, 0, 0, 0),
            (0, 0)
        )
    );
    assert_eq!(chain.state.book().fee_pot(TokenId(2)), U256::from(300u16));
}

/// Spec: EVENTS 4.9 (refund and escrow; a move takes a new queue ordinal, a smaller amount at the same tick keeps
/// it); OI 5.4, 7
#[test]
fn modifies() {
    let mut chain = listed();
    chain.ok(&[vec![
        placed(alice(), Word::new(P1, false, 2_000_000, 1).word()),
        placed(alice(), Word::new(P1, true, 2_000_000, 2).word()),
    ]]);
    let queued = |pos| record(&chain, pos).queue.unwrap();
    let placed_at = queued(1);
    // The ask moves to P = 2 with 1,000,000: refund its open 2,000,000 base, escrow 1,000,000 base.
    let moved = Word {
        old_tick: P1,
        ..Word::new(P2, false, 1_000_000, 1)
    };
    // The bid shrinks to 1,500,000 at its tick: refund quoteDown(2,000,000) = 2,000,000, escrow quoteUp(1,500,000).
    let shrunk = Word {
        old_tick: P1,
        ..Word::new(P1, true, 1_500_000, 2)
    };
    let out = chain.ok(&[
        vec![modified(alice(), moved.word())],
        vec![modified(alice(), shrunk.word())],
    ]);
    let ask = record(&chain, 1);
    assert_eq!(
        (ask.tick, ask.open, ask.modifications),
        (Tick(P2), U256::from(1_000_000u32), 1)
    );
    assert_eq!(ask.queue.unwrap().block, 102);
    assert_ne!(ask.queue, Some(placed_at));
    let bid = record(&chain, 2);
    assert_eq!(
        (bid.queue.unwrap().block, bid.refunded_quote_total),
        (101, U256::from(2_000_000u32))
    );
    let [ask_row, bid_row] = out.rows.order_events.as_slice() else {
        panic!("two rows");
    };
    assert_eq!(
        shape(ask_row),
        (
            (Some(false), Some(P1), 2_000_000),
            (Some(false), Some(P2), 1_000_000),
            (0, 0, 0, 0),
            (2_000_000, 1_000_000)
        )
    );
    assert_eq!(
        shape(bid_row),
        (
            (Some(true), Some(P1), 2_000_000),
            (Some(true), Some(P1), 1_500_000),
            (0, 0, 0, 0),
            (2_000_000, 1_500_000)
        )
    );
}

/// Spec: EVENTS 4.9 (checks: the current version, the old tick, a maker tick, minQuote)
#[test]
fn modify_checks() {
    let mut chain = listed();
    chain.ok(&[vec![placed(
        alice(),
        Word::new(P1, false, 2_000_000, 1).word(),
    )]]);
    let modify = |w: Word| vec![modified(alice(), Word { old_tick: P1, ..w }.word())];
    assert_eq!(
        check(chain.refused(&[vec![modified(
            alice(),
            Word::new(P2, false, 1_000_000, 1).word()
        )]])),
        Check::OldTick {
            logged: Tick(0),
            tick: Tick(P1)
        }
    );
    assert_eq!(
        check(chain.refused(&[modify(Word::new(3_599_999, false, 1_000_000, 1))])),
        Check::NotMakerTick {
            tick: Tick(3_599_999),
            spacing: 1
        }
    );
    assert_eq!(
        check(chain.refused(&[modify(Word::new(P1, false, 999_999, 1))])),
        Check::BelowMinQuote {
            stored: U256::from(999_999u32),
            tick: Tick(P1),
            min_quote: U256::from(1_000_000u32)
        }
    );
    let fee = super::logs::Config {
        fee_ppm: 500,
        ..config(1, 2)
    };
    chain.ok(&[vec![market_config_set(1, 2, fee.word())]]);
    assert_eq!(
        check(chain.refused(&[modify(Word::new(P1, false, 1_000_000, 1))])),
        Check::NotCurrentVersion {
            version: VersionNo(1),
            current: VersionNo(2)
        }
    );
}

/// Spec: EVENTS 4.9 (since v1-core 8ae05c4: a kept order, its own tick and open amount after fills, need not
/// meet minQuote; a moved or resized order must); OI 1.2 (minQuote 1,000,000 at P = 1: an order of 500,000 base wei
/// is worth 500,000)
#[test]
fn a_kept_order_need_not_meet_min_quote() {
    let mut chain = listed();
    chain.ok(&[vec![placed(
        alice(),
        Word::new(P1, false, 2_000_000, 1).word(),
    )]]);
    chain.ok(&[vec![buy(1, 1_500_000)]]);
    // 1,500,000 filled at P = 1: proceeds 1,500,000; 500,000 left open, worth 500,000.
    let claim = claimed(
        alice(),
        Word::new(P1, false, 1_500_000, 1).word(),
        U256::from(1_500_000u32),
    );
    let modify = |tick, amount| {
        modified(
            alice(),
            Word {
                old_tick: P1,
                ..Word::new(tick, false, amount, 1)
            }
            .word(),
        )
    };
    let below = |stored: u32, tick| Check::BelowMinQuote {
        stored: U256::from(stored),
        tick: Tick(tick),
        min_quote: U256::from(1_000_000u32),
    };
    assert_eq!(
        check(chain.refused(&[vec![claim.clone(), modify(P1 + 1, 500_000)]])),
        below(500_000, P1 + 1)
    );
    assert_eq!(
        check(chain.refused(&[vec![claim.clone(), modify(P1, 400_000)]])),
        below(400_000, P1)
    );
    chain.ok(&[vec![claim, modify(P1, 500_000)]]);
    let r = record(&chain, 1);
    assert_eq!(
        (r.open, r.tick, r.modifications, r.status),
        (
            U256::from(500_000u32),
            Tick(P1),
            1,
            PoolStatus::PartiallyFilled
        )
    );
}

/// Spec: EVENTS 1.8, 4.9 (a modify of a fully filled order: Claimed ends it, Modified reopens it at a new queue
/// ordinal, partially filled since it was filled before); 1.7
#[test]
fn a_modify_after_its_claim_reopens_the_order() {
    let mut chain = listed();
    chain.ok(&[vec![placed(
        alice(),
        Word::new(P1, false, 2_000_000, 1).word(),
    )]]);
    chain.ok(&[vec![buy(1, 2_000_000)]]);
    let claim = claimed(
        alice(),
        Word::new(P1, false, 2_000_000, 1).word(),
        U256::from(2_000_000u32),
    );
    let modify = modified(
        alice(),
        Word {
            old_tick: P1,
            ..Word::new(P1, false, 1_000_000, 1)
        }
        .word(),
    );
    let out = chain.ok(&[vec![claim, modify]]);
    let r = record(&chain, 1);
    assert_eq!(
        (r.status, r.open, r.closed, r.incarnation),
        (
            PoolStatus::PartiallyFilled,
            U256::from(1_000_000u32),
            None,
            1
        )
    );
    assert_eq!(r.queue.map(|q| (q.block, q.log_index)), Some((103, 1)));
    let modify_row = &out.rows.order_events[1];
    assert_eq!(
        (modify_row.call_log_index, shape(modify_row).3),
        (0, (0, 1_000_000))
    );
}
