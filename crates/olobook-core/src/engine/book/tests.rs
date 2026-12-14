//! A side's orders and the depth (STATE.md 5.1 queue order; BACKEND_API 2), on books built through the reducer.

use alloy_primitives::U256;

use super::*;
use crate::derived::fixtures::{clone, owner, with_clone};
use crate::engine::fixtures::*;
use crate::state::test_support::logs::*;

fn u(v: u64) -> U256 {
    U256::from(v)
}

const ALL: SideFilter = SideFilter {
    version: None,
    resting: true,
    crossing: false,
};

/// Spec: STATE 3 (each side's levels best first), 5.1 (a level's orders in queue order: the older first); OLO_INDEXING
/// 6 ("list that version's resting orders on the consumed side best price first")
#[test]
fn a_side_is_best_first_and_each_tick_in_queue_order() {
    let mut chain = market(50);
    rest(&mut chain, bob(), ASK + 10, false, u(1_000), 1);
    rest(&mut chain, alice(), ASK, false, u(2_000), 2);
    rest(&mut chain, bob(), ASK, false, u(3_000), 3);
    rest(&mut chain, bob(), BID, true, u(4_000), 4);
    let view = Overlay::new(&chain.state);
    let asks: Vec<_> = side(&view, MarketId(1), false, ALL)
        .iter()
        .map(|o| (o.order.tick.0, o.order.open))
        .collect();
    // Position 2 rested before position 3 at the same tick: it is first.
    assert_eq!(asks, vec![(ASK, 2_000), (ASK, 3_000), (ASK + 10, 1_000)]);
    let bids = side(&view, MarketId(1), true, ALL);
    assert_eq!((bids.len(), bids[0].order.owner), (1, bob()));
}

/// Spec: BACKEND_API 2 (`GET depth`: resting orders of every version at their ticks, levels best first, `limit` levels
/// a side)
#[test]
fn depth_sums_each_tick() {
    let mut chain = market(50);
    rest(&mut chain, bob(), ASK, false, u(2_000), 1);
    rest(&mut chain, alice(), ASK, false, u(3_000), 2);
    rest(&mut chain, bob(), ASK + 1, false, u(7), 3);
    rest(&mut chain, bob(), BID, true, u(4_000), 4);
    rest(&mut chain, bob(), BID - 1, true, u(5), 5);
    let view = Overlay::new(&chain.state);
    let d = depth(&view, &[MarketId(1)], false, 100).unwrap();
    assert_eq!(d.asks, vec![(Tick(ASK), u(5_000)), (Tick(ASK + 1), u(7))]);
    assert_eq!(d.bids, vec![(Tick(BID), u(4_000)), (Tick(BID - 1), u(5))]);
    let top = depth(&view, &[MarketId(1)], false, 1).unwrap();
    assert_eq!((top.asks.len(), top.bids.len()), (1, 1));
}

/// Spec: OLO_INDEXING 2 (a pool word's owner field is "the maker's whole address, so no other address can act on the
/// order"), 1.5 (a batch slot is its maker's own, its storage keyed by the maker); EVENTS 1.4 (a registered clone's
/// rows keep the address the chain logged as `maker` and the clone's owner as `owner`, its attribution); v1-core
/// `OloTypes` (PoolWord: owner 96-255; `batchSlot(c, maker, slot)`)
#[test]
fn a_clones_orders_name_the_clone_as_maker_and_its_owner_as_owner() {
    let mut chain = market(50);
    with_clone(&mut chain);
    rest(&mut chain, clone(), ASK, false, u(1_000), 1);
    post(
        &mut chain,
        clone(),
        7,
        [Some((BID, true, u(2_000))), None, None, None],
    );
    let view = Overlay::new(&chain.state);
    let ask = side(&view, MarketId(1), false, ALL)[0];
    assert_eq!(
        (ask.maker(), ask.order.maker, ask.order.owner),
        (clone(), clone(), owner())
    );
    let bid = side(&view, MarketId(1), true, ALL)[0];
    assert_eq!(
        (bid.maker(), bid.order.maker, bid.order.owner),
        (clone(), clone(), owner())
    );
}
