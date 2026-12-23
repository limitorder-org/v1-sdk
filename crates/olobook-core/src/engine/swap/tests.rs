//! The swap build's plan (BACKEND_API 3.7; TRANSACTIONS 3, "Swaps") on OLO_INDEXING 6's worked market (6/6 decimals, 50
//! ppm; Bob's ask and bid of 5e12 at P 2.34567 and 2.34467) and on others of the same two tokens, worked by hand.

mod depth;
mod markets;
mod properties;
mod speed;

use alloy_primitives::{Address, U256};
use std::collections::BTreeSet;

use super::*;
use crate::derived::fixtures::{carol, clone, market_config};
use crate::engine::estimate::EstimatedFill;
use crate::engine::fixtures::*;
use crate::protocol::calls::Call;
use crate::protocol::params::{hop, mode};
use crate::protocol::take_list::ListItem;
use crate::state::test_support::logs::*;

const ROUTER: Address = Address::repeat_byte(0x77);
const FRIEND: Address = Address::repeat_byte(0x55);
const BASE: TokenId = TokenId(1);
const QUOTE: TokenId = TokenId(2);

fn u(v: u64) -> U256 {
    U256::from(v)
}

/// A build's context whose gas costs `num / den` quote wei, when it is priced at all.
fn ctx(gas: Option<(u64, u64)>) -> BuildContext {
    let price = gas.and_then(|(num, den)| GasPrice::new(u(num), u(den)));
    BuildContext {
        book: book(),
        router: ROUTER,
        weth: None,
        fee_on_transfer: BTreeSet::new(),
        seed: 9,
        gas: price.map(|price| (QUOTE, price)).into_iter().collect(),
    }
}

/// Alice's swap of `amount` of one token for the other, at 50 bps.
fn swap(token_in: TokenId, amount: u64) -> SwapRequest {
    SwapRequest {
        from: alice(),
        token_in,
        token_out: if token_in == BASE { QUOTE } else { BASE },
        amount_in: u(amount),
        market: None,
        slippage_bps: 50,
        recipient: None,
        max_flips: None,
        native_in: false,
        native_out: false,
        deadline: None,
    }
}

fn planned_on(chain: &Chain, req: &SwapRequest) -> Result<SwapPlan, BuildError> {
    plan(&Overlay::new(&chain.state), req, &ctx(None))
}

/// The pool entries a plan's list names, in its order.
fn listed(plan: &SwapPlan) -> Vec<(u32, u32)> {
    let Call::Router(call) = &plan.build.main else {
        panic!("a router call")
    };
    let items = call.one_take().unwrap().list.items();
    items
        .map(|item| match item {
            ListItem::Pool(entry) => (entry.pos.0, entry.tick),
            ListItem::Batch(_) => panic!("a pool order"),
        })
        .collect()
}

/// Market `id` of the same two tokens, or of the two the other way round, listed at `fee_ppm`.
fn list(chain: &mut Chain, id: u32, fee_ppm: u32, turned: bool) {
    let (base, quote) = if turned { (2, 1) } else { (1, 2) };
    let config = market_config(id, base, quote, fee_ppm);
    let (base, quote) = if turned {
        (quote_token(), base_token())
    } else {
        (base_token(), quote_token())
    };
    chain.ok(&[vec![market_listed(id, base, quote, config.word())]]);
}

/// Spec: BACKEND_API 3.7 (the example, a sale of 1,111,000 at 50 bps: `amountOut` 2,602,452, `unspent` 1,000,
/// `maxAmountIn` 5,000,000,000,000, `amountsOffset` 68, `minOut` 2,589,440, `limitTick` 34,333,295, and `estimated`);
/// TRANSACTIONS 3 ("Swaps": the router's auto amount, 0, without FOK), 4 (the router's need is `amountIn`)
#[test]
fn a_sale_by_its_tokens() {
    let plan = planned_on(&worked(), &swap(BASE, 1_111_000)).unwrap();
    assert_eq!((plan.market, plan.version), (MarketId(1), VersionNo(1)));
    assert_eq!((plan.side, plan.amounts_offset), (Side::Sell, 68));
    assert_eq!((plan.amount_out, plan.unspent), (u(2_602_452), u(1_000)));
    assert_eq!(plan.max_amount_in, u(5_000_000_000_000));
    let enforced = Enforced {
        limit_tick: Some(Tick(34_333_295)),
        max_in: Some(u(1_111_000)),
        min_out: Some(u(2_589_440)),
        deadline: None,
    };
    assert_eq!(plan.build.enforced, enforced);
    let fill = EstimatedFill {
        tick: Tick(BID),
        base: u(1_110_000),
        quote: u(2_602_583),
    };
    let take = EstimatedTake {
        fills: vec![fill],
        flips: Vec::new(),
        amount_in: u(1_110_000),
        amount_out: u(2_602_452),
        average_price: Some("2.344669369369369369".to_owned()),
        fee: u(131),
        gas: Some(78_800),
    };
    assert_eq!(plan.build.estimated, Some(take));
    let need = Need {
        token: BASE,
        spender: ROUTER,
        amount: u(1_111_000),
    };
    assert_eq!((plan.build.to, plan.build.value), (ROUTER, U256::ZERO));
    assert_eq!(plan.build.needs, [need]);
    let Call::Router(RouterCall::Swap(call)) = &plan.build.main else {
        panic!("a swap")
    };
    assert_eq!((call.take.amount, call.take.mode), (U256::ZERO, 0));
    assert_eq!(call.dest.recipient, Address::ZERO);
}

/// Spec: BACKEND_API 3.7 (a buy of the market's base when `tokenIn` is its quote); TRANSACTIONS 3 ("Swaps": in quote
/// mode); OLO_ROUTER (the recipe: 1,111,000 quote buy 470,000 for 1,102,521)
#[test]
fn a_buy_by_its_tokens() {
    let plan = planned_on(&worked(), &swap(QUOTE, 1_111_000)).unwrap();
    assert_eq!((plan.side, plan.amount_out), (Side::Buy, u(470_000)));
    assert_eq!(plan.unspent, u(8_479));
    // 470,000 × 0.995 = 467,650, and 2.34567 × 1.005 = 2.35739835, down to 2.35739.
    assert_eq!(plan.build.enforced.min_out, Some(u(467_650)));
    assert_eq!(plan.build.enforced.limit_tick, Some(Tick(34_335_739)));
    let Call::Router(RouterCall::Swap(call)) = &plan.build.main else {
        panic!("a swap")
    };
    assert_eq!(
        (call.take.amount, call.take.mode),
        (U256::ZERO, mode::QUOTE)
    );
    // Every unit of Bob's ask: 5e12 × 2.34567 = 11,728,350,000,000 and a fee of 586,417,500.
    assert_eq!(plan.max_amount_in, u(11_728_936_417_500));
}

/// Spec: TRANSACTIONS 3 ("Swaps", "The list": the orders picked, best price first, then backups by price until they
/// cover the base it fills once more, at most 16: none past `limitTick`; the estimate is the walk of that whole list,
/// and `maxAmountIn` the input that fills every order in it)
#[test]
fn a_swaps_list_goes_on_to_its_limit() {
    let mut chain = market(50);
    // Bids of 600,000: 2.34467, then 500, 1,000 and 1,500 ticks lower; 50 bps from the first is 1,172 ticks.
    for i in 0..4 {
        rest(&mut chain, bob(), BID - 500 * i, true, u(600_000), 1 + i);
    }
    let plan = planned_on(&chain, &swap(BASE, 600_000)).unwrap();
    assert_eq!(listed(&plan), [(1, BID), (2, BID - 500)]);
    assert_eq!(plan.max_amount_in, u(1_200_000));
    // 700,000 take 100,000 of the second, whose 500,000 left are no backup: 700,000 more are wanted. The average is
    // 2.3439557, and 50 bps under it 1,243 ticks below the best.
    let plan = planned_on(&chain, &swap(BASE, 700_000)).unwrap();
    assert_eq!(listed(&plan), [(1, BID), (2, BID - 500), (3, BID - 1_000)]);
    assert_eq!(plan.max_amount_in, u(1_800_000));
    // Bids 200 ticks apart: of 650,000 the second gives 50,000. Its 550,000 left are no backup, so two more are named.
    let mut chain = market(50);
    for i in 0..5 {
        rest(&mut chain, bob(), BID - 200 * i, true, u(600_000), 1 + i);
    }
    let plan = planned_on(&chain, &swap(BASE, 650_000)).unwrap();
    assert_eq!(listed(&plan).len(), 4);
    assert_eq!(plan.max_amount_in, u(2_400_000));
    // At most 16, however little they cover.
    let mut chain = worked();
    for i in 1..=20 {
        rest(&mut chain, alice(), BID - i, true, u(1_000), 10 + i);
    }
    let from = SwapRequest {
        from: carol(),
        ..swap(BASE, 5_000_000_000_000)
    };
    assert_eq!(listed(&planned_on(&chain, &from).unwrap()).len(), 17);
    // The sender's own orders are none of them (TRANSACTIONS 3, "Own orders").
    let own = planned_on(&chain, &swap(BASE, 5_000_000_000_000)).unwrap();
    assert_eq!(listed(&own), [(2, BID)]);
}

/// Spec: TRANSACTIONS 3 ("Swaps", "The market": every market of the two tokens that is not proprietary, or the one the
/// request names; "Better": what it gives, then the lower market); BACKEND_API 3.7 (either of the two tokens its base)
#[test]
fn the_market_that_gives_the_most_is_taken() {
    let mut chain = market(300);
    rest(&mut chain, bob(), BID, true, u(5_000_000_000_000), 1);
    let sale = swap(BASE, 1_000_000);
    // Market 2 at 50 ppm in place of 300: the same bid gives more after its fee, 118 in place of 704.
    list(&mut chain, 2, 50, false);
    rest_in(&mut chain, 2, (BID, true), u(5_000_000_000_000), 1);
    let plan = planned_on(&chain, &sale).unwrap();
    assert_eq!((plan.market, plan.amount_out), (MarketId(2), u(2_344_552)));
    // Market 3 sells the quote token for the base token at 0.426: 1,000,000 are 999,950 and a fee of 50, which buy
    // 2,347,300.
    list(&mut chain, 3, 50, true);
    let ask = crate::protocol::grid::tick_at(426_000, -6).unwrap().0;
    rest_in(&mut chain, 3, (ask, false), u(500_000_000), 1);
    let plan = planned_on(&chain, &sale).unwrap();
    assert_eq!((plan.market, plan.side), (MarketId(3), Side::Buy));
    assert_eq!(plan.amount_out, u(2_347_300));
    // The one named, whatever the others give.
    let named = SwapRequest {
        market: Some(MarketId(1)),
        ..sale
    };
    let plan = planned_on(&chain, &named).unwrap();
    assert_eq!((plan.market, plan.amount_out), (MarketId(1), u(2_343_966)));
    // As much from two: the lower one.
    let mut alike = worked();
    list(&mut alike, 2, 50, false);
    rest_in(&mut alike, 2, (BID, true), u(5_000_000_000_000), 1);
    assert_eq!(planned_on(&alike, &sale).unwrap().market, MarketId(1));
}

/// Spec: TRANSACTIONS 3 ("Swaps", "The market": the markets whose gas is priced are compared net of it, the others
/// before it, and the best of each before it); BACKEND_API 3.7 (net of gas)
#[test]
fn a_market_with_no_gas_price_is_compared_before_gas() {
    // Market 1 gives a million's worth in ten bids, market 2 in one, 40 ticks lower.
    let mut chain = market(50);
    for pos in 1..=10 {
        rest(&mut chain, bob(), BID, true, u(100_000), pos);
    }
    list(&mut chain, 2, 50, false);
    rest_in(&mut chain, 2, (BID - 40, true), u(1_000_000), 1);
    let taken = |chain: &Chain, gas| {
        let view = Overlay::new(&chain.state);
        plan(&view, &swap(BASE, 1_000_000), &ctx(gas))
            .unwrap()
            .market
    };
    // 40 ticks are 400 wei; nine more bids 558 at 1/100 wei a gas, 55.8 at 1/1,000.
    assert_eq!(taken(&chain, Some((1, 100))), MarketId(2));
    assert_eq!(taken(&chain, Some((1, 1_000))), MarketId(1));
    // A third market, whose quote prices no gas, gives next to nothing for the whole input: the two are compared as
    // before.
    list(&mut chain, 3, 50, true);
    let tick = |mantissa, exp| crate::protocol::grid::tick_at(mantissa, exp).unwrap().0;
    let worthless = (tick(500_000, 0), false);
    rest_in(&mut chain, 3, worthless, u(1_000), 1);
    assert_eq!(taken(&chain, Some((1, 100))), MarketId(2));
    assert_eq!(taken(&chain, Some((1, 1_000))), MarketId(1));
    // It gives 2,344,500 at P 0.4265, more than market 2's 2,344,153 and less than market 1's 2,344,552: it is taken
    // when market 2 is the best of the others, though market 1 gives more than either. Where market 1 is the best of
    // them it stands, though its gas, 134 wei, leaves it 2,344,418.
    rest_in(&mut chain, 3, (tick(426_500, -6), false), u(5_000_000), 2);
    assert_eq!(taken(&chain, Some((1, 100))), MarketId(3));
    assert_eq!(taken(&chain, Some((1, 1_000))), MarketId(1));
}

/// Spec: BACKEND_API 3.7 ("All of it, or a refusal": the best take, and `unspent` is dust); TRANSACTIONS 3 (dust: less
/// than a unit of an order at most twice as bad as the take's average)
#[test]
fn a_worthless_order_makes_no_market_whole() {
    // Market 1 is deep. Market 2 holds 100,000,000 a hundred ticks better, and an order far away: one wei for more than
    // any budget, or a bid of 6 wei for 2^112 − 1.
    let largest = (U256::from(1u8) << 112) - u(1);
    let input = 1_000_000_000_000;
    for (token_in, near, far) in [
        (QUOTE, (ASK - 100, false), (66_599_999, u(1))),
        (BASE, (BID + 100, true), (4_500_000, largest)),
    ] {
        let mut chain = worked();
        list(&mut chain, 2, 50, false);
        rest_in(&mut chain, 2, near, u(100_000_000), 1);
        rest_in(&mut chain, 2, (far.0, near.1), far.1, 2);
        let plan = planned_on(&chain, &swap(token_in, input)).unwrap();
        assert_eq!(plan.market, MarketId(1));
        // 1e12 of quote are 999,950,002,499 and a fee: 42,629,611 units of 10,000 at 2.34567, and 6,554 left.
        if token_in == QUOTE {
            assert_eq!(plan.amount_out, u(426_296_110_000));
        }
        assert!(plan.unspent < u(23_458), "{}", plan.unspent);
        // Market 2 alone is refused, with what it holds.
        let named = SwapRequest {
            market: Some(MarketId(2)),
            ..swap(token_in, input)
        };
        let Err(BuildError::Engine(EngineError::InsufficientDepth { max_amount_in })) =
            planned_on(&chain, &named)
        else {
            panic!("a market short of the input")
        };
        assert!(max_amount_in.unwrap() < u(300_000_000), "{max_amount_in:?}");
    }
    // What is less than a unit of the one order there is, all of it filled, is dust as well.
    let plan = planned_on(&worked(), &swap(BASE, 5_000_000_009_999)).unwrap();
    assert_eq!(plan.unspent, u(9_999));
}

/// Spec: BACKEND_API 3.7 ("All of it, or a refusal": the best take, a short one too; `maxAmountIn` what it spends);
/// TRANSACTIONS 3 ("Swaps", "The market"; "Better": filling more counts for giving more alone)
#[test]
fn a_short_take_that_gives_as_much_refuses_the_swap() {
    // Market 1 bids for 99% of the sale at 2.34467. Market 2 bids for all of it, for 20,000 wei.
    let sale = 1_000_000_000_000;
    let mut chain = market(50);
    rest(&mut chain, bob(), BID, true, u(sale / 100 * 99), 1);
    list(&mut chain, 2, 50, false);
    let cent = crate::protocol::grid::tick_at(200_000, -13).unwrap().0;
    rest_in(&mut chain, 2, (cent, true), u(sale), 1);
    let refused = EngineError::InsufficientDepth {
        max_amount_in: Some(u(sale / 100 * 99)),
    };
    for gas in [None, Some((1, 100))] {
        let plan = |amount| plan(&Overlay::new(&chain.state), &swap(BASE, amount), &ctx(gas));
        assert_eq!(plan(sale), Err(BuildError::Engine(refused)));
        // That much is swapped, for all that market 1 gives.
        let most = plan(sale / 100 * 99).unwrap();
        assert_eq!((most.market, most.unspent), (MarketId(1), U256::ZERO));
        assert_eq!(most.amount_out, u(2_321_107_238_835));
    }
    // With the last 1% at a price that gives a wei more than market 1 does, the swap is market 2's.
    let dear = crate::protocol::grid::tick_at(232_200, -5).unwrap().0;
    rest_in(&mut chain, 2, (dear, true), u(sale), 2);
    let whole = planned_on(&chain, &swap(BASE, sale)).unwrap();
    assert_eq!((whole.market, whole.unspent), (MarketId(2), U256::ZERO));
}

/// Spec: BACKEND_API 3.7 ("All of it, or a refusal": `maxAmountIn` what the best take spends, 0 when no market has an
/// order), 1.5 (less than a unit is another refusal); TRANSACTIONS
/// 3 ("Swaps")
#[test]
fn too_little_depth_is_refused_with_the_most_that_fills() {
    let mut chain = market(50);
    rest(&mut chain, bob(), BID, true, u(600_000), 1);
    rest(&mut chain, bob(), BID - 500, true, u(300_000), 2);
    list(&mut chain, 2, 50, false);
    rest_in(&mut chain, 2, (BID + 100, true), u(700_000), 1);
    let refused = |chain: &Chain, req: &SwapRequest| match planned_on(chain, req) {
        Err(BuildError::Engine(e)) => e,
        other => panic!("{other:?}"),
    };
    let short = |max: u64| EngineError::InsufficientDepth {
        max_amount_in: Some(u(max)),
    };
    assert_eq!(refused(&chain, &swap(BASE, 900_001)), short(900_000));
    // That much is filled, by market 1 alone though market 2's price is better.
    let most = planned_on(&chain, &swap(BASE, 900_000)).unwrap();
    assert_eq!((most.market, most.unspent), (MarketId(1), U256::ZERO));
    // The other side has no order.
    assert_eq!(refused(&chain, &swap(QUOTE, 1_000)), short(0));
    // A buy's most is what every ask costs, fee included, and that much fills them all.
    rest(&mut chain, bob(), ASK, false, u(1_000_000), 3);
    // 3 more is one more unit, and 1 or 2 are dust.
    assert_eq!(refused(&chain, &swap(QUOTE, 2_345_791)), short(2_345_788));
    let dust = planned_on(&chain, &swap(QUOTE, 2_345_790)).unwrap();
    assert_eq!((dust.amount_out, dust.unspent), (u(1_000_000), u(2)));
    let most = planned_on(&chain, &swap(QUOTE, 2_345_788)).unwrap();
    assert_eq!((most.amount_out, most.unspent), (u(1_000_000), U256::ZERO));
    // Bob's worked bid fills units of 10,000.
    assert_eq!(
        refused(&worked(), &swap(BASE, 9_999)),
        EngineError::BelowUnit
    );
}

/// Spec: TRANSACTIONS 3 ("Flips": `swapRoute` of one hop, FROM_PAYER | TO_RECIPIENT | FLIPS with a keep of 0);
/// BACKEND_API 3.7 (`amountsOffset` 4 in it), 3.3 (`maxFlips`)
#[test]
fn a_swap_with_a_flip_is_a_route_of_one_hop() {
    let mut chain = hosting(50);
    rest(&mut chain, bob(), ASK, false, u(5_000_000_000_000), 1);
    pending_ask(&mut chain, 1, (ASK - 1_000, u(1_000_000), U256::ZERO), 100);
    let view = Overlay::new(&chain.state);
    let buy = swap(QUOTE, 2_335_787);
    let with = plan(&view, &buy, &ctx(Some((1, 10)))).unwrap();
    assert_eq!((with.amount_out, with.amounts_offset), (u(1_000_000), 4));
    let take = with.build.estimated.unwrap();
    assert_eq!((take.flips.len(), take.gas), (1, Some(148_800)));
    assert_eq!(take.flips[0].order_list_id(), format!("{:#x}:1", clone()));
    let Call::Router(RouterCall::SwapRoute { hops, .. }) = &with.build.main else {
        panic!("a route")
    };
    let bits = hop::FROM_PAYER | hop::TO_RECIPIENT | hop::FLIPS;
    assert_eq!((hops.len(), hops[0].take.router), (1, bits));
    assert_eq!(
        (hops[0].keep, hops[0].take.amount),
        (U256::ZERO, U256::ZERO)
    );
    let none = SwapRequest {
        max_flips: Some(0),
        ..buy
    };
    let without = plan(&view, &none, &ctx(Some((1, 10)))).unwrap();
    assert_eq!(without.amounts_offset, 68);
    // 2,335,787 buy 99 units of 10,000 of Bob's ask.
    assert_eq!(without.amount_out, u(990_000));
}

/// The parameter that a swap on the worked market is refused for, the router's WETH its base token.
fn refused_for(change: impl FnOnce(&mut SwapRequest)) -> &'static str {
    let chain = worked();
    let weth = BuildContext {
        weth: Some(BASE),
        ..ctx(None)
    };
    let mut req = swap(BASE, 1_111_000);
    change(&mut req);
    match plan(&Overlay::new(&chain.state), &req, &weth) {
        Err(BuildError::Illegal(e)) => e.parameter,
        other => panic!("{other:?}"),
    }
}

/// Spec: TRANSACTIONS 1 ("Slippage": at 10,000 the least output is 0 and `limitTick` a sale's lowest maker tick and
/// about twice a buy's average price), 3 ("Swaps"); BACKEND_API 3.7 (`enforced`, "Changing the amounts at run time"):
/// the call spends all that it finds, down to nothing
#[test]
fn a_swap_with_a_slippage_of_everything_holds_no_output() {
    // Twice P 2.34567 is 4.69134; no maker rests a bid under tick 3,600,000 (OLO_INDEXING 6).
    let twice = crate::protocol::grid::tick_at(469_134, -5).unwrap();
    for (token_in, limit) in [(BASE, Tick(3_600_000)), (QUOTE, twice)] {
        let chain = worked();
        let req = SwapRequest {
            slippage_bps: 10_000,
            ..swap(token_in, 1_111_000)
        };
        let made = planned_on(&chain, &req).unwrap();
        let usual = planned_on(&chain, &swap(token_in, 1_111_000)).unwrap();
        let enforced = Enforced {
            limit_tick: Some(limit),
            max_in: Some(u(1_111_000)),
            min_out: Some(U256::ZERO),
            deadline: None,
        };
        assert_eq!(made.build.enforced, enforced);
        assert_eq!(
            (made.amount_out, made.unspent),
            (usual.amount_out, usual.unspent)
        );
        let Call::Router(call) = &made.build.main else {
            panic!("a router call")
        };
        let router = RouterContext {
            router: ROUTER,
            book: book(),
            weth: None,
            weth_address: None,
            sender: alice(),
            value: U256::ZERO,
            now: chain.state.book().cursor().time,
        };
        let out = replay(&mut Overlay::new(&chain.state), call, &router).unwrap();
        assert_eq!(
            (out.received, out.charged),
            (made.amount_out, u(1_111_000) - made.unspent)
        );
        // By inclusion Bob's order holds 10,000 of base: the call fills that and leaves the rest with the payer.
        let mut later = worked();
        let pos = if token_in == BASE { 2 } else { 1 };
        fill(&mut later, pos, 1, u(5_000_000_000_000 - 10_000));
        let out = replay(&mut Overlay::new(&later.state), call, &router).unwrap();
        assert!(!out.received.is_zero() && out.received * u(40) < made.amount_out);
        assert!(out.charged < u(24_000), "{}", out.charged);
    }
}

/// Spec: BACKEND_API 3.7 (the fields; "Refusals of its own": one token for itself, or the native token for the router's
/// WETH), 1.5 (a `maxFlips` above 64); TRANSACTIONS 1 (`slippageBps` at most 10,000), 3 ("Recipient", "Deadline": one
/// at the view's own time)
#[test]
fn a_swap_with_a_field_no_call_takes_is_refused_by_its_name() {
    for amount in [U256::ZERO, U256::from(1u8) << 112] {
        assert_eq!(refused_for(|req| req.amount_in = amount), "amountIn");
    }
    assert_eq!(refused_for(|req| req.slippage_bps = 10_001), "slippageBps");
    assert_eq!(refused_for(|req| req.max_flips = Some(65)), "maxFlips");
    assert_eq!(refused_for(|req| req.token_out = BASE), "tokenOut");
    let a_wrap = |req: &mut SwapRequest| (req.native_in, req.token_out) = (true, BASE);
    assert_eq!(refused_for(a_wrap), "tokenOut");
    // The quote token is no native ETH.
    assert_eq!(refused_for(|req| req.native_out = true), "tokenOut");
    let from_quote = |req: &mut SwapRequest| {
        (req.native_in, req.token_in, req.token_out) = (true, QUOTE, BASE);
    };
    assert_eq!(refused_for(from_quote), "tokenIn");
    let now = worked().state.book().cursor().time;
    assert_eq!(refused_for(|req| req.deadline = Some(now)), "deadline");
    for to in [Address::ZERO, ROUTER, book(), base_token()] {
        assert_eq!(refused_for(|req| req.recipient = Some(to)), "recipient");
    }
    assert_eq!(
        refused_for(|req| req.market = Some(MarketId(9))),
        "marketId"
    );
}

/// Spec: BACKEND_API 3.7 ("Refusals of its own": no market of the two tokens; a `tokenOut` known to take a fee on
/// transfer), TRANSACTIONS 3 ("Swaps": a proprietary market only when it is named)
#[test]
fn a_swap_with_no_market_to_take_is_refused() {
    let mut chain = worked();
    let sale = swap(BASE, 1_111_000);
    let other_token = SwapRequest {
        token_out: TokenId(3),
        ..sale
    };
    let no_market = Err(BuildError::Engine(EngineError::NoMarket));
    assert_eq!(planned_on(&chain, &other_token), no_market);
    let mut takes_a_fee = ctx(None);
    takes_a_fee.fee_on_transfer.insert(QUOTE);
    let refused = plan(&Overlay::new(&chain.state), &sale, &takes_a_fee);
    let constraint = "minOut";
    assert_eq!(refused, Err(BuildError::Unenforceable { constraint }));
    // A proprietary market with the better price is left out, but for a swap that names it.
    let config = crate::state::test_support::logs::Config {
        proprietary: true,
        ..market_config(2, 1, 2, 50)
    };
    chain.ok(&[vec![
        market_listed(2, base_token(), quote_token(), config.word()),
        proprietary_market_listed(2, bob(), Address::repeat_byte(0x99)),
    ]]);
    rest_in(&mut chain, 2, (BID + 100, true), u(5_000_000_000_000), 1);
    let market = |market| {
        let req = SwapRequest { market, ..sale };
        planned_on(&chain, &req).unwrap().market
    };
    assert_eq!(market(None), MarketId(1));
    assert_eq!(market(Some(MarketId(2))), MarketId(2));
}

/// Spec: BACKEND_API 3.7 (native ETH in: the call's value is `amountIn`, no approval; out: unwrapped to the recipient);
/// TRANSACTIONS 2 (native ETH), 3 ("Recipient", "Deadline")
#[test]
fn native_eth_goes_in_by_value_and_out_unwrapped() {
    let chain = worked();
    let view = Overlay::new(&chain.state);
    let weth = BuildContext {
        weth: Some(BASE),
        ..ctx(None)
    };
    let sale = SwapRequest {
        native_in: true,
        recipient: Some(FRIEND),
        ..swap(BASE, 1_111_000)
    };
    let sold = plan(&view, &sale, &weth).unwrap().build;
    assert_eq!((sold.value, sold.needs.len()), (u(1_111_000), 0));
    let later = chain.state.book().cursor().time + 60;
    let buy = SwapRequest {
        native_out: true,
        recipient: Some(FRIEND),
        deadline: Some(later),
        ..swap(QUOTE, 1_111_000)
    };
    let bought = plan(&view, &buy, &weth).unwrap().build;
    assert_eq!((bought.value, bought.needs[0].token), (U256::ZERO, QUOTE));
    assert_eq!(bought.enforced.deadline, Some(later));
    let Call::Router(call) = &bought.main else {
        panic!("a router call")
    };
    let dest = call.one_take().unwrap().dest;
    assert_eq!(
        (dest.recipient, dest.deadline, dest.unwrap),
        (FRIEND, later, true)
    );
}

/// Spec: BACKEND_API 3.7, OLO_ROUTER ("Interface": native ETH in is the call's value, `unwrap` delivers it),
/// TRANSACTIONS 3 ("Flips"): a swap that carries a flip is a `swapRoute`, which takes and gives native ETH as a `swap`
/// does
#[test]
fn a_route_with_a_flip_takes_and_gives_native_eth() {
    // The market's base is the router's WETH. A flip waits on each side, a thousand ticks better than what rests.
    let mut chain = hosting(50);
    rest(&mut chain, bob(), ASK, false, u(5_000_000_000_000), 1);
    rest(
        &mut chain,
        bob(),
        BID - 4_000,
        true,
        u(5_000_000_000_000),
        2,
    );
    pending_ask(&mut chain, 1, (ASK - 1_000, u(1_000_000), U256::ZERO), 100);
    host(
        &mut chain,
        2,
        1,
        (BID - 3_000, U256::ZERO, 201),
        (ASK + 1_000, u(1_000_000), 200),
    );
    fill(&mut chain, 200, 1, u(1_000_000));
    let view = Overlay::new(&chain.state);
    let weth = BuildContext {
        weth: Some(BASE),
        ..ctx(Some((1, 100)))
    };
    let run = |req: &SwapRequest| {
        let plan = plan(&view, req, &weth).unwrap();
        let Call::Router(call @ RouterCall::SwapRoute { .. }) = &plan.build.main else {
            panic!("a route")
        };
        let router = RouterContext {
            router: ROUTER,
            book: book(),
            weth: Some(BASE),
            weth_address: Some(base_token()),
            sender: alice(),
            value: plan.build.value,
            now: chain.state.book().cursor().time,
        };
        let out = replay(&mut Overlay::new(&chain.state), call, &router).unwrap();
        assert_eq!(
            (out.received, out.charged),
            (plan.amount_out, req.amount_in - plan.unspent)
        );
        (
            plan.build.value,
            plan.build.needs.len(),
            call.one_take().unwrap().dest,
        )
    };
    let sale = SwapRequest {
        native_in: true,
        recipient: Some(FRIEND),
        ..swap(BASE, 1_000_000)
    };
    // The value is the whole input, and nothing is approved.
    let (value, needs, dest) = run(&sale);
    assert_eq!((value, needs), (u(1_000_000), 0));
    assert_eq!((dest.recipient, dest.unwrap), (FRIEND, false));
    let buy = SwapRequest {
        native_out: true,
        recipient: Some(FRIEND),
        ..swap(QUOTE, 2_335_787)
    };
    let (value, needs, dest) = run(&buy);
    assert_eq!((value, needs), (U256::ZERO, 1));
    assert_eq!((dest.recipient, dest.unwrap), (FRIEND, true));
}

/// Spec: TRANSACTIONS 3 ("Swaps", "The list": the orders picked, then backups up to `limitTick`): the take built is the
/// one chosen, though under the limit it sets another would stand
#[test]
fn the_take_built_is_the_one_chosen() {
    // Bob's bid fills all of the sale but 5,000: dust to his other one, 5% lower, in units of 10,000. Half a percent
    // lower Carol bids for 10, which price alone takes, and a flip would add 6,000. Neither is worth its gas.
    let mut chain = hosting(50);
    let (near, lower) = (BID - 1_170, BID - 11_700);
    rest(&mut chain, bob(), BID, true, u(1_000_005), 1);
    rest(&mut chain, bob(), lower, true, u(5_000_000_000_000), 2);
    rest(&mut chain, carol(), near, true, u(10), 3);
    let ask = (ASK + 2_500, u(6_000), 100);
    host(&mut chain, 1, 1, (near, U256::ZERO, 101), ask);
    fill(&mut chain, 100, 1, u(6_000));
    let sale = SwapRequest {
        slippage_bps: 0,
        ..swap(BASE, 1_005_005)
    };
    // The limit is their price, which leaves the lower bid out: there the 5,000 are more than dust, and the best take
    // would carry the flip.
    let plan = plan(&Overlay::new(&chain.state), &sale, &ctx(Some((1, 1)))).unwrap();
    assert_eq!(plan.build.enforced.limit_tick, Some(Tick(near)));
    assert!(plan.build.estimated.unwrap().flips.is_empty());
    assert_eq!(plan.unspent, u(4_990));
}

/// Spec: BACKEND_API 3.7 ("All of it, or a refusal": `maxAmountIn`), when what runs out is the 1,000 orders a take
/// fills at most (TRANSACTIONS 3, "Flips", the dearest call)
#[test]
fn a_refusal_at_the_most_orders_a_take_fills_says_what_it_swaps() {
    // 1,100 bids of 1,000 to 100,900 base, a tick apart.
    let mut chain = market(50);
    for i in 0..1_100u32 {
        let base = u(1_000 + 100 * u64::from(i * 7_919 % 1_000));
        rest(&mut chain, bob(), BID - i, true, base, i + 1);
    }
    for gas in [None, Some((1, 10)), Some((1_000, 1))] {
        let plan = |amount| plan(&Overlay::new(&chain.state), &swap(BASE, amount), &ctx(gas));
        let Err(BuildError::Engine(EngineError::InsufficientDepth { max_amount_in })) =
            plan(1_000_000_000)
        else {
            panic!("more than 1,000 orders hold")
        };
        let most = plan(max_amount_in.unwrap().to::<u64>()).unwrap();
        assert_eq!(most.unspent, U256::ZERO);
        // The orders past those are no part of it.
        assert!(most.build.estimated.unwrap().fills.len() < 1_100);
    }
}
