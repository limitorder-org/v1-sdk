//! The orders that a view rests and their queue (STATE.md 5.1; OLO_ROUTER "Flips"), on a chain with no order.

use alloy_primitives::U256;

use super::*;
use crate::engine::book::{SideFilter, side};
use crate::engine::fixtures::market;
use crate::state::OrderKey;
use crate::state::test_support::logs::bob;

fn at(pos: u32) -> PositionKey {
    (MarketId(1), VersionNo(1), Pos(pos))
}

fn bid(open: u32) -> SimOrder {
    SimOrder {
        maker: bob(),
        owner: bob(),
        is_bid: true,
        tick: Tick(30_000_000),
        q: 0,
        open,
    }
}

/// Spec: STATE 5.1 (a level in queue order, the older first; a place in a position that held an order is a new one);
/// OLO_ROUTER "Flips" (a flip that reverts is undone)
#[test]
fn orders_rest_in_the_order_they_came() {
    let chain = market(50);
    let mut view = Overlay::new(&chain.state);
    let queue = |view: &Overlay<'_>| {
        let rested: Vec<u32> = view.rested().map(|((_, _, pos), _)| pos.0).collect();
        let filter = SideFilter {
            version: None,
            resting: true,
            crossing: false,
        };
        let level = side(view, MarketId(1), true, filter).into_iter();
        let level: Vec<OrderKey> = level.map(|order| order.key).collect();
        let keys = rested.iter().map(|pos| OrderKey::Pool(at(*pos)));
        assert_eq!(level, keys.collect::<Vec<_>>());
        rested
    };
    for pos in [9, 2, 5, 7] {
        view.rest_pool(at(pos), bid(pos));
    }
    assert_eq!(queue(&view), [9, 2, 5, 7]);
    // One again in its position is the newest, and one that ended is gone.
    view.rest_pool(at(2), bid(20));
    view.end_pool(at(5));
    assert_eq!(queue(&view), [9, 7, 2]);
    // What a call did before it failed is undone, each order in its turn again.
    let failed = view.attempt(|view| {
        view.rest_pool(at(9), bid(1));
        view.rest_pool(at(3), bid(1));
        view.end_pool(at(7));
        Err::<(), ()>(())
    });
    assert!(failed.is_err());
    assert_eq!(queue(&view), [9, 7, 2]);
    assert_eq!(view.pool(at(9)), Some(bid(9)));
    view.rest_pool(at(1), bid(1));
    assert_eq!(queue(&view), [9, 7, 2, 1]);
    assert_eq!(view.pool_unclaimed(at(1)), U256::ZERO);
}
