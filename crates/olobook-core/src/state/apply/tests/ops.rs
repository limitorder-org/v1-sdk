//! `Ops` (EVENTS.md 4.10; OLO_INDEXING 3.2, 5.2): the header's K and C, each op as the event it mirrors at its own
//! sub_index, the two rows of a CANCEL or MODIFY with fills, and the stream applied as one event.

use alloy_primitives::U256;

use super::logs::*;
use super::market::{check, config, listed};
use super::pool::{P1, P2, buy};
use crate::protocol::ids::{MarketId, Pos, Tick, TokenId, VersionNo};
use crate::state::error::Check;
use crate::state::rows::OrderEventKind;
use crate::state::types::PoolStatus;

/// A stream: its header words, then its ops' bytes (EVENTS.md 3.1.3).
pub(super) fn stream(header: &[U256], ops: &[Vec<u8>]) -> Vec<u8> {
    let mut bytes = vec![u8::try_from(header.len()).unwrap()];
    for word in header {
        bytes.extend(word.to_be_bytes::<32>());
    }
    for op in ops {
        bytes.extend(op);
    }
    bytes
}

fn amount112(amount: u64) -> Vec<u8> {
    U256::from(amount).to_be_bytes::<32>()[18..].to_vec()
}

pub(super) fn place(c: u8, tick: u32, is_bid: bool, amount: u64, pos: u32) -> Vec<u8> {
    [
        &[1u8, c][..],
        &tick.to_be_bytes(),
        &[u8::from(is_bid)],
        &amount112(amount),
        &pos.to_be_bytes(),
    ]
    .concat()
}

pub(super) fn cancel(c: u8, pos: u32) -> Vec<u8> {
    [&[2u8, c][..], &pos.to_be_bytes()].concat()
}

pub(super) fn claim(c: u8, pos: u32) -> Vec<u8> {
    [&[3u8, c][..], &pos.to_be_bytes()].concat()
}

pub(super) fn modify(c: u8, pos: u32, tick: u32, amount: u64) -> Vec<u8> {
    [
        &[4u8, c][..],
        &pos.to_be_bytes(),
        &tick.to_be_bytes(),
        &amount112(amount),
    ]
    .concat()
}

pub(super) fn deposit(token: u32, amount: u64) -> Vec<u8> {
    [
        &[5u8][..],
        &token.to_be_bytes(),
        &U256::from(amount).to_be_bytes::<32>()[16..],
    ]
    .concat()
}

/// Market 1's K (OLO_INDEXING 1.1: C with the tag cleared).
pub(super) fn k() -> U256 {
    Config {
        maker_bps: 0,
        fee_ppm: 0,
        version: 0,
        ..config(1, 1)
    }
    .word()
}

fn ops_ev(header: &[U256], ops: &[Vec<u8>]) -> Ev {
    super::logs::ops(alice(), &stream(header, ops))
}

/// Spec: EVENTS 4.10 (PLACE: toUnits of the amount, the K's current version, sub_index the op's index); OI 1.2
/// (2^30 + 1 is stored at q 1 as 107,374,182 units)
#[test]
fn a_place_stores_to_units_of_its_amount() {
    let mut chain = listed();
    let out = chain.ok(&[vec![ops_ev(
        &[k()],
        &[deposit(2, 5), place(0, P1, false, (1 << 30) + 1, 4)],
    )]]);
    let record = chain
        .state
        .book()
        .position((MarketId(1), VersionNo(1), Pos(4)))
        .unwrap();
    assert_eq!(
        (record.q, record.placed_amount),
        (1, U256::from(1_073_741_820u64))
    );
    assert_eq!(
        record.queue.map(|q| (q.block, q.log_index, q.sub_index)),
        Some((101, 0, 1))
    );
    assert_eq!(record.created, record.queue.unwrap());
    assert!(
        out.touched.contains(&(alice(), TokenId(1)))
            && out.touched.contains(&(alice(), TokenId(2)))
    );
}

/// A TAKE op (EVENTS 3.1.3): a sell of `amount` over a one-byte list, maxLeft 0.
fn take_op(c: u8, amount: u64) -> Vec<u8> {
    [
        &[7u8, c, 0][..],
        &amount112(amount),
        &[0; 10],
        &[0, 1, 0xaa],
    ]
    .concat()
}

/// Spec: EVENTS 4.10 (TAKE: skipped, its Take and a REST's Placed applied before the Ops log; no header word resolved,
/// no touched pair), 1.2 (sub_index: the op's index in the stream, every op counted)
#[test]
fn a_take_op_is_skipped_and_counted() {
    let mut chain = listed();
    chain.ok(&[vec![ops_ev(
        &[k()],
        &[
            take_op(0, 5),
            take_op(0, 7),
            place(0, P1, false, 2_000_000, 4),
        ],
    )]]);
    let record = chain
        .state
        .book()
        .position((MarketId(1), VersionNo(1), Pos(4)))
        .unwrap();
    // Two TAKEs before it: the PLACE is op 2.
    assert_eq!(
        record.queue.map(|q| (q.block, q.log_index, q.sub_index)),
        Some((101, 0, 2))
    );
    // An Ops of TAKE ops alone (the book logs none: its Take events say everything) leaves the state as an empty
    // block does.
    let mut only = listed();
    let skipped = only.ok(&[vec![ops_ev(&[k()], &[take_op(0, 5)])]]);
    let mut empty = listed();
    empty.ok(&[vec![]]);
    assert_eq!(only.state.hashes(), empty.state.hashes());
    assert!(skipped.touched.is_empty());
}

/// Spec: EVENTS 1.8 ("Inside an Ops log no record is ever just claimed": a CANCEL op of an order a Claimed before the
/// Ops log, or a CLAIM op earlier in the stream, ended is refused, OI 3.2 NoOrder), 4.10 (CANCEL: the order live),
/// 4.8 (a Cancelled log after the same Claimed is accepted: just claimed)
#[test]
fn an_op_never_sees_a_just_claimed_order() {
    let filled = || {
        let mut chain = listed();
        chain.ok(&[vec![placed(
            alice(),
            Word::new(P1, false, 2_000_000, 1).word(),
        )]]);
        chain.ok(&[vec![buy(1, 2_000_000)]]);
        chain
    };
    let ask = Word::new(P1, false, 2_000_000, 1).word();
    let claimed_all = claimed(alice(), ask, U256::from(2_000_000u32));
    let not_live = Check::PositionNotLive { pos: Pos(1) };
    let mut chain = filled();
    let ops_cancel = ops_ev(&[k()], &[cancel(0, 1)]);
    assert_eq!(
        check(chain.refused(&[vec![claimed_all.clone(), ops_cancel]])),
        not_live
    );
    let in_stream = ops_ev(&[k()], &[claim(0, 1), cancel(0, 1)]);
    assert_eq!(check(chain.refused(&[vec![in_stream]])), not_live);
    let cancelled_log = cancelled(alice(), Word::new(P1, false, 0, 1).word());
    chain.ok(&[vec![claimed_all, cancelled_log]]);
}

/// Spec: EVENTS 4.10, 4.13 (a CANCEL of an order with fills writes the settle as a claim row, seq 0, and its own row,
/// seq 1, both at the op's sub_index, grouped under the Ops log)
#[test]
fn a_cancel_with_fills_writes_two_rows() {
    let mut chain = listed();
    chain.ok(&[vec![placed(
        alice(),
        Word::new(P1, false, 2_000_000, 1).word(),
    )]]);
    chain.ok(&[vec![buy(1, 500_000)]]);
    let out = chain.ok(&[vec![ops_ev(&[k()], &[deposit(1, 7), cancel(0, 1)])]]);
    let rows: Vec<_> = out
        .rows
        .order_events
        .iter()
        .map(|row| {
            (
                row.kind,
                row.seq,
                row.sub_index,
                row.call_log_index,
                row.filled_paid,
                row.refund,
            )
        })
        .collect();
    assert_eq!(
        rows,
        vec![
            (
                OrderEventKind::Claim,
                0,
                1,
                0,
                U256::from(500_000u32),
                U256::ZERO
            ),
            (
                OrderEventKind::Cancel,
                1,
                1,
                0,
                U256::ZERO,
                U256::from(1_500_000u32)
            ),
        ]
    );
    let record = chain
        .state
        .book()
        .position((MarketId(1), VersionNo(1), Pos(1)))
        .unwrap();
    assert_eq!(record.status, PoolStatus::Cancelled);
    assert_eq!(
        record
            .closed
            .map(|(at, _)| (at.block, at.log_index, at.sub_index)),
        Some((103, 0, 0))
    );
}

/// Spec: EVENTS 4.10 (a MODIFY that keeps its order needs fills before it, and then moves no escrow); OI 5.4
#[test]
fn a_kept_modify_needs_fills() {
    let mut chain = listed();
    chain.ok(&[vec![placed(
        alice(),
        Word::new(P1, false, 2_000_000, 1).word(),
    )]]);
    assert_eq!(
        check(chain.refused(&[vec![ops_ev(&[k()], &[modify(0, 1, P1, 2_000_000)])]])),
        Check::KeptWithoutFills { pos: Pos(1) }
    );
    chain.ok(&[vec![buy(1, 500_000)]]);
    let out = chain.ok(&[vec![ops_ev(&[k()], &[modify(0, 1, P1, 1_500_000)])]]);
    let rows: Vec<_> = out
        .rows
        .order_events
        .iter()
        .map(|row| (row.kind, row.seq, row.fee, row.refund, row.escrow))
        .collect();
    assert_eq!(
        rows,
        vec![
            (
                OrderEventKind::Claim,
                0,
                U256::from(150u8),
                U256::ZERO,
                U256::ZERO
            ),
            (
                OrderEventKind::Modify,
                1,
                U256::ZERO,
                U256::ZERO,
                U256::ZERO
            ),
        ]
    );
    let record = chain
        .state
        .book()
        .position((MarketId(1), VersionNo(1), Pos(1)))
        .unwrap();
    // Kept: the same tick, the stored amount not above the open one: the queue ordinal stays the Placed's.
    assert_eq!(
        (record.queue.unwrap().block, record.modifications),
        (101, 1)
    );
    assert_eq!(record.tick, Tick(P1));
}

/// Spec: EVENTS 4.10, 4.9 (since v1-core 8ae05c4: a MODIFY that keeps its order is exempt from minQuote, its
/// stored amount above 0; another new order is not); OI 1.2 (minQuote 1,000,000 at P = 1)
#[test]
fn a_kept_modify_is_exempt_from_min_quote() {
    let mut chain = listed();
    chain.ok(&[vec![placed(
        alice(),
        Word::new(P1, false, 2_000_000, 1).word(),
    )]]);
    chain.ok(&[vec![buy(1, 1_500_000)]]);
    // 500,000 left open at P = 1, worth 500,000: kept as it is, it rests on.
    assert_eq!(
        check(chain.refused(&[vec![ops_ev(&[k()], &[modify(0, 1, P1, 400_000)])]])),
        Check::BelowMinQuote {
            stored: U256::from(400_000u32),
            tick: Tick(P1),
            min_quote: U256::from(1_000_000u32)
        }
    );
    chain.ok(&[vec![ops_ev(&[k()], &[modify(0, 1, P1, 500_000)])]]);
    let record = chain
        .state
        .book()
        .position((MarketId(1), VersionNo(1), Pos(1)))
        .unwrap();
    assert_eq!(
        (record.open, record.modifications),
        (U256::from(500_000u32), 1)
    );
    // Filled whole: open 0, its fills unclaimed. Kept at its tick with nothing stores nothing.
    chain.ok(&[vec![buy(1, 500_000)]]);
    assert_eq!(
        check(chain.refused(&[vec![ops_ev(&[k()], &[modify(0, 1, P1, 0)])]])),
        Check::KeptEmpty { tick: Tick(P1) }
    );
}

/// Spec: EVENTS 4.10 (words: a C names its own version, a word naming nothing is refused when an op uses it; PLACE
/// only in the current version; CLAIM needs fills; DEPOSIT a registered token)
#[test]
fn ops_checks() {
    let mut chain = listed();
    let fee = Config {
        fee_ppm: 500,
        ..config(1, 2)
    };
    chain.ok(&[vec![market_config_set(1, 2, fee.word())]]);
    let v1 = config(1, 1).word();
    assert_eq!(
        check(chain.refused(&[vec![ops_ev(&[v1], &[place(0, P1, false, 2_000_000, 1)])]])),
        Check::NotCurrentVersion {
            version: VersionNo(1),
            current: VersionNo(2)
        }
    );
    let nothing = Config {
        fee_ppm: 999,
        ..config(1, 1)
    }
    .word();
    assert_eq!(
        check(chain.refused(&[vec![ops_ev(
            &[k(), nothing],
            &[place(1, P1, false, 2_000_000, 1)]
        )]])),
        Check::UnknownWord { index: 1 }
    );
    // An unused word naming nothing is no error.
    chain.ok(&[vec![ops_ev(
        &[nothing, k()],
        &[place(1, P2, false, 2_000_000, 1)],
    )]]);
    let record = chain
        .state
        .book()
        .position((MarketId(1), VersionNo(2), Pos(1)))
        .unwrap();
    assert_eq!(record.tick, Tick(P2));
    assert_eq!(
        check(chain.refused(&[vec![ops_ev(&[k()], &[claim(0, 1)])]])),
        Check::NothingUnclaimed { pos: Pos(1) }
    );
    assert_eq!(
        check(chain.refused(&[vec![ops_ev(&[k()], &[deposit(9, 1)])]])),
        Check::UnknownToken {
            token_id: TokenId(9)
        }
    );
}

/// Spec: EVENTS 4.10 (the stream is one event: an op that fails undoes the ops before it); CONTRIBUTING R10
#[test]
fn a_failing_op_undoes_the_stream() {
    let mut chain = listed();
    let error = chain.refused(&[vec![ops_ev(
        &[k()],
        &[
            place(0, P1, false, 2_000_000, 1),
            place(0, P1, false, 2_000_000, 1),
        ],
    )]]);
    assert_eq!(check(error), Check::PositionLive { pos: Pos(1) });
    assert!(
        chain
            .state
            .book()
            .position((MarketId(1), VersionNo(1), Pos(1)))
            .is_none()
    );
}
