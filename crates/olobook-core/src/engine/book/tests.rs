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

/// Spec: BACKEND_API 2 (`GET depth`: resting orders at their ticks, levels best first, `limit` levels a side);
/// OLO_INDEXING 6 ("Versions": a take fills one version, so one version's levels are its own orders alone)
#[test]
fn one_versions_depth_holds_its_orders_alone() {
    let mut chain = market(50);
    rest(&mut chain, bob(), ASK, false, u(2_000), 1);
    rest(&mut chain, bob(), BID, true, u(4_000), 2);
    // Version 2 at 100 ppm, its own ask at the same tick and a bid one tick lower.
    let v2 = crate::derived::fixtures::market_config(1, 1, 2, 100);
    let v2 = crate::state::test_support::logs::Config { version: 2, ..v2 };
    chain.ok(&[vec![market_config_set(1, 2, v2.word())]]);
    chain.ok(&[vec![placed(
        alice(),
        maker_word(ASK, false, u(3_000), 1, 2),
    )]]);
    chain.ok(&[vec![placed(alice(), maker_word(BID - 1, true, u(5), 2, 2))]]);
    let view = Overlay::new(&chain.state);
    let v1 = depth_of_version(&view, MarketId(1), VersionNo(1), false, 100).unwrap();
    assert_eq!(v1.asks, vec![(Tick(ASK), u(2_000))]);
    assert_eq!(v1.bids, vec![(Tick(BID), u(4_000))]);
    let v2 = depth_of_version(&view, MarketId(1), VersionNo(2), false, 100).unwrap();
    assert_eq!(v2.asks, vec![(Tick(ASK), u(3_000))]);
    assert_eq!(v2.bids, vec![(Tick(BID - 1), u(5))]);
    // Every version's: the two asks at one level.
    let all = depth(&view, &[MarketId(1)], false, 100).unwrap();
    assert_eq!(all.asks, vec![(Tick(ASK), u(5_000))]);
    assert_eq!(all.bids, vec![(Tick(BID), u(4_000)), (Tick(BID - 1), u(5))]);
    // A version without orders, or one the market does not have, has no levels.
    assert_eq!(
        depth_of_version(&view, MarketId(1), VersionNo(3), false, 100),
        Ok(Depth::default())
    );
    // `limit` levels a side.
    let top = depth_of_version(&view, MarketId(1), VersionNo(2), false, 0).unwrap();
    assert_eq!(top, Depth::default());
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

/// JIT levels on market 1 of the derived fixtures (300 ppm; P1 is P = 1, P2 is P = 2): the clone of `owner()`, its
/// strategy enabled with no minimum and seated with claim, amend and place on every market.
mod jit_levels {
    use alloy_primitives::{Address, U256};

    use crate::derived::fixtures::*;
    use crate::engine::book::*;
    use crate::state::test_support::logs::*;
    use crate::state::test_support::periphery_logs::*;

    fn u(v: u64) -> U256 {
        U256::from(v)
    }

    /// The clone's leg `(tick, is_bid, amount, pos)` placed by the book.
    fn leg(tick: u32, is_bid: bool, amount: u64, pos: u32) -> (Address, Ev) {
        by(
            book(),
            placed(clone(), Word::new(tick, is_bid, amount, pos).word()),
        )
    }

    /// A pair of market 1 version 1 from P1 to P2.
    fn pair(bid_pos: u32, ask_pos: u32) -> Pair {
        Pair {
            bid_pos,
            ask_pos,
            bid_tick: P1,
            ask_tick: P2,
            market: 1,
            version: 1,
        }
    }

    /// Spec: ALGORITHMS 7.3 (a flip-pending leg's fill shown as a JIT order on O's side at O's tick in the market's
    /// current version, of size `n − o`: for a filled ask `n` the largest bid `quoteDown(r.unclaimed, r's tick) +
    /// quoteDown(o, O's tick)` buys, for a filled bid `n = o + r.unclaimed`; each leg judged on its own, so a pair
    /// whose two legs both filled has two), 2 (JIT orders are part of no book)
    #[test]
    fn the_jit_levels_sum_the_flip_pending_legs_per_tick() {
        let mut chain = listed();
        with_clone(&mut chain);
        chain
            .block_from(&[vec![
                by(strategy(), policy_set(true, 0)),
                by(clone(), seat(u64::MAX, 8 | 2 | 1, true)),
            ]])
            .unwrap();
        chain
            .block_from(&[vec![
                leg(P1, true, 2_000_000, 1),
                leg(P2, false, 2_000_000, 2),
                leg(P1, true, 1_000_000, 3),
                leg(P2, false, 1_000_000, 4),
                by(strategy(), pair_set(1, pair(1, 2))),
                by(strategy(), pair_set(2, pair(3, 4))),
            ]])
            .unwrap();
        assert_eq!(
            jit_depth(&chain.state, &[MarketId(1)], 10),
            Ok(Depth::default())
        );
        // Pair 1's ask filled 1,000,000 at P = 2: its flip buys a bid of 2,000,000 + 2,000,000 at P = 1, n = 4,000,000
        // over o = 2,000,000.
        take(&mut chain, bob(), true, 2, 1_000_000, 2_000_000, 600);
        // Pair 2's ask filled 500,000: n = 1,000,000 + 1,000,000 over o = 1,000,000.
        take(&mut chain, bob(), true, 4, 500_000, 1_000_000, 300);
        // Pair 2's bid filled 400,000 at P = 1: its flip grows the ask from o = 500,000 to 900,000. The ask leg stays
        // flip-pending against the bid as it is now: n = 1,000,000 + 600,000 over o = 600,000.
        take(&mut chain, bob(), false, 3, 400_000, 400_000, 120);
        let levels = jit_depth(&chain.state, &[MarketId(1)], 10).unwrap();
        assert_eq!(
            levels,
            Depth {
                bids: vec![(Tick(P1), u(2_000_000 + 1_000_000))],
                asks: vec![(Tick(P2), u(400_000))],
            }
        );
        // `limit` levels a side; another market's pairs are not the market's.
        assert_eq!(
            jit_depth(&chain.state, &[MarketId(1)], 0),
            Ok(Depth::default())
        );
        assert_eq!(
            jit_depth(&chain.state, &[MarketId(2)], 10),
            Ok(Depth::default())
        );
        // None of it is in the book's depth: the bids there are the legs' open amounts, 2,000,000 and 600,000.
        let book = depth(&Overlay::new(&chain.state), &[MarketId(1)], false, 10).unwrap();
        assert_eq!(book.bids, vec![(Tick(P1), u(2_600_000))]);
    }
}
