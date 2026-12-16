//! Crossing classes and queue order (STATE.md 5.1, 5.2; OLO_INDEXING 7): arrivals against the resting tops, the
//! release rule, equal ticks, arrivals of one event in queue order, and the views that hold them (STATE.md 3). P1 is
//! tick 34,200,000 (P = 1), P15 34,250,000 (P = 1.5), P2 34,300,000 (P = 2).

use alloy_primitives::U256;

use super::logs::*;
use super::market::listed;
use super::pool::{P1, P2, buy};
use crate::protocol::ids::{MarketId, Pos, Tick, VersionNo};

const P15: u32 = 34_250_000;

fn class(chain: &Chain, pos: u32) -> Option<bool> {
    chain
        .state
        .book()
        .position((MarketId(1), VersionNo(1), Pos(pos)))
        .unwrap()
        .crossing
}

fn ask(pos: u32, tick: u32) -> Ev {
    placed(alice(), Word::new(tick, false, 2_000_000, pos).word())
}

fn bid(pos: u32, tick: u32) -> Ev {
    placed(bob(), Word::new(tick, true, 2_000_000, pos).word())
}

/// Spec: STATE 5.2 (a bid above the resting ask arrives crossing; once the ask leaves, the release rule rests it);
/// STATE 3 (the level holds it by class)
#[test]
fn a_crossing_bid_rests_when_the_ask_leaves() {
    let mut chain = listed();
    chain.ok(&[vec![ask(1, P1)]]);
    chain.ok(&[vec![bid(2, P2)]]);
    assert_eq!(
        (class(&chain, 1), class(&chain, 2)),
        (Some(false), Some(true))
    );
    let top = chain
        .state
        .levels(MarketId(1), true)
        .next()
        .map(|((_, _, tick), level)| (*tick, level.crossing.len(), level.resting.len()));
    assert_eq!(top, Some((Tick(P2), 1, 0)));
    chain.ok(&[vec![cancelled(
        alice(),
        Word::new(P1, false, 2_000_000, 1).word(),
    )]]);
    assert_eq!(class(&chain, 2), Some(false));
}

/// Spec: STATE 5.2 (a release needs the crossing order to cross no resting opposite order: a worse resting ask still
/// holds it crossing)
#[test]
fn a_remaining_ask_holds_the_bid_crossing() {
    let mut chain = listed();
    chain.ok(&[vec![ask(1, P1), ask(2, P15)]]);
    chain.ok(&[vec![bid(3, P2)]]);
    chain.ok(&[vec![cancelled(
        alice(),
        Word::new(P1, false, 2_000_000, 1).word(),
    )]]);
    assert_eq!(class(&chain, 3), Some(true));
    chain.ok(&[vec![cancelled(
        alice(),
        Word::new(P15, false, 2_000_000, 2).word(),
    )]]);
    assert_eq!(class(&chain, 3), Some(false));
}

/// Spec: STATE 5.2 ("Equal ticks never cross")
#[test]
fn equal_ticks_never_cross() {
    let mut chain = listed();
    chain.ok(&[vec![ask(1, P1)]]);
    chain.ok(&[vec![bid(2, P1)]]);
    assert_eq!(
        (class(&chain, 1), class(&chain, 2)),
        (Some(false), Some(false))
    );
}

/// Spec: STATE 5.2 (each arrival is classified against the tops the orders before it left: a bid placed first rests,
/// an ask below it placed after it crosses, and the other way round); 5.1 (the placement's ordinal is the queue)
#[test]
fn the_later_arrival_is_the_crossing_one() {
    let mut chain = listed();
    chain.ok(&[vec![bid(1, P2), ask(2, P1)]]);
    assert_eq!(
        (class(&chain, 1), class(&chain, 2)),
        (Some(false), Some(true))
    );
    let mut reversed = listed();
    reversed.ok(&[vec![ask(2, P1), bid(1, P2)]]);
    assert_eq!(
        (class(&reversed, 1), class(&reversed, 2)),
        (Some(true), Some(false))
    );
}

/// Spec: STATE 5.2 (a live record with open 0 and fills unclaimed keeps its class but leaves the book); STATE 3
#[test]
fn a_filled_order_keeps_its_class_out_of_the_book() {
    let mut chain = listed();
    chain.ok(&[vec![ask(1, P1)]]);
    chain.ok(&[vec![buy(1, 2_000_000)]]);
    assert_eq!(class(&chain, 1), Some(false));
    assert!(chain.state.levels(MarketId(1), false).next().is_none());
    let record = chain
        .state
        .book()
        .position((MarketId(1), VersionNo(1), Pos(1)))
        .unwrap();
    assert_eq!(
        (record.open, record.unclaimed),
        (U256::ZERO, U256::from(2_000_000u32))
    );
    assert_eq!(chain.state.owned(alice()).count(), 1);
}
