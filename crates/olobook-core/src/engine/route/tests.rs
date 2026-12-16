//! Route search (OLO_ROUTER Routes) on two markets of the same tokens (ids 1 and 2, 6 decimals, 50 ppm), each with one ask.

use alloy_primitives::{Address, U256};

use super::*;
use crate::derived::fixtures::{clone, owner, with_clone};
use crate::engine::fixtures::*;
use crate::protocol::take_list::{ListItem, TakeList};
use crate::state::test_support::logs::*;

fn u(v: u64) -> U256 {
    U256::from(v)
}

/// Market 1 with an ask of 1,000,000 at P 2.34567 (position 1); market 2, the same tokens at 50 ppm, with an ask of
/// 1,000,000 at P 2.34667 (position 1).
fn two_markets() -> Chain {
    let mut chain = market(50);
    rest(&mut chain, bob(), ASK, false, u(1_000_000), 1);
    let second = crate::derived::fixtures::market_config(2, 1, 2, 50);
    chain.ok(&[vec![market_listed(
        2,
        base_token(),
        quote_token(),
        second.word(),
    )]]);
    let id_bits: U256 = U256::from(u32::MAX) << 192usize;
    let word = (maker_word(ASK + 100, false, u(1_000_000), 1, 1) & !id_bits)
        | (U256::from(2u8) << 192usize);
    chain.ok(&[vec![placed(bob(), word)]]);
    chain
}

fn ctx() -> RouterContext {
    RouterContext {
        router: Address::repeat_byte(0x77),
        book: book(),
        weth: None,
        weth_address: None,
        sender: alice(),
        value: U256::ZERO,
        now: 0,
    }
}

fn request(amount_in: u64, min_gain_bps: u32) -> RouteRequest {
    RouteRequest {
        token_in: TokenId(2),
        token_out: TokenId(1),
        amount_in: u(amount_in),
        exclude: BTreeSet::new(),
        include_proprietary: false,
        intermediates: Vec::new(),
        max_split: 3,
        min_gain_bps,
        deadline: u64::MAX,
    }
}

/// Spec: OLO_ROUTER "Routes" (a split across versions or markets of A/B: explicit hops, the last auto, every hop
/// FROM_PAYER | TO_RECIPIENT; what the route delivered is the sum of their outputs); the route search's own rule (a
/// plan of more takes must beat the plan of fewer by `min_gain_bps`, 5 by default)
#[test]
fn a_split_that_delivers_more_comes_first() {
    let chain = two_markets();
    let view = Overlay::new(&chain.state);
    let plans = search(&view, &request(5_000_000, 5), &ctx()).unwrap();
    // Alone, each market's one ask delivers 1,000,000 base; split, both deliver 2,000,000.
    assert_eq!(
        (plans[0].takes, plans[0].outcome.received),
        (2, u(2_000_000))
    );
    // Market 1's ask costs 2,345,670 + ceil(117.28) = 2,345,788; market 2's 2,346,670 + ceil(117.33) = 2,346,788.
    assert_eq!(plans[0].outcome.charged, u(2_345_788 + 2_346_788));
    assert!(
        matches!(&plans[0].call, RouterCall::SwapRoute { hops, .. } if hops.len() == 2 && hops[1].take.amount.is_zero())
    );
    // The best single take: market 1's, the cheaper.
    let single = plans.iter().find(|p| p.takes == 1).unwrap();
    assert_eq!(
        (single.outcome.received, single.outcome.charged),
        (u(1_000_000), u(2_345_788))
    );
}

/// Spec: the route search's own rule (`min_gain_bps`, 5 by default, a configuration field here: a split delivering less
/// than that much more than one take ranks after it); OLO_ROUTER "How an SDK builds a swap" ("one take is swap;
/// anything else is swapRoute")
#[test]
fn a_split_below_the_gain_ranks_after_one_take() {
    let chain = two_markets();
    let view = Overlay::new(&chain.state);
    // 2,000,000 quote: market 1 alone buys floor(2,000,000 / (2.34567 × 1.00005)) units.
    let plans = search(&view, &request(2_000_000, 5), &ctx()).unwrap();
    assert_eq!(plans[0].takes, 1);
    assert!(matches!(plans[0].call, RouterCall::Swap(_)));
    // The 5,000,000 split delivers exactly 100% more: a bar of 10,000 bps admits it ("at least"), 10,001 does not.
    let plans = search(&view, &request(5_000_000, 10_000), &ctx()).unwrap();
    assert_eq!(plans[0].takes, 2);
    let plans = search(&view, &request(5_000_000, 10_001), &ctx()).unwrap();
    assert_eq!(plans[0].takes, 1);
}

/// Market 1: the clone of `owner()` (EVENTS 2.1) with an ask of 1,000,000 at P 2.34567 (position 1) and Bob's of
/// 1,000,000 at P 2.34617 (position 2); market 2, the same tokens at 50 ppm: the owner's own ask of 1,000,000 at P
/// 2.34667 (position 1).
fn a_clone_and_its_owner_on_two_markets() -> Chain {
    let mut chain = market(50);
    with_clone(&mut chain);
    rest(&mut chain, clone(), ASK, false, u(1_000_000), 1);
    rest(&mut chain, bob(), ASK + 50, false, u(1_000_000), 2);
    let second = crate::derived::fixtures::market_config(2, 1, 2, 50);
    chain.ok(&[vec![market_listed(
        2,
        base_token(),
        quote_token(),
        second.word(),
    )]]);
    let id_bits: U256 = U256::from(u32::MAX) << 192usize;
    let word = (maker_word(ASK + 100, false, u(1_000_000), 1, 1) & !id_bits)
        | (U256::from(2u8) << 192usize);
    chain.ok(&[vec![placed(owner(), word)]]);
    chain
}

/// Each hop's market id and the positions its list names.
fn hops_of(call: &RouterCall) -> Vec<(u32, Vec<u32>)> {
    let names = |c: U256, list: &TakeList| {
        let market = crate::protocol::config_word::ConfigWord::decode(c)
            .market_id
            .0;
        let pos = list
            .items()
            .filter_map(|i| match i {
                ListItem::Pool(e) => Some(e.pos.0),
                ListItem::Batch(_) => None,
            })
            .collect();
        (market, pos)
    };
    match call {
        RouterCall::Swap(s) => vec![names(s.c, &s.list)],
        RouterCall::SwapRoute { hops, .. } => hops.iter().map(|h| names(h.c, &h.list)).collect(),
        RouterCall::SwapWithPermit(..) | RouterCall::SwapRouteWithPermit { .. } => Vec::new(),
    }
}

/// Spec: TRANSACTIONS 3 ("Own orders": a take's list leaves out the orders of the request's maker by the address each
/// order's word holds; the wallet's other clones are other makers); OLO_ROUTER "Routes" (one take is `swap`);
/// OLO_INDEXING 3 (a buy's quote rounded up, its fee `ceil(sum × feePpm / 10^6)`)
#[test]
fn a_wallets_route_fills_its_clones_ask_and_leaves_its_own_out() {
    let chain = a_clone_and_its_owner_on_two_markets();
    let view = Overlay::new(&chain.state);
    let mut req = request(5_000_000, 5);
    req.exclude.insert(owner());
    let plans = search(&view, &req, &ctx()).unwrap();
    // Market 1 alone, one take of the clone's ask and Bob's: the exact sum 2,345,670 + 2,346,170 = 4,691,840 rounded
    // once, its fee ceil(234.592) = 235. The owner's own ask on market 2 is left out, so no split delivers more.
    assert_eq!(
        (
            plans[0].takes,
            plans[0].outcome.received,
            plans[0].outcome.charged
        ),
        (1, u(2_000_000), u(4_691_840 + 235))
    );
    assert_eq!(hops_of(&plans[0].call), vec![(1, vec![1, 2])]);
}

/// Spec: TRANSACTIONS 3 ("Own orders": through the clone, its own orders are the request's maker's and the wallet's
/// another maker's); OLO_ROUTER "Routes" (a split across markets: the last hop auto, what the route delivered the sum
/// of its hops'); the route search's own rule (a split must beat one take by `min_gain_bps`); OLO_INDEXING 3
#[test]
fn a_clones_route_leaves_its_own_ask_out_of_every_hop_and_of_the_split() {
    let chain = a_clone_and_its_owner_on_two_markets();
    let view = Overlay::new(&chain.state);
    let mut req = request(5_000_000, 5);
    req.exclude.insert(clone());
    let plans = search(&view, &req, &ctx()).unwrap();
    // Bob's ask on market 1 and the owner's on market 2, split, a take each: 2,346,170 + ceil(117.3085) = 2,346,288 and
    // 2,346,670 + ceil(117.3335) = 2,346,788.
    assert_eq!(
        (
            plans[0].takes,
            plans[0].outcome.received,
            plans[0].outcome.charged
        ),
        (2, u(2_000_000), u(2_346_288 + 2_346_788))
    );
    let hops = hops_of(&plans[0].call);
    assert!(hops.iter().all(|(m, pos)| *m != 1 || !pos.contains(&1)));
    assert!(hops.iter().any(|(m, pos)| *m == 2 && pos.contains(&1)));
}

/// Market 1: Bob's ask of 1,000,000 at P = 2 (position 1); market 2, the same tokens at 50 ppm: the clone's ask of
/// 1,000,000 at P = 1 (position 1) and its owner's own of 1,000,000 at P = 2.5 (position 2).
fn a_clones_cheapest_ask_on_the_second_market() -> Chain {
    use crate::derived::fixtures::{P1, P2, P25};
    let mut chain = market(50);
    with_clone(&mut chain);
    rest(&mut chain, bob(), P2, false, u(1_000_000), 1);
    let second = crate::derived::fixtures::market_config(2, 1, 2, 50);
    chain.ok(&[vec![market_listed(
        2,
        base_token(),
        quote_token(),
        second.word(),
    )]]);
    let id_bits: U256 = U256::from(u32::MAX) << 192usize;
    let on_two = |tick: u32, pos: u32| {
        (maker_word(tick, false, u(1_000_000), pos, 1) & !id_bits) | (U256::from(2u8) << 192usize)
    };
    chain.ok(&[vec![placed(clone(), on_two(P1, 1))]]);
    chain.ok(&[vec![placed(owner(), on_two(P25, 2))]]);
    chain
}

/// Spec: TRANSACTIONS 3 ("Own orders": through the clone its own ask is the request's maker's); OLO_ROUTER "Routes" (a
/// split allocates the input over the members' orders best net price first, as one merged book; its last hop takes
/// what is left of amountIn); OLO_INDEXING 3 (a quote-mode buy fills the most whole units its budget pays for,
/// `ceil(x × P) + ceil(x × P × feePpm / 10^6)`)
#[test]
fn a_clones_split_is_sized_without_its_own_ask() {
    let chain = a_clones_cheapest_ask_on_the_second_market();
    let view = Overlay::new(&chain.state);
    let mut req = request(3_000_000, 5);
    req.exclude.insert(clone());
    let plans = search(&view, &req, &ctx()).unwrap();
    // Bob's ask is the best the clone may take: 2,000,000 + ceil(100) = 2,000,100 to market 1, which buys it whole; the
    // other 999,900 to market 2, where the owner's ask at 2.5 gives x = 399,940 (999,850 + ceil(49.9925) = 999,900; one
    // more unit costs 999,853 + 50). Counting the clone's ask at P = 1 would send market 2 its 1,000,050 first and
    // leave market 1 999,950: 999,925 + 400,000.
    assert_eq!(
        (
            plans[0].takes,
            plans[0].outcome.received,
            plans[0].outcome.charged
        ),
        (2, u(1_000_000 + 399_940), u(3_000_000))
    );
}
