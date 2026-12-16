//! A side's orders and the depth (STATE.md 5.1 queue order; BACKEND_API 2), its levels' orders and their bound, on
//! books built through the reducer.

use alloy_primitives::U256;

use super::*;
use crate::derived::fixtures::{clone, market_config, owner, with_clone};
use crate::engine::fixtures::*;
use crate::protocol::ids::{Pos, Slot};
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

/// A book order of a level, `quantity` base wei.
fn order(key: OrderKey, maker: Address, owner: Address, quantity: u64) -> LevelOrder {
    LevelOrder {
        key,
        maker,
        owner,
        quantity: u(quantity),
    }
}

/// Market 1's pool order of `version` at `pos`.
fn pool(version: u16, pos: u32) -> OrderKey {
    OrderKey::Pool((MarketId(1), VersionNo(version), Pos(pos)))
}

/// Market 1 with asks of version 1 at ASK: Bob's at position 3, Alice's at 1, the clone's at 4, Bob's sub-order at
/// index 0 of his slot 7, Alice's at index 0 of hers, Bob's at index 1 of his slot 3; version 2's (100 ppm) Alice's at
/// its position 1; Bob's ask at ASK + 1, position 2, and his bid at BID, position 5.
fn mixed_book() -> Chain {
    let mut chain = market(50);
    with_clone(&mut chain);
    rest(&mut chain, bob(), ASK, false, u(2_000), 3);
    rest(&mut chain, alice(), ASK, false, u(3_000), 1);
    rest(&mut chain, clone(), ASK, false, u(800), 4);
    rest(&mut chain, bob(), ASK + 1, false, u(9), 2);
    rest(&mut chain, bob(), BID, true, u(40), 5);
    post(
        &mut chain,
        bob(),
        7,
        [Some((ASK, false, u(500))), None, None, None],
    );
    post(
        &mut chain,
        alice(),
        7,
        [Some((ASK, false, u(600))), None, None, None],
    );
    post(
        &mut chain,
        bob(),
        3,
        [None, Some((ASK, false, u(70))), None, None],
    );
    let v2 = Config {
        version: 2,
        ..market_config(1, 1, 2, 100)
    };
    chain.ok(&[vec![market_config_set(1, 2, v2.word())]]);
    chain.ok(&[vec![placed(
        alice(),
        maker_word(ASK, false, u(4_000), 1, 2),
    )]]);
    chain
}

/// Spec: BACKEND_API 2 (`GET depth`: resting orders of every version at their ticks, levels best first; with `orders`,
/// a level's orders by market, version and kind, pool orders first, then position, a sub-order's slot and index, their
/// quantities summing to the level's amount); STATE 5.1 (an order's identity: a pool position, or a batch slot's index,
/// the slot its maker's); EVENTS 1.4 (an order's owner: a registered clone's owner, else its maker)
#[test]
fn a_levels_orders_sum_to_it_by_market_version_kind_and_position() {
    let chain = mixed_book();
    let view = Overlay::new(&chain.state);
    let sub =
        |maker, slot, index| OrderKey::Batch((MarketId(1), VersionNo(1), maker, Slot(slot)), index);
    let listed = depth_with_orders(&view, &[MarketId(1)], false, 10, 100).unwrap();
    // Version 1's pool orders by position, its sub-orders by slot and index (Alice's 0x11.. before Bob's 0x22.. in
    // slot 7), then version 2's: 3,000 + 2,000 + 800 + 70 + 600 + 500 + 4,000.
    let at_ask = vec![
        order(pool(1, 1), alice(), alice(), 3_000),
        order(pool(1, 3), bob(), bob(), 2_000),
        order(pool(1, 4), clone(), owner(), 800),
        order(sub(bob(), 3, 1), bob(), bob(), 70),
        order(sub(alice(), 7, 0), alice(), alice(), 600),
        order(sub(bob(), 7, 0), bob(), bob(), 500),
        order(pool(2, 1), alice(), alice(), 4_000),
    ];
    assert_eq!(
        listed,
        DepthWithOrders {
            bids: vec![LevelWithOrders {
                tick: Tick(BID),
                amount: u(40),
                orders: vec![order(pool(1, 5), bob(), bob(), 40)],
            }],
            asks: vec![
                LevelWithOrders {
                    tick: Tick(ASK),
                    amount: u(10_970),
                    orders: at_ask,
                },
                LevelWithOrders {
                    tick: Tick(ASK + 1),
                    amount: u(9),
                    orders: vec![order(pool(1, 2), bob(), bob(), 9)],
                },
            ],
        }
    );
    // Each level's quantities sum to its amount, and the levels are `depth`'s.
    for level in listed.bids.iter().chain(&listed.asks) {
        let sum = level
            .orders
            .iter()
            .fold(U256::ZERO, |sum, o| sum + o.quantity);
        assert_eq!(sum, level.amount);
    }
    assert_eq!(Ok(listed.levels()), depth(&view, &[MarketId(1)], false, 10));
    // One version's: its orders alone, at `depth_of_version`'s levels.
    let one =
        depth_of_version_with_orders(&view, MarketId(1), VersionNo(2), false, 10, 100).unwrap();
    assert_eq!(
        one,
        DepthWithOrders {
            bids: vec![],
            asks: vec![LevelWithOrders {
                tick: Tick(ASK),
                amount: u(4_000),
                orders: vec![order(pool(2, 1), alice(), alice(), 4_000)],
            }],
        }
    );
    assert_eq!(
        Ok(one.levels()),
        depth_of_version(&view, MarketId(1), VersionNo(2), false, 10)
    );
}

/// Spec: BACKEND_API 2 (`GET depth`: a pair's markets merged when asked; with `orders`, a level's orders by market
/// first)
#[test]
fn merged_markets_list_a_levels_orders_market_by_market() {
    let mut chain = market(50);
    chain.ok(&[vec![market_listed(
        2,
        base_token(),
        quote_token(),
        market_config(2, 1, 2, 50).word(),
    )]]);
    let ask = Word {
        market: 2,
        ..Word::new(ASK, false, 2_000, 1)
    };
    chain.ok(&[vec![placed(bob(), ask.word())]]);
    rest(&mut chain, alice(), ASK, false, u(1_000), 1);
    let view = Overlay::new(&chain.state);
    let merged = depth_with_orders(&view, &[MarketId(2), MarketId(1)], false, 10, 100).unwrap();
    let in_two = OrderKey::Pool((MarketId(2), VersionNo(1), Pos(1)));
    assert_eq!(
        merged.asks,
        vec![LevelWithOrders {
            tick: Tick(ASK),
            amount: u(3_000),
            orders: vec![
                order(pool(1, 1), alice(), alice(), 1_000),
                order(in_two, bob(), bob(), 2_000),
            ],
        }]
    );
}

/// Spec: BACKEND_API 2 (`GET depth` with `orders`: a side lists at most a number of orders, its levels ending before the
/// first whose orders would pass it; `limit` levels a side)
#[test]
fn a_side_ends_before_the_level_whose_orders_would_pass_the_bound() {
    let mut chain = market(50);
    // Asks of two, one and two orders, best first; one bid.
    for (tick, pos) in [(ASK, 1), (ASK, 2), (ASK + 1, 3), (ASK + 2, 4), (ASK + 2, 5)] {
        rest(&mut chain, bob(), tick, false, u(1_000), pos);
    }
    rest(&mut chain, alice(), BID, true, u(1_000), 6);
    let view = Overlay::new(&chain.state);
    let counts = |levels: &[LevelWithOrders<LevelOrder>]| -> Vec<usize> {
        levels.iter().map(|l| l.orders.len()).collect()
    };
    // The bound, and the orders of each ask level and bid level listed.
    let expected: [(usize, Vec<usize>, Vec<usize>); 7] = [
        (0, vec![], vec![]),
        (1, vec![], vec![1]),
        (2, vec![2], vec![1]),
        (3, vec![2, 1], vec![1]),
        (4, vec![2, 1], vec![1]),
        (5, vec![2, 1, 2], vec![1]),
        (6, vec![2, 1, 2], vec![1]),
    ];
    for (max_orders, asks, bids) in expected {
        let listed = depth_with_orders(&view, &[MarketId(1)], false, 10, max_orders).unwrap();
        assert_eq!(
            (counts(&listed.asks), counts(&listed.bids)),
            (asks, bids),
            "{max_orders} orders a side"
        );
    }
    // `limit` levels a side, whatever the bound.
    let top = depth_with_orders(&view, &[MarketId(1)], false, 1, 100).unwrap();
    assert_eq!((counts(&top.asks), counts(&top.bids)), (vec![2], vec![1]));
    // One version's, the same bound; the levels kept are `depth`'s first.
    let v1 = depth_of_version_with_orders(&view, MarketId(1), VersionNo(1), false, 10, 4).unwrap();
    assert_eq!(counts(&v1.asks), vec![2, 1]);
    assert_eq!(
        Ok(v1.levels().asks),
        depth(&view, &[MarketId(1)], false, 2).map(|d| d.asks)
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

    /// The clone's pairs 1 (positions 1 and 2, 2,000,000 base wei a leg) and 2 (3 and 4, 1,000,000 a leg), from P1 to
    /// P2, neither filled.
    fn paired() -> Chain {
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
        chain
    }

    /// Bob's takes of three of the pairs' legs.
    fn filled(chain: &mut Chain) {
        // Pair 1's ask filled 1,000,000 at P = 2: its flip buys a bid of 2,000,000 + 2,000,000 at P = 1, n = 4,000,000
        // over o = 2,000,000.
        take(chain, bob(), true, 2, 1_000_000, 2_000_000, 600);
        // Pair 2's ask filled 500,000: n = 1,000,000 + 1,000,000 over o = 1,000,000.
        take(chain, bob(), true, 4, 500_000, 1_000_000, 300);
        // Pair 2's bid filled 400,000 at P = 1: its flip grows the ask from o = 500,000 to 900,000. The ask leg stays
        // flip-pending against the bid as it is now: n = 1,000,000 + 600,000 over o = 600,000.
        take(chain, bob(), false, 3, 400_000, 400_000, 120);
    }

    /// Spec: ALGORITHMS 7.3 (a flip-pending leg's fill shown as a JIT order on O's side at O's tick in the market's
    /// current version, of size `n − o`: for a filled ask `n` the largest bid `quoteDown(r.unclaimed, r's tick) +
    /// quoteDown(o, O's tick)` buys, for a filled bid `n = o + r.unclaimed`; each leg judged on its own, so a pair
    /// whose two legs both filled has two), 2 (JIT orders are part of no book)
    #[test]
    fn the_jit_levels_sum_the_flip_pending_legs_per_tick() {
        let mut chain = paired();
        assert_eq!(
            jit_depth(&chain.state, &[MarketId(1)], 10),
            Ok(Depth::default())
        );
        filled(&mut chain);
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

    /// Spec: ALGORITHMS 7.3 (each flip-pending leg's JIT order: its clone, its pair, of size `n − o`, on O's side at
    /// O's tick; the sizes as `the_jit_levels_sum_the_flip_pending_legs_per_tick` works them out); EVENTS 1.4 (a
    /// clone's owner); BACKEND_API 2 (`GET depth` with `orders`: a JIT level's JIT orders by market, clone, then pair
    /// id, their sizes summing to the level's amount; a side ends before the first level whose orders would pass the
    /// bound)
    #[test]
    fn the_jit_levels_orders_are_the_flip_pending_legs_jit_orders() {
        let mut chain = paired();
        filled(&mut chain);
        let jit = |pair_id, quantity| JitLevelOrder {
            market: MarketId(1),
            clone: clone(),
            owner: owner(),
            pair_id,
            quantity: u(quantity),
        };
        let listed = jit_depth_with_orders(&chain.state, &[MarketId(1)], 10, 10).unwrap();
        assert_eq!(
            listed,
            DepthWithOrders {
                bids: vec![LevelWithOrders {
                    tick: Tick(P1),
                    amount: u(3_000_000),
                    orders: vec![jit(1, 2_000_000), jit(2, 1_000_000)],
                }],
                asks: vec![LevelWithOrders {
                    tick: Tick(P2),
                    amount: u(400_000),
                    orders: vec![jit(2, 400_000)],
                }],
            }
        );
        // Its levels are `jit_depth`'s.
        assert_eq!(
            Ok(listed.levels()),
            jit_depth(&chain.state, &[MarketId(1)], 10)
        );
        // One order a side: the bid level's two pass it, the ask level's one does not.
        let one = jit_depth_with_orders(&chain.state, &[MarketId(1)], 10, 1).unwrap();
        assert_eq!((one.bids, one.asks.len()), (vec![], 1));
        // `limit` levels a side; another market's pairs are not the market's.
        let none = jit_depth_with_orders(&chain.state, &[MarketId(1)], 0, 10).unwrap();
        assert!(none.bids.is_empty() && none.asks.is_empty());
        let other = jit_depth_with_orders(&chain.state, &[MarketId(2)], 10, 10).unwrap();
        assert!(other.bids.is_empty() && other.asks.is_empty());
    }
}
