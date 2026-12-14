//! A pool bid's escrow and refunds round as OLO_INDEXING 1.2 says: up for what the maker pays, down for what it gets
//! back (EVENTS.md 4.6, 4.8, 4.9). At tick 34,199,997, P = 0.999997, so a bid of 10,000,001 base is worth
//! 10,000,001 × 0.999997 = 9,999,970.999997 quote: escrow `quoteUp` 9,999,971, refund `quoteDown` 9,999,970; 6,000,001
//! base is worth 5,999,982.999997: escrow 5,999,983. The escrow of a placement is in no row: it shows as SYNC.md 5.4's
//! gross flow of a checked account, so alice is configured as the router here. Also Modified's queue rule and its kept
//! case (4.9), a full Claimed (4.7) and its row (4.13), and the pairs each of these touches.

use alloy_primitives::U256;

use super::logs::*;
use super::market::config;
use super::pool::{P1, buy};
use crate::protocol::ids::{MarketId, Ordinal, Pos, TokenId, VersionNo};
use crate::state::rows::OrderEventKind;
use crate::state::types::PoolStatus;
use crate::state::{DeploymentConfig, Flow};

const T: u32 = 34_199_997;

fn u(n: u64) -> U256 {
    U256::from(n)
}

/// Market 1 listed (300 ppm, 5,000 bps), alice the router: a checked account (SYNC.md 5.4).
fn listed_with_alice_checked() -> Chain {
    let mut chain = Chain::with(DeploymentConfig {
        router: Some(alice()),
        ..DeploymentConfig::book_only(56, book())
    });
    chain.ok(&[vec![
        global_fee_floor_set(50),
        global_maker_share_set(5_000),
        listing_fee_set(10_000_000_000_000_000),
        market_listed(1, base_token(), quote_token(), config(1, 1).word()),
    ]]);
    chain
}

fn record(chain: &Chain) -> crate::state::types::PoolOrder {
    chain
        .state
        .book()
        .position((MarketId(1), VersionNo(1), Pos(1)))
        .unwrap()
        .clone()
}

fn bid(amount: u64) -> Word {
    Word::new(T, true, amount, 1)
}

fn at(block: u64, log_index: u32) -> Ordinal {
    Ordinal {
        block,
        log_index,
        sub_index: 0,
    }
}

/// Spec: EVENTS 4.6 (a bid escrows `quoteUp(stored, t)`: 9,999,971, SYNC 5.4's gross flow), 4.8 (a cancel refunds
/// `quoteDown(open, t)`: 9,999,970); OI 1.2
#[test]
fn a_bid_escrows_up_and_refunds_down() {
    let mut chain = listed_with_alice_checked();
    let out = chain.ok(&[vec![placed(alice(), bid(10_000_001).word())]]);
    let escrow = Flow {
        gross_out: u(9_999_971),
        ..Flow::default()
    };
    assert_eq!(out.flows, [((alice(), TokenId(2)), escrow)].into());
    let out = chain.ok(&[vec![cancelled(alice(), bid(10_000_001).word())]]);
    let row = &out.rows.order_events[0];
    assert_eq!(
        (row.kind, row.refund),
        (OrderEventKind::Cancel, u(9_999_970))
    );
    assert_eq!(record(&chain).refunded_quote_total, u(9_999_970));
    let refund = Flow {
        gross_in: u(9_999_970),
        ..Flow::default()
    };
    assert_eq!(out.flows, [((alice(), TokenId(2)), refund)].into());
}

/// Spec: EVENTS 4.9 (not kept, `s ≠ o`: refund `quoteDown(o, t)` 9,999,970, escrow `quoteUp(s, t')` 5,999,983; a
/// smaller amount at the same tick keeps the queue place, OI 7)
#[test]
fn a_modify_refunds_down_and_escrows_up() {
    let mut chain = listed_with_alice_checked();
    chain.ok(&[vec![placed(alice(), bid(10_000_001).word())]]);
    let smaller = Word {
        old_tick: T,
        ..bid(6_000_001)
    };
    let out = chain.ok(&[vec![modified(alice(), smaller.word())]]);
    let row = &out.rows.order_events[0];
    assert_eq!(
        (row.kind, row.refund, row.escrow),
        (OrderEventKind::Modify, u(9_999_970), u(5_999_983))
    );
    let r = record(&chain);
    assert_eq!(
        (r.open, r.refunded_quote_total, r.modifications, r.queue),
        (u(6_000_001), u(9_999_970), 1, Some(at(101, 0)))
    );
    let flow = Flow {
        gross_in: u(9_999_970),
        gross_out: u(5_999_983),
        ..Flow::default()
    };
    assert_eq!(out.flows, [((alice(), TokenId(2)), flow)].into());
}

/// Spec: EVENTS 4.9 (a larger amount at the same tick takes this log's queue ordinal; an ask refunds and escrows its
/// base amounts as they are)
#[test]
fn a_larger_amount_at_the_same_tick_takes_a_new_place() {
    let mut chain = listed_with_alice_checked();
    let ask = |amount| Word::new(P1, false, amount, 1);
    chain.ok(&[vec![placed(alice(), ask(2_000_000).word())]]);
    let larger = Word {
        old_tick: P1,
        ..ask(3_000_000)
    };
    let out = chain.ok(&[vec![modified(alice(), larger.word())]]);
    let row = &out.rows.order_events[0];
    assert_eq!((row.refund, row.escrow), (u(2_000_000), u(3_000_000)));
    assert_eq!(record(&chain).queue, Some(at(102, 0)));
}

/// Spec: EVENTS 4.9 (kept: same tick and `s = o` after a settle; refund and escrow 0; the place kept), 1.8 (the settle:
/// 500,000 of fills paid at P = 1 less nothing, the maker's part floor(150 / 2) = 75)
#[test]
fn a_kept_modify_settles_and_moves_nothing() {
    let mut chain = listed_with_alice_checked();
    let ask = |amount| Word::new(P1, false, amount, 1);
    chain.ok(&[vec![placed(alice(), ask(2_000_000).word())]]);
    chain.ok(&[vec![buy(1, 500_000)]]);
    let same = Word {
        old_tick: P1,
        ..ask(1_500_000)
    };
    let out = chain.ok(&[vec![modified(alice(), same.word())]]);
    let row = &out.rows.order_events[0];
    assert_eq!(
        (row.filled_paid, row.proceeds, row.maker_part),
        (u(500_000), u(500_000), u(75))
    );
    assert_eq!((row.refund, row.escrow), (U256::ZERO, U256::ZERO));
    let r = record(&chain);
    assert_eq!(
        (r.open, r.unclaimed, r.status, r.queue),
        (
            u(1_500_000),
            U256::ZERO,
            PoolStatus::PartiallyFilled,
            Some(at(101, 0))
        )
    );
}

/// Spec: EVENTS 4.7 (a Claimed that leaves nothing open ends the record `claimed` at its log; it touches the maker's
/// base and quote pairs), 4.13 (its claim row: the settle, the tick and open unchanged before, and when it ends the
/// record no order after); SCHEMA 4.3 (`is_bid_after` null: no order after; `open_after` 0 when ended)
#[test]
fn a_full_claim_ends_the_record_claimed() {
    let mut chain = listed_with_alice_checked();
    let ask = |amount| Word::new(P1, false, amount, 1);
    chain.ok(&[vec![placed(alice(), ask(2_000_000).word())]]);
    chain.ok(&[vec![buy(1, 2_000_000)]]);
    let out = chain.ok(&[vec![claimed(alice(), ask(2_000_000).word(), u(2_000_000))]]);
    let r = record(&chain);
    assert_eq!(
        (r.status, r.open, r.unclaimed, r.claimed_total),
        (PoolStatus::Claimed, U256::ZERO, U256::ZERO, u(2_000_000))
    );
    assert_eq!(r.closed.map(|(ordinal, _)| ordinal), Some(at(103, 0)));
    assert_eq!(
        out.touched,
        [(alice(), TokenId(1)), (alice(), TokenId(2))].into()
    );
    let [row] = out.rows.order_events.as_slice() else {
        panic!("one row");
    };
    assert_eq!(row.kind, OrderEventKind::Claim);
    assert_eq!(
        (
            row.is_bid_before,
            row.tick_before.map(|t| t.0),
            row.open_before
        ),
        (Some(false), Some(P1), U256::ZERO)
    );
    assert_eq!(
        (row.is_bid_after, row.tick_after, row.open_after),
        (None, None, U256::ZERO)
    );
    // 2,000,000 filled at P = 1: fee floor(2,000,000 × 300 / 10^6) = 600, part floor(600 × 5,000 / 10^4) = 300,
    // proceeds quoteDown(2,000,000) = 2,000,000.
    assert_eq!(
        (row.filled_paid, row.proceeds, row.fee, row.maker_part),
        (u(2_000_000), u(2_000_000), u(600), u(300))
    );
}
