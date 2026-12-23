//! Limit orders on OLO_INDEXING 6's worked market (6/6 decimals, 50 ppm, Bob's ask of 5e12 q 4 at P 2.34567 and bid at
//! 2.34467).

use alloy_primitives::U256;

use super::*;
use crate::derived::fixtures::{clone, owner, with_clone};
use crate::engine::fixtures::*;
use crate::protocol::ids::Pos;
use crate::protocol::take_list::{PoolEntry, TakeList};
use crate::state::OrderKey;
use crate::state::test_support::logs::*;

fn u(v: u64) -> U256 {
    U256::from(v)
}

fn request(is_bid: bool, quantity: u64, tick: u32, maker_only: bool) -> LimitRequest {
    LimitRequest {
        market: MarketId(1),
        is_bid,
        quantity: u(quantity),
        limit_tick: Tick(tick),
        maker_only,
        maker: alice(),
        settle: 0,
        seed: 3,
        version: None,
    }
}

/// Spec: BACKEND_API 3.1 (LIMIT GTC: place when it does not cross at the view, takeThenRest when it does), 1.5 (-2010:
/// a LIMIT_MAKER that would cross); the reference implementation's reading of "crosses" (another maker's opposite order
/// of any version at the limit or better crosses, an equal tick too)
#[test]
fn crossing_decides_place_or_take_then_rest() {
    let chain = worked();
    let view = Overlay::new(&chain.state);
    assert!(crosses(&view, MarketId(1), true, Tick(ASK), alice()));
    assert!(!crosses(&view, MarketId(1), true, Tick(ASK - 1), alice()));
    assert!(crosses(&view, MarketId(1), false, Tick(BID), alice()));
    // Bob's own ask does not cross Bob's bid.
    assert!(!crosses(&view, MarketId(1), true, Tick(ASK), bob()));
    assert!(matches!(
        limit(&view, &request(true, 1_000, ASK - 1, false)),
        Ok(LimitPlan::Place { .. })
    ));
    assert!(matches!(
        limit(&view, &request(true, 1_000, ASK, false)),
        Ok(LimitPlan::TakeThenRest(_))
    ));
    assert_eq!(
        limit(&view, &request(true, 1_000, ASK, true)),
        Err(EngineError::WouldCross)
    );
}

/// Spec: OLO_INDEXING 1.2 (an ask escrows stored base, a bid `quoteUp(stored, t)`; minQuote), 6 ("Maker sizes: what
/// will be stored is toUnits(amount)'s units × 10^q ... escrow an ask's stored base or a bid's quoteUp(stored, t)");
/// TRANSACTIONS 2 (a place's maxIn is its escrow)
#[test]
fn a_place_escrows_its_stored_amount() {
    let chain = worked();
    let view = Overlay::new(&chain.state);
    // A bid of 1,123,456,789,123 at 34,334,000 (P 2.34): toUnits divides by 10 while the units are 2^30 or more,
    // four times, leaving 112,345,678 units of 10^4: 1,123,456,780,000 stored.
    let LimitPlan::Place {
        params,
        stored,
        escrow,
        ..
    } = limit(&view, &request(true, 1_123_456_789_123, 34_334_000, false)).unwrap()
    else {
        panic!("a place");
    };
    assert_eq!(stored, u(1_123_456_780_000));
    // quoteUp(1,123,456,780,000, P 2.34) = ceil(2,628,888,865,200) = 2,628,888,865,200.
    assert_eq!(escrow, u(2_628_888_865_200));
    assert_eq!(
        (params.is_bid, params.tick, params.amount),
        (true, Tick(34_334_000), u(1_123_456_789_123))
    );
    // Off the maker grid or below minQuote: refused.
    assert_eq!(
        limit(&view, &request(true, 1_000, 3_599_999, false)),
        Err(TakeRefusal::TickOutOfRange.into())
    );
}

/// Spec: OLO_INDEXING 3 ("takeThenRest": a base-mode walk, then toUnits of the remainder rests at the limit when worth
/// minQuote; a buy's rest escrows quoteUp(stored, limit)), 6 (a takeThenRest names its orders at its limit tick);
/// TRANSACTIONS 2 (a crossing buy's maxIn: the fills at the limit and the rest's escrow)
#[test]
fn a_crossing_buy_fills_then_rests() {
    let chain = worked();
    let view = Overlay::new(&chain.state);
    let LimitPlan::TakeThenRest(plan) =
        limit(&view, &request(true, 1_111_000, ASK, false)).unwrap()
    else {
        panic!("a takeThenRest");
    };
    let RestPlan {
        params,
        list,
        outcome,
        rest,
        max_in,
        ..
    } = *plan;
    // 111 units of 10^4 fill: (1,110,000, 2,603,825); 1,000 rests at the limit.
    assert_eq!(
        (outcome.base, outcome.quote_amount),
        (u(1_110_000), u(2_603_825))
    );
    assert_eq!((rest.left, rest.stored), (u(1_000), u(1_000)));
    // quoteUp(1,000, P 2.34567) = ceil(2,345.67) = 2,346.
    assert_eq!(rest.escrow, u(2_346));
    assert_eq!(list.encode().unwrap()[7..11], ASK.to_be_bytes());
    assert_eq!(
        (params.amount, params.limit_tick),
        (u(1_111_000), Tick(ASK))
    );
    // ceil(1,111,000 × 2.34567) = 2,606,040; ceil(2,606,039.37 × 50 / 10^6) = 131; + 1.
    assert_eq!(max_in, u(2_606_172));
}

/// The takeThenRest plan of a crossing limit order.
fn rest_plan(view: &Overlay<'_>, req: &LimitRequest) -> RestPlan {
    let LimitPlan::TakeThenRest(plan) = limit(view, req).unwrap() else {
        panic!("a takeThenRest");
    };
    *plan
}

/// Spec: OLO_INDEXING 3 ("takeThenRest": a base-mode walk of the list, then toUnits of what is left rests at the limit;
/// a take's quote is its exact sum rounded once, up for a buy, its fee `ceil(sum × feePpm / 10^6)`; a bid's rest
/// escrows quoteUp(stored, limit)), 1.2 (toUnits); TRANSACTIONS 2 (a crossing LIMIT GTC: "the fills F at the limit or
/// better and a rest of at most A − F together"; a buy's maxIn `ceil(A × P) + ceil(A × P × f) + 1`); BACKEND_API 3.1
#[test]
fn a_crossing_buy_larger_than_the_book_fills_all_of_it_and_rests_the_rest() {
    let chain = worked();
    let view = Overlay::new(&chain.state);
    // 6e12 at Bob's ask, which holds 5e12 (500,000,000 units of 10^4) at P 2.34567.
    let RestPlan {
        params,
        outcome,
        rest,
        max_in,
        ..
    } = rest_plan(&view, &request(true, 6_000_000_000_000, ASK, false));
    // All of the ask fills: 5e12 × 2.34567 = 11,728,350,000,000 exactly; fee 50 ppm of it, 586,417,500.
    assert_eq!(
        (outcome.base, outcome.quote, outcome.fee),
        (u(5_000_000_000_000), u(11_728_350_000_000), u(586_417_500))
    );
    assert_eq!(outcome.quote_amount, u(11_728_936_417_500));
    assert_eq!(
        outcome
            .fills
            .iter()
            .map(|f| (f.tick, f.q, f.units))
            .collect::<Vec<_>>(),
        vec![(Tick(ASK), 4, 500_000_000)]
    );
    // 1e12 is left: toUnits keeps 1,000,000,000 units of 10^3, all of it; quoteUp(1e12, P 2.34567) = 2,345,670,000,000.
    assert_eq!(
        (rest.left, rest.stored, rest.escrow),
        (
            u(1_000_000_000_000),
            u(1_000_000_000_000),
            u(2_345_670_000_000)
        )
    );
    assert!(rest.landed.is_some());
    assert_eq!(
        (params.amount, params.limit_tick),
        (u(6_000_000_000_000), Tick(ASK))
    );
    // ceil(6e12 × 2.34567) = 14,074,020,000,000; ceil(× 50 / 10^6) = 703,701,000; + 1. What it pulls is within it.
    assert_eq!(max_in, u(14_074_723_701_001));
    assert!(outcome.quote_amount + rest.escrow <= max_in);
}

/// Spec: OLO_INDEXING 3 ("takeThenRest": nothing is left, nothing rests); 6 (worked: buying 1,110,000 of the ask at P
/// 2.34567: exact 2,603,693.7, quote 2,603,694 rounded up, fee ceil(130.18) = 131); BACKEND_API 3.1
#[test]
fn a_crossing_buy_the_book_covers_fills_whole_and_rests_nothing() {
    let chain = worked();
    let view = Overlay::new(&chain.state);
    let RestPlan { outcome, rest, .. } = rest_plan(&view, &request(true, 1_110_000, ASK, false));
    assert_eq!(
        (outcome.base, outcome.quote_amount),
        (u(1_110_000), u(2_603_825))
    );
    assert_eq!(
        (rest.left, rest.stored, rest.escrow, rest.landed),
        (U256::ZERO, U256::ZERO, U256::ZERO, None)
    );
}

/// Spec: OLO_INDEXING 3 ("takeThenRest": a sell's quote is its exact sum rounded down; an ask's rest escrows its stored
/// base); TRANSACTIONS 2 (a crossing sell's maxIn: its quantity); BACKEND_API 3.1
#[test]
fn a_crossing_sell_larger_than_the_book_fills_all_of_it_and_rests_the_rest() {
    let chain = worked();
    let view = Overlay::new(&chain.state);
    // 6e12 at Bob's bid, which holds 5e12 at P 2.34467: 11,723,350,000,000 exactly, fee 586,167,500.
    let RestPlan {
        outcome,
        rest,
        max_in,
        ..
    } = rest_plan(&view, &request(false, 6_000_000_000_000, BID, false));
    assert_eq!(
        (outcome.base, outcome.quote, outcome.fee),
        (u(5_000_000_000_000), u(11_723_350_000_000), u(586_167_500))
    );
    assert_eq!(outcome.quote_amount, u(11_722_763_832_500));
    assert_eq!(
        (rest.left, rest.stored, rest.escrow),
        (
            u(1_000_000_000_000),
            u(1_000_000_000_000),
            u(1_000_000_000_000)
        )
    );
    assert!(rest.landed.is_some());
    assert_eq!(max_in, u(6_000_000_000_000));
}

/// P 2.345 (d = 38, j = 134,500): between the worked bid and ask.
const MID: u32 = 34_334_500;

/// The worked market, the clone of `owner()` registered through the factory (EVENTS 2.1), and the clone's ask of 5e12
/// (q 4) at MID, position 3.
fn with_a_clones_ask() -> Chain {
    let mut chain = worked();
    with_clone(&mut chain);
    rest(&mut chain, clone(), MID, false, u(5_000_000_000_000), 3);
    chain
}

/// Each fill's position and tick.
fn fills_of(outcome: &TakeOutcome) -> Vec<(Pos, Tick)> {
    outcome
        .fills
        .iter()
        .filter_map(|f| match f.order {
            OrderKey::Pool((_, _, pos)) => Some((pos, f.tick)),
            OrderKey::Batch(..) => None,
        })
        .collect()
}

/// Spec: TRANSACTIONS 3 ("Crossing": an opposite order of another maker at the limit tick or better crosses, an equal
/// tick too; "Another maker is anyone but the request's maker (the wallet, or the clone it goes `via`)"; a crossing
/// LIMIT_MAKER is refused, -2010); OLO_INDEXING 2 (a pool word's owner field is the maker's whole address: the clone's
/// for its ask), 1.4 (the maker names the position); EVENTS 1.4 (the clone's owner is its attribution, not its maker)
#[test]
fn a_clones_own_ask_does_not_cross_its_limit_maker_and_crosses_everyone_elses() {
    let chain = with_a_clones_ask();
    let view = Overlay::new(&chain.state);
    let bid_at = |tick: u32, maker: Address| LimitRequest {
        maker,
        ..request(true, 1_000_000, tick, true)
    };
    // Through the clone, its own ask at the bid's tick is no other maker's, and Bob's ask is above the bid.
    assert!(!crosses(&view, MarketId(1), true, Tick(MID), clone()));
    let Ok(LimitPlan::Place { params, .. }) = limit(&view, &bid_at(MID, clone())) else {
        panic!("a place");
    };
    assert_eq!((params.is_bid, params.tick), (true, Tick(MID)));
    // Bob's ask is another maker's: at its tick the clone's LIMIT_MAKER crosses.
    assert!(crosses(&view, MarketId(1), true, Tick(ASK), clone()));
    assert_eq!(
        limit(&view, &bid_at(ASK, clone())),
        Err(EngineError::WouldCross)
    );
    // For Alice, and for the owner's own wallet, the clone is another maker: its ask at MID crosses.
    for maker in [alice(), owner()] {
        assert!(crosses(&view, MarketId(1), true, Tick(MID), maker));
        assert_eq!(
            limit(&view, &bid_at(MID, maker)),
            Err(EngineError::WouldCross)
        );
    }
}

/// Spec: TRANSACTIONS 3 ("Crossing": another maker is anyone but the request's maker, the wallet or the clone it goes
/// `via`; a crossing LIMIT GTC is a takeThenRest, which fills at the limit); OLO_INDEXING 6 ("Leave the taker's own
/// orders out to avoid self-trades"; a takeThenRest names its orders at its limit tick; worked: 1,110,000 of the ask at
/// P 2.34567 is exact 2,603,693.7, its quote 2,603,694 up and its fee ceil(130.18) = 131), 3 (a buy's quote is its
/// exact sum rounded up, its fee `ceil(sum × feePpm / 10^6)`), 2 (the clone is its ask's maker)
#[test]
fn a_take_then_rest_through_a_clone_leaves_its_own_ask_out() {
    let chain = with_a_clones_ask();
    let view = Overlay::new(&chain.state);
    let gtc = |maker: Address| LimitRequest {
        maker,
        ..request(true, 1_110_000, ASK, false)
    };
    // Through the clone: Bob's ask alone, named at the limit; the clone's better ask is passed over.
    let RestPlan { list, outcome, .. } = rest_plan(&view, &gtc(clone()));
    let bobs = TakeList::pool([PoolEntry {
        pos: Pos(1),
        tick: ASK,
    }])
    .unwrap();
    assert_eq!(list, bobs);
    assert_eq!(
        (outcome.base, outcome.quote, outcome.fee),
        (u(1_110_000), u(2_603_694), u(131))
    );
    assert_eq!(fills_of(&outcome), vec![(Pos(1), Tick(ASK))]);
    // For Alice and for the owner's wallet the clone's ask is another maker's, and the better price: 1,110,000 × 2.345
    // = 2,602,950 exactly, its fee ceil(130.1475) = 131.
    for maker in [alice(), owner()] {
        let RestPlan { outcome, .. } = rest_plan(&view, &gtc(maker));
        assert_eq!(
            (outcome.base, outcome.quote, outcome.fee),
            (u(1_110_000), u(2_602_950), u(131))
        );
        assert_eq!(fills_of(&outcome), vec![(Pos(3), Tick(MID))]);
    }
}

/// Spec: OLO_INDEXING 3 ("takeThenRest": what is left rests at the limit, the caller's order; 6 worked: 1,111,000 at
/// the ask fills 111 units of 10^4 and leaves 1,000), 2 (a pool word's owner field: the maker's whole address, the
/// clone's when it calls); EVENTS 1.4 (the clone's owner is the order's attribution)
#[test]
fn a_take_then_rest_through_a_clone_rests_the_clones_order() {
    let chain = with_a_clones_ask();
    let view = Overlay::new(&chain.state);
    let req = LimitRequest {
        maker: clone(),
        ..request(true, 1_111_000, ASK, false)
    };
    let plan = rest_plan(&view, &req);
    let k = chain.state.book().market(MarketId(1)).unwrap().key;
    let mut after = Overlay::new(&chain.state);
    let (_, rest) = take_then_rest(&mut after, clone(), k, &plan.params, &plan.list).unwrap();
    assert_eq!(rest.stored, u(1_000));
    let landed = rest.landed.unwrap();
    let order = after
        .pool((MarketId(1), crate::protocol::VersionNo(1), landed))
        .unwrap();
    assert_eq!(
        (order.maker, order.owner, order.is_bid, order.tick),
        (clone(), owner(), true, Tick(ASK))
    );
}

/// Spec: TRANSACTIONS 3 ("Position", "A clone's Flip to Make pairs": the clone's `place` and the rest of its
/// `takeThenRest` land at no position that a live pair of its strategy names, an empty leg's too; "The probes" end
/// before the first such position); OLO_INDEXING 3 (a place's probes are flags bits 4-7, at most 15; a rest's are mode
/// bits 4-6, at most 7), 6 (up to 8 probes; a free used position first)
#[test]
fn a_clones_place_and_its_rest_keep_clear_of_its_pairs_empty_legs() {
    let mut chain = hosting(50);
    let five = u(5_000_000_000_000);
    rest(&mut chain, bob(), ASK, false, five, 1);
    chain.ok(&[vec![pool_warmed(market_key(1, 1), 100, 4)]]);
    // Bids of the clone's at P 2.33467 and an ask at 2.35567, none of them resting now.
    let (bid, ask) = (
        (BID - 1_000, U256::ZERO, 102),
        (ASK + 1_000, U256::ZERO, 90),
    );
    host(&mut chain, 1, 1, bid, ask);
    let view = Overlay::new(&chain.state);
    let landings = |tick: u32| {
        let mut seen: Vec<(u32, u8)> = (0..60)
            .map(|seed| {
                let req = LimitRequest {
                    maker: clone(),
                    seed,
                    ..request(true, 1_000_000, tick, false)
                };
                match limit(&view, &req).unwrap() {
                    LimitPlan::Place { params, .. } => (params.pos.0, params.flags >> 4),
                    LimitPlan::TakeThenRest(plan) => (plan.params.pos.0, plan.params.mode >> 4 & 7),
                }
            })
            .collect();
        seen.sort_unstable();
        seen.dedup();
        seen
    };
    // A place below the ask, then a bid at it, which takes and rests.
    assert_eq!(landings(BID), vec![(100, 1), (101, 0), (103, 8)]);
    assert_eq!(landings(ASK), vec![(100, 1), (101, 0), (103, 7)]);
}

/// Spec: TRANSACTIONS 3 ("Which takes": a LIMIT GTC that crosses is picked by price alone, since an order passed over
/// would lie crossed behind its rest)
#[test]
fn a_sale_that_rests_names_every_bid_within_its_limit() {
    // Bob's bid fills units of 10,000 and leaves 5,000 of the sale, less than one more. A wallet's market order leaves
    // them; what rests here would lie under the clone's finer bid, 170 bps down but within the limit.
    let mut chain = worked();
    with_clone(&mut chain);
    rest(&mut chain, clone(), BID - 4_000, true, u(100_000), 7);
    let view = Overlay::new(&chain.state);
    let sale = request(false, 5_000_000_005_000, BID - 4_000, false);
    let Ok(LimitPlan::TakeThenRest(plan)) = limit(&view, &sale) else {
        panic!("a sale that crosses")
    };
    assert_eq!(plan.outcome.base, u(5_000_000_005_000));
    assert_eq!(plan.outcome.fills.len(), 2);
}
