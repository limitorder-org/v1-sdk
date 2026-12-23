//! Pending flips as orders of a pick (TRANSACTIONS 3, "Flips") on the worked market at 50 ppm: Bob's ask of 5e12 at P
//! 2.34567, and pairs of the clone of `owner()` whose bid legs Bob filled, so that a flip of each adds that base to its
//! ask leg. A flip adds 70,000 gas to its order's 6,200, or 142,000 for a pair of an older version.

mod landing;

use super::*;
use crate::engine::gas::GasPrice;
use crate::engine::jit::{self, JitOrder, flips_of};
use crate::state::OrderKey;

const MILLION: u64 = 1_000_000;

fn at(num: u64, den: u64) -> Option<GasPrice> {
    GasPrice::new(u(num), u(den))
}

/// The market with Bob's ask in position 1, then `pairs`: each its ask leg's tick, the base its flip adds and what
/// already rests in the leg. Pair `i` has its legs in positions `100 i` and `100 i + 1`.
fn with_pairs(pairs: &[(u32, u64, u64)]) -> Chain {
    let mut chain = hosting(50);
    rest(&mut chain, bob(), ASK, false, u(5_000_000_000_000), 1);
    for (id, (tick, added, resting)) in (1u32..).zip(pairs) {
        pending_ask(&mut chain, id, (*tick, u(*added), u(*resting)), 100 * id);
    }
    chain
}

fn request(fixed: Fixed, gas: Option<GasPrice>, max_flips: u8) -> TakeRequest {
    let mut req = TakeRequest::new(MarketId(1), fixed, None);
    req.gas = gas;
    req.max_flips = max_flips;
    req
}

fn buy(chain: &Chain, base: u64, gas: Option<GasPrice>, max_flips: u8) -> TakeQuote {
    let req = request(Fixed::BaseOut(u(base)), gas, max_flips);
    quote(&Overlay::new(&chain.state), &req).unwrap()
}

fn pairs(q: &TakeQuote) -> Vec<u32> {
    q.flips.iter().map(|flip| flip.pair_id).collect()
}

/// Spec: TRANSACTIONS 3 ("Flips": to the pick, what a flip adds to its leg is an order of its own, at the leg's price,
/// with the flip's gas; "What an order adds": 70,000 more for an order a flip brings); BACKEND_API 3.3 (`flips`: the
/// pair, the strategy, the leg's tick and what the flip adds; `gas` with the flip's)
#[test]
fn a_flip_is_carried_when_it_saves_more_than_its_gas() {
    let chain = with_pairs(&[(ASK - 1_000, MILLION, 0)]);
    // A thousand ticks on 1,000,000 are 10,000 wei. At 1/10 wei a gas the order and its flip cost 7,620: quote
    // 2,335,670, fee ceil(116.78) = 117.
    let q = buy(&chain, MILLION, at(1, 10), 64);
    let leg = (MarketId(1), VersionNo(1), crate::protocol::Pos(101));
    let flip = JitOrder {
        clone: clone(),
        strategy: crate::derived::fixtures::strategy(),
        pair_id: 1,
        version_tag: 0,
        is_bid: false,
        tick: Tick(ASK - 1_000),
        quantity: u(MILLION),
        leg,
    };
    assert_eq!(q.flips, [flip]);
    assert_eq!((q.outcome.quote_amount, q.gas), (u(2_335_787), 148_800));
    // The leg is a pool entry like any other, behind the segment's 3-byte header, and the backup is Bob's ask.
    let listed = hex_list(&[(101, ASK - 1_000), (1, ASK)]);
    assert_eq!(q.list.encode().unwrap(), listed);
    let flips = flips_of(&q.list, &q.flips).unwrap();
    assert_eq!((flips.len(), flips[0].entry), (1, 3));
    // At 1/5 it costs 15,240: Bob's ask, and no flip.
    let q = buy(&chain, MILLION, at(1, 5), 64);
    assert_eq!((pairs(&q).len(), q.outcome.quote_amount), (0, u(2_345_788)));
}

/// Spec: TRANSACTIONS 3 ("What an order adds": 142,000 when the pair is of an older version; the router runs flips in a
/// hop of the market's current version alone), OLO_ROUTER ("Flips": the flip names the pair's version tag, and the pair
/// moves into the current version)
#[test]
fn a_pair_of_an_older_version_costs_its_move() {
    let mut chain = with_pairs(&[(ASK - 1_000, MILLION, 0)]);
    with_version_2(&mut chain, 50, 6_000, 5_000_000);
    // The order and the move cost 14,820 at 1/10 wei a gas, more than the 10,000 saved, and 7,410 at 1/20.
    assert!(pairs(&buy(&chain, MILLION, at(1, 10), 64)).is_empty());
    let q = buy(&chain, MILLION, at(1, 20), 64);
    assert_eq!((q.version, pairs(&q)), (VersionNo(2), vec![1]));
    let view = Overlay::new(&chain.state);
    let c = view.config_word((MarketId(1), VersionNo(1))).unwrap();
    let tag = crate::protocol::config_word::ConfigWord::decode(c).tag();
    assert_eq!(
        (q.flips[0].version_tag, q.flips[0].leg.1),
        (tag, VersionNo(2))
    );
    assert_eq!(q.gas, 72_600 + 6_200 + 142_000);
    // A take of version 1 alone carries none, though its pair is there.
    let mut old = request(Fixed::BaseOut(u(MILLION)), at(1, 20), 64);
    old.version = Some(VersionNo(1));
    assert!(quote(&view, &old).unwrap().flips.is_empty());
}

/// Spec: ALGORITHMS 7.3 (a pair of an older version: its flip cancels both legs there and rests them again in the
/// current one); TRANSACTIONS 3 ("Flips": what a flip adds to its leg is an order of its own); BACKEND_API 3.3
/// (`quantity`: `n − o`, as a JIT order's of `GET depth`)
#[test]
fn a_moved_pair_brings_what_rested_in_its_leg() {
    // 500,000 rest in the leg and the fill is of 1,000,000: version 2 has nothing of it until the flip, and then
    // 1,500,000. Bob's 5,000,000 of version 2 are dearer.
    let mut chain = with_pairs(&[(ASK - 1_000, MILLION, 500_000)]);
    with_version_2(&mut chain, 50, 6_000, 5_000_000);
    for gas in [at(1, 1_000), None] {
        // One flip and no order more: quote 3,503,505, fee ceil(175.18) = 176.
        let q = buy(&chain, 1_500_000, gas, 1);
        assert_eq!((pairs(&q), q.outcome.fills.len()), (vec![1], 1));
        assert_eq!(q.outcome.quote_amount, u(3_503_681));
        assert_eq!(q.flips[0].quantity, u(MILLION));
    }
    // With gas counted, the move is weighed on all of it: at 1/10 wei a gas it costs 14,820 with its order, more than
    // the 10,000 it saves on 1,000,000, less than the 15,000 on 1,500,000.
    for (base, moved) in [(1_500_000, vec![1]), (MILLION, vec![])] {
        let mut req = request(Fixed::BaseOut(u(base)), at(1, 10), 64);
        req.version = Some(VersionNo(2));
        let q = quote(&Overlay::new(&chain.state), &req).unwrap();
        assert_eq!(pairs(&q), moved, "{base}");
    }
    // One flip allowed: of 6,000,000 the pair that rested 5,000,000 brings all, the larger fill of the other 2,000,000.
    let legs = [
        (ASK - 1_000, MILLION, 5 * MILLION),
        (ASK - 900, 2 * MILLION, 0),
    ];
    let mut chain = with_pairs(&legs);
    with_version_2(&mut chain, 50, 6_000, 100_000);
    let mut req = request(Fixed::BaseOut(u(6 * MILLION)), None, 1);
    req.version = Some(VersionNo(2));
    let q = quote(&Overlay::new(&chain.state), &req).unwrap();
    assert_eq!((pairs(&q), q.complete), (vec![1], true));
}

/// Spec: TRANSACTIONS 3 ("Flips": at most 64 flips, or the request's `maxFlips` when that is less; once that many are
/// picked, no further one can be); BACKEND_API 3.3 (`maxFlips` 0: none)
#[test]
fn no_more_flips_than_the_request_allows() {
    let three = [1_000, 900, 800].map(|off| (ASK - off, MILLION, 0));
    let chain = with_pairs(&three);
    for (most, carried) in [(3, vec![1, 2, 3]), (2, vec![1, 2]), (0, vec![])] {
        // Gas costs next to nothing: every flip allowed is worth it, by either way of picking.
        for gas in [at(1, 1_000), None] {
            let q = buy(&chain, 3 * MILLION, gas, most);
            assert_eq!((pairs(&q), q.complete), (carried.clone(), true), "{most}");
        }
    }
    let many: Vec<_> = (0..66).map(|i| (ASK - 1_000 + i, MILLION, 0)).collect();
    let q = buy(&with_pairs(&many), 66 * MILLION, at(1, 1_000), MAX_FLIPS);
    assert_eq!(q.flips.len(), usize::from(MAX_FLIPS));
}

/// Spec: TRANSACTIONS 3 ("Without a gas price": a take with flips that fills no more than the one without stands only
/// if it gives 5 basis points more for what it pays)
#[test]
fn without_a_gas_price_flips_must_give_five_bps() {
    // 1,000,000 cost 2,345,788 at Bob's ask. A leg 117 ticks better costs 2,344,500 + 118, 4.99 bps less; one 118
    // ticks better 2,344,490 + 118, 5.03 bps less.
    for (ticks, stands) in [(117, false), (118, true)] {
        let chain = with_pairs(&[(ASK - ticks, MILLION, 0)]);
        assert_eq!(!pairs(&buy(&chain, MILLION, None, 64)).is_empty(), stands);
    }
    // A flip of 5e12 is of units of 10,000 (q 4): none is in 5,000, which Alice's dearer order fills.
    let mut coarse = pairs_alone(&[(ASK - 1_000, 5_000_000_000_000)]);
    rest(&mut coarse, alice(), ASK, false, u(MILLION), 1);
    let budget = request(Fixed::QuoteIn(u(11_730)), None, 64);
    let q = quote(&Overlay::new(&coarse.state), &budget).unwrap();
    assert_eq!((pairs(&q).len(), q.outcome.base), (0, u(5_000)));
    // Dearer than Bob's ask, but the take without it cannot be filled: past 5e12 only the flip has any.
    let chain = with_pairs(&[(ASK + 50, MILLION, 0)]);
    let q = buy(&chain, 5_000_001_000_000, None, 64);
    assert_eq!((pairs(&q), q.complete), (vec![1], true));
}

/// Spec: TRANSACTIONS 3 ("Flips": what already rests in the leg is another order; the replay's positions and fills are
/// the call's, its list naming the leg once); BACKEND_API 3.3 (`gas`: what the orders and flips of the call add)
#[test]
fn a_leg_is_filled_with_what_rested_in_it() {
    let chain = with_pairs(&[(ASK - 1_000, MILLION, 500_000)]);
    // What rests alone fills 400,000: no flip.
    let q = buy(&chain, 400_000, at(1, 10), 64);
    assert_eq!((pairs(&q).len(), q.gas), (0, 78_800));
    // 1,500,000 are the leg's 500,000 and the 1,000,000 its flip adds, one order of the call: quote 3,503,505, fee
    // ceil(175.18) = 176.
    let q = buy(&chain, 1_500_000, at(1, 10), 64);
    assert_eq!((pairs(&q), q.flips[0].quantity), (vec![1], u(MILLION)));
    assert_eq!((q.outcome.fills.len(), q.gas), (1, 148_800));
    assert_eq!(q.outcome.quote_amount, u(3_503_681));
}

/// Spec: TRANSACTIONS 3 ("Own orders": a take leaves out the orders of the request's maker, the clone it goes `via`),
/// 1 (a limit holds a leg's tick as any entry's)
#[test]
fn a_flip_is_held_to_the_requests_own_terms() {
    let chain = with_pairs(&[(ASK - 1_000, MILLION, 0)]);
    let view = Overlay::new(&chain.state);
    let mut own = request(Fixed::BaseOut(u(MILLION)), at(1, 100), 64);
    own.exclude.insert(clone());
    assert!(quote(&view, &own).unwrap().flips.is_empty());
    // Bob's ask is past this limit, the leg on it; and the other way round for a sale's.
    let mut within = request(Fixed::BaseOut(u(MILLION)), at(1, 100), 64);
    within.limit_tick = Some(Tick(ASK - 1_000));
    assert_eq!(pairs(&quote(&view, &within).unwrap()), [1]);
    within.limit_tick = Some(Tick(ASK - 1_001));
    assert_eq!(quote(&view, &within), Err(EngineError::NothingExecutable));
}

/// Pairs with no other order beside them: each its ask leg's tick and the base its flip adds to the empty leg.
fn pairs_alone(pairs: &[(u32, u64)]) -> Chain {
    let mut chain = hosting(50);
    for (id, (tick, added)) in (1u32..).zip(pairs) {
        pending_ask(&mut chain, id, (*tick, u(*added), U256::ZERO), 100 * id);
    }
    chain
}

/// Spec: TRANSACTIONS 3 ("Flips": at most `maxFlips` flips; "When gas moves": saving gas never fails a bound);
/// BACKEND_API 3.4 (a quote's bounds pass its build)
#[test]
fn price_alone_does_not_spend_the_flips_limit_on_small_ones() {
    // 1,000,000, 5,000,000 and 100,000,000 from the best price down, one flip allowed, 6,000,000 to fill: down to the
    // second price the three before the last hold 6,000,000 but no one of them does, and the third alone fills it.
    let legs = [(1_000, MILLION), (900, 5 * MILLION), (800, 100 * MILLION)];
    let chain = pairs_alone(&legs.map(|(off, added)| (ASK - off, added)));
    let view = Overlay::new(&chain.state);
    // At P 2.33767 they cost 14,026,020 and a fee of ceil(701.301) = 702.
    let paid = u(14_026_722);
    for fixed in [Fixed::BaseOut(u(6 * MILLION)), Fixed::QuoteIn(paid)] {
        for gas in [at(1, 1_000), None] {
            let q = quote(&view, &request(fixed, gas, 1)).unwrap();
            assert_eq!((pairs(&q), q.complete), (vec![3], true), "{fixed:?}");
            let filled = (q.outcome.base, q.outcome.quote_amount);
            assert_eq!(filled, (u(6 * MILLION), paid));
        }
    }
    // Two allowed: the first two hold the base, and price alone goes no further. They cost 14,019,020 before the fee,
    // less than the budget, so that it goes on to the third price, where the last gives more of what the second leaves
    // than the first does.
    let two = |fixed| quote(&view, &request(fixed, None, 2)).unwrap();
    let q = two(Fixed::BaseOut(u(6 * MILLION)));
    assert_eq!((pairs(&q), q.complete), (vec![1, 2], true));
    let q = two(Fixed::QuoteIn(paid));
    assert_eq!((pairs(&q), q.complete), (vec![2, 3], true));
    // Past what any one of them holds, the largest gives the most.
    let most = request(Fixed::QuoteIn(u(1_000 * MILLION)), None, 1);
    let q = quote(&view, &most).unwrap();
    let filled = (pairs(&q), q.complete, q.outcome.base);
    assert_eq!(filled, (vec![3], false, u(100 * MILLION)));
}

/// Spec: TRANSACTIONS 3 ("Flips": down the prices until the resting orders and the flips carried hold the request; one
/// that gives as much as another takes no place of it)
#[test]
fn price_alone_goes_on_until_the_request_is_held() {
    // Two legs at one tick, of 1,000,000 and 5,000,000, and one of 9,000,000 a tick dearer.
    let chain = pairs_alone(&[(ASK, MILLION), (ASK, 5 * MILLION), (ASK + 1, 9 * MILLION)]);
    // The second holds 2,000,000, which the first does not; the third is past the price where they are held.
    assert_eq!(pairs(&buy(&chain, 2 * MILLION, None, 1)), [2]);
    // Either holds 1,000,000: the first stays.
    assert_eq!(pairs(&buy(&chain, MILLION, None, 1)), [1]);
    // Of units of 10,000 a flip of 5e12 leaves 5,000 of a budget, dust: the next, ten ticks dearer, is not carried.
    let chain = pairs_alone(&[(ASK, 5_000_000 * MILLION), (ASK + 10, MILLION)]);
    // 11,728,350,000,000 for them, 11,728 for the 5,000, and a fee of 586,417,501.
    let budget = request(Fixed::QuoteIn(u(11_728_936_429_229)), None, 64);
    let q = quote(&Overlay::new(&chain.state), &budget).unwrap();
    assert_eq!((pairs(&q), q.complete), (vec![1], true));
    assert_eq!(q.outcome.base, u(5_000_000 * MILLION));
}

/// Spec: TRANSACTIONS 3 ("Flips": a flip past the limit takes the place of the one that gives the least only when it
/// gives more for what the resting orders and the other flips leave of the request)
#[test]
fn a_flip_takes_a_place_by_what_it_gives_of_what_the_others_leave() {
    // 1,000,000 at P 2.35, 980,000 at 2.45, and 50,000 that rest at 2.5 behind them: one flip allowed.
    let (first, second) = (34_335_000, 34_345_000);
    let mut chain = pairs_alone(&[(first, MILLION), (second, 980_000)]);
    rest(&mut chain, bob(), 34_350_000, false, u(50_000), 1);
    // The first and what rests are 1,050,000: 2,475,000 and ceil(123.75) = 124.
    let q = buy(&chain, 1_050_000, None, 1);
    assert_eq!((pairs(&q), q.complete), (vec![1], true));
    assert_eq!(q.outcome.quote_amount, u(2_475_124));
    // The second holds more of the budget and gives less base for it. The first costs 2,350,000 of it and a fee of
    // 118, and 20,400 at 2.5 the rest but for a wei or two.
    let budget = request(Fixed::QuoteIn(u(2_401_121)), None, 1);
    let q = quote(&Overlay::new(&chain.state), &budget).unwrap();
    assert_eq!((pairs(&q), q.complete), (vec![1], true));
    assert_eq!(q.outcome.base, u(1_020_400));
}

/// Spec: TRANSACTIONS 3 ("Flips": a flip past the limit is weighed by what the others leave it, whatever it holds);
/// BACKEND_API 3.4 (`minOut` of the lesser of the two takes)
#[test]
fn dear_flips_push_out_no_other() {
    // Ten asks of 10^9 a tick apart, all that the take may carry, and ten more at a hundred times the price: each of
    // all that the budget would buy at the best price, or of a twentieth more than one of the ten, or of a hundred
    // times as much. With the budget to itself one of them would give more than one of the ten.
    let billion = 1_000 * MILLION;
    let near: Vec<(u32, u64)> = (1..=10).map(|i| (ASK + i, billion)).collect();
    let dear = ASK + 2 * 900_000;
    let budget = Fixed::QuoteIn(u(246_295_350_000));
    let taken = |legs: &[(u32, u64)], gas| {
        let chain = pairs_alone(legs);
        let view = Overlay::new(&chain.state);
        let req = request(budget, gas, 10);
        let q = quote(&view, &req).unwrap();
        let bounds = suggested_bounds(&view, &req, &q, 50, true).unwrap();
        (q.outcome.base, bounds.min_out.unwrap())
    };
    for amount in [105 * billion, billion / 20 * 21, 100 * billion] {
        for apart in [0, 1] {
            let mut legs = near.clone();
            legs.extend((0..10).map(|i| (dear + apart * i, amount)));
            for gas in [at(1, 100), None] {
                let (with, without) = (taken(&legs, gas), taken(&near, gas));
                assert_eq!(without.0, u(10 * billion));
                assert_eq!(with, without, "{amount} {apart}");
            }
        }
    }
}

/// Spec: BROKER_HOSTING "FlipStrategy" (`_cap`: a leg rests at most 2^112 − 1); ALGORITHMS 7.3 (`n`, which has no cap)
#[test]
fn a_flip_adds_no_more_than_a_leg_may_rest() {
    // 2e9 of quote at a price of 1e-33 buy 2e42 base, past 2^112 − 1 = 5.19e33; 5,192,296,858 units of 10^24 would be
    // held but for the 30 bits of a stored amount: 519,229,685 of 10^25.
    let mut chain = hosting(50);
    host(
        &mut chain,
        1,
        1,
        (4_500_000, U256::ZERO, 101),
        (ASK, u(1_000_000_000), 100),
    );
    fill(&mut chain, 100, 1, u(1_000_000_000));
    let ten = U256::from(10u8);
    // Worth 4 wei of quote, with a fee of 1.
    let sold = u(4) * ten.pow(u(33));
    let sale = request(Fixed::BaseIn(sold), None, 64);
    let q = quote(&Overlay::new(&chain.state), &sale).unwrap();
    assert_eq!(
        (pairs(&q), q.outcome.base, q.complete),
        (vec![1], sold, true)
    );
    let most = (U256::from(1u8) << 112) - u(1);
    let all = request(Fixed::BaseIn(most), None, 64);
    let q = quote(&Overlay::new(&chain.state), &all).unwrap();
    assert_eq!(q.outcome.base, u(519_229_685) * ten.pow(u(25)));
    assert_eq!(q.flips[0].quantity, most);
}

/// Spec: BACKEND_API 3.2, TRANSACTIONS 3 (dust: less than one unit of an order the take fills, or of one that rests; a
/// flip it does not carry says nothing of it)
#[test]
fn a_flip_not_carried_makes_no_dust() {
    // A flip of 5e12 is of units of 10,000 (q 4), behind 1,005 that rest in its own leg, or in Alice's order. A budget
    // of 5,000 fills them, and the 3,995 it leaves are depth that nothing in units that fine has.
    let own = with_leg(ASK, 5_000_000_000_000, 1_005);
    let mut other = with_leg(ASK, 5_000_000_000_000, 0);
    rest(&mut other, alice(), ASK - 1, false, u(1_005), 1);
    let taken = |chain: &Chain, budget: u64| {
        let budget = request(Fixed::QuoteIn(u(budget)), None, 64);
        let q = quote(&Overlay::new(&chain.state), &budget).unwrap();
        (pairs(&q).len(), q.complete, q.outcome.base)
    };
    for chain in [&own, &other] {
        assert_eq!(taken(chain, 11_730), (0, false, u(1_005)));
    }
    // Bob's order of the same units, resting at that price, does say so.
    rest(&mut other, bob(), ASK, false, u(5_000_000_000_000), 2);
    assert_eq!(taken(&other, 11_730), (0, true, u(1_005)));
}

/// Spec: TRANSACTIONS 3 ("Flips": the fills are those of the replay, which leaves a leg in units of its own; "Picking
/// orders": until the request is filled)
#[test]
fn a_leg_that_its_flip_leaves_otherwise_ends_no_take_short() {
    // A leg of 2,600,910 and what its flip adds are 33,289,277,500 in units of 100, not a wei more. Bob's bid behind it
    // is of units of 100,000 at a fortieth of the price: what is less than one of them is no dust, and goes on to finer
    // orders. Thirty more of 100 at the best price are not worth their gas, and price alone fills them.
    let mut chain = hosting(50);
    let ask = (ASK + 2_500, u(32_911_500_000), 100);
    host(&mut chain, 1, 1, (BID - 72, u(2_600_910), 101), ask);
    fill(&mut chain, 100, 1, ask.1);
    rest(&mut chain, bob(), BID, true, u(117_535_000_000), 1);
    for pos in 10..40 {
        rest(&mut chain, bob(), BID, true, u(100), pos);
    }
    let far = u(10_737_500_000_000);
    rest(&mut chain, bob(), BID - 1_466_924, true, far, 3);
    rest(
        &mut chain,
        alice(),
        BID - 5_000_000,
        true,
        u(1_000_000_000_000),
        4,
    );
    let sale = request(Fixed::BaseIn(u(151_359_462_027)), at(1_000, 1), 1);
    let q = quote(&Overlay::new(&chain.state), &sale).unwrap();
    assert_eq!((pairs(&q), q.complete), (vec![1], true));
    assert!(q.residual < u(1_000), "{}", q.residual);
    assert!(q.outcome.fills.len() < 30);
}

/// Spec: TRANSACTIONS 3 ("Flips": the take by price alone goes down the prices to the first where the resting orders
/// and the flips it carries hold the request, dust aside; the average is theirs)
#[test]
fn a_flip_that_made_way_says_nothing_of_dust() {
    // One flip may be carried. At P 10 one of 1,000,000, at P 100 one of 1,100,000, which takes its place and leaves
    // 1,400,000 of the budget: dust to Bob's order at P 150, in units of 10,000. At P 101 a third would give a little
    // more for all that the second holds and leaves.
    let tick = |mantissa, exp| crate::protocol::grid::tick_at(mantissa, exp).unwrap().0;
    let mut chain = hosting(50);
    let asks = [
        (tick(100_000, -4), 1_000_000),
        (tick(100_000, -3), 1_100_000),
        (tick(101_000, -3), 2_000_000),
    ];
    for (id, (ask, added)) in (1u32..).zip(asks) {
        pending_ask(&mut chain, id, (ask, u(added), U256::ZERO), 100 * id);
    }
    let dear = tick(150_000, -3);
    rest(&mut chain, bob(), dear, false, u(5_000_000_000_000), 1);
    let budget = request(Fixed::QuoteIn(u(111_405_570)), None, 1);
    let q = quote(&Overlay::new(&chain.state), &budget).unwrap();
    assert_eq!((pairs(&q), q.outcome.base), (vec![2], u(1_100_000)));
    assert!(q.complete);
}

/// Spec: BACKEND_API 1.5, 3.4 (an amount less than a unit of the best order goes on to the next that can give one, and
/// is refused when none can); TRANSACTIONS 3 ("Flips")
#[test]
fn an_amount_under_the_best_orders_unit_goes_on_to_a_finer_one() {
    // At the best price a flip of units of 10,000, or an order of them, and behind it a flip of 1,000,000 in units of
    // 1.
    let flips = pairs_alone(&[(ASK - 1_000, 5_000_000_000_000), (ASK, MILLION)]);
    let mut rests = hosting(50);
    rest(
        &mut rests,
        bob(),
        ASK - 1_000,
        false,
        u(5_000_000_000_000),
        1,
    );
    pending_ask(&mut rests, 2, (ASK, u(MILLION), U256::ZERO), 200);
    let budget = |gas| request(Fixed::QuoteIn(u(11_730)), gas, 1);
    for gas in [at(1, 1_000), None] {
        for chain in [&flips, &rests] {
            let q = quote(&Overlay::new(&chain.state), &budget(gas)).unwrap();
            assert_eq!((pairs(&q), q.outcome.base), (vec![2], u(5_000)));
        }
        let coarse = pairs_alone(&[(ASK - 1_000, 5_000_000_000_000)]);
        let refused = quote(&Overlay::new(&coarse.state), &budget(gas));
        assert_eq!(refused, Err(EngineError::BelowUnit));
    }
}

/// One pair and no other order: its ask leg's tick, what its flip adds to it and what rests there.
fn with_leg(tick: u32, added: u64, resting: u64) -> Chain {
    let mut chain = hosting(50);
    pending_ask(&mut chain, 1, (tick, u(added), u(resting)), 100);
    chain
}

/// Spec: TRANSACTIONS 3 ("Flips", dust: less than a unit of an order the take fills, a flip it carries among them)
#[test]
fn a_flip_used_up_tells_dust_as_any_order_does() {
    // The first flip holds 5e12 in units of 10,000 and leaves 5,000; the second, larger and dearer, takes no part.
    let chain = pairs_alone(&[(ASK - 1_000, 5_000_000_000_000), (ASK, 9_000_000_000_000)]);
    // 5e12 at P 2.33567 are 11,678,350,000,000, their fee 583,917,500, and 5,000 more about 11,700.
    let budget = request(Fixed::QuoteIn(u(11_678_933_929_200)), None, 1);
    let q = quote(&Overlay::new(&chain.state), &budget).unwrap();
    assert_eq!((pairs(&q), q.complete), (vec![1], true));
    assert_eq!(q.outcome.base, u(5_000_000_000_000));
}

/// Spec: TRANSACTIONS 3 ("Picking orders": dust is less than a unit of an order at most twice as bad as the average,
/// a flip the take carries among them; anything more is missing depth)
#[test]
fn a_flip_far_from_the_average_tells_no_dust() {
    // Bob's ask of 1,000,000 in units of 1, then a flip at three times his price that adds 5e12 in units of 10,000 and
    // gives two of them: 2,345,788 and 140,748 with their fees. The 30,000 left are less than one of its units, worth
    // 70,370, but at more than twice the average price, 2.437; and more than one of Bob's.
    let mut chain = pairs_alone(&[(34_803_701, 5_000_000_000_000)]);
    rest(&mut chain, bob(), ASK, false, u(MILLION), 1);
    let budget = request(Fixed::QuoteIn(u(2_516_536)), None, 1);
    let view = Overlay::new(&chain.state);
    for q in [
        quote(&view, &budget).unwrap(),
        quote_by_price(&view, &budget, VersionNo(1)).unwrap(),
    ] {
        assert_eq!(pairs(&q), [1]);
        assert_eq!(q.outcome.base, u(MILLION + 20_000));
        assert!(!q.complete);
    }
}

/// Spec: TRANSACTIONS 3 ("Flips": down the prices to the first where they fill the request together, dust aside)
#[test]
fn a_flip_makes_no_way_for_dust() {
    // The first flip leaves 11,728 of the budget and its fee, about 5,000 at Bob's price: less than a unit of his 5e12
    // (q 4). A larger flip at that price takes no part, though only one may be carried.
    let mut chain = pairs_alone(&[(ASK - 1_000, MILLION), (ASK, 100 * MILLION)]);
    rest(&mut chain, bob(), ASK, false, u(5_000_000_000_000), 1);
    let budget = request(Fixed::QuoteIn(u(2_347_516)), None, 1);
    let q = quote(&Overlay::new(&chain.state), &budget).unwrap();
    assert_eq!((pairs(&q), q.complete), (vec![1], true));
    assert_eq!(q.outcome.quote_amount, u(2_335_787));
    // Beside the one flip a take may carry another is not on offer, and what it leaves is no dust to it: 1,000 fill of
    // 10,000 and more, and the 5e12 behind them fill it with one unit.
    let chain = pairs_alone(&[(ASK - 1_000, 1_000), (ASK - 900, 5_000_000_000_000)]);
    let budget = request(Fixed::QuoteIn(u(23_380)), None, 1);
    let q = quote(&Overlay::new(&chain.state), &budget).unwrap();
    let filled = (pairs(&q), q.complete, q.outcome.base);
    assert_eq!(filled, (vec![2], true, u(10_000)));
}

/// A pair whose bid leg rests `resting` at `tick`, and to which a flip of its ask leg, filled at the same price less
/// what a tick takes, adds `added` or a little more; sixty bids of 2e9 follow, 10 ticks apart, from BID.
fn leg_then_sixty_bids(added: u64) -> Chain {
    let mut chain = hosting(50);
    // The largest amount held in units of 1.
    let leg = (BID + 100, u(1_073_741_823), 101);
    host(&mut chain, 1, 1, leg, (BID + 101, u(added), 100));
    fill(&mut chain, 100, 1, u(added));
    for i in 0..60 {
        rest(
            &mut chain,
            bob(),
            BID - 10 * i,
            true,
            u(2_000_000_000),
            1_000 + i,
        );
    }
    chain
}

/// Spec: ALGORITHMS 7.3 (`n`, the stored amount the leg would hold); TRANSACTIONS 3 ("Flips": what a flip adds to its
/// leg is an order of its own: one that adds less than a unit is none)
#[test]
fn a_flip_that_adds_less_than_a_unit_is_not_on_offer() {
    // The proceeds of 10 at a tick more take the leg to 1,073,741,830, past 30 bits and into units of 10: 7 more, less
    // than one of them.
    let chain = leg_then_sixty_bids(10);
    let view = Overlay::new(&chain.state);
    let sold = u(80_000_000_000);
    for gas in [None, at(1, 1_000)] {
        let sale = request(Fixed::BaseIn(sold), gas, 64);
        let q = quote(&view, &sale).unwrap();
        // Bob's bids are in units of 10 too, and leave 7 of what the leg leaves of the sale.
        assert_eq!((pairs(&q).len(), q.complete), (0, true));
        assert_eq!(q.outcome.base, sold - u(7));
        // Forty orders at P 2.34567 to 2.34077: no less than 2.34 each.
        assert!(
            jit::pending(&view, MarketId(1), true, &BTreeSet::new())
                .unwrap()
                .is_empty()
        );
        let bounds = suggested_bounds(&view, &sale, &q, 0, true).unwrap();
        assert!(bounds.min_out.unwrap() > u(187_000_000_000), "{bounds:?}");
        let out = request(Fixed::QuoteOut(u(180_000_000_000)), gas, 64);
        let q = quote(&view, &out).unwrap();
        assert!(q.complete && q.outcome.quote_amount >= u(180_000_000_000));
    }
}
