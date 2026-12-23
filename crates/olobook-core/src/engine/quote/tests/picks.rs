//! Picking orders (TRANSACTIONS 3, "Picking orders") on OLO_INDEXING 6's worked market (6/6 decimals, 50 ppm; the ask's
//! tick is P 2.34567 and the bid's 2.34467, a tick 0.00001), each take worked out by hand. An order adds 6,200 gas, a
//! slot 7,800 and each of its orders 1,000, to a call of 72,600.

use alloy_primitives::U512;

use super::*;
use crate::engine::book::{SideFilter, side};
use crate::engine::gas::{GasPrice, TAKE_GAS};
use crate::engine::jit;
use crate::engine::quote::pick::{Limits, Need, Offer, Offers, Pick, Picker};
use crate::protocol::ids::Slot;
use crate::state::OrderKey;

/// `num / den` quote wei a gas.
fn at(num: u64, den: u64) -> Option<GasPrice> {
    GasPrice::new(u(num), u(den))
}

fn request(fixed: Fixed, gas: Option<GasPrice>) -> TakeRequest {
    let mut req = TakeRequest::new(MarketId(1), fixed, None);
    req.gas = gas;
    req
}

fn take(chain: &Chain, fixed: Fixed, gas: Option<GasPrice>) -> TakeQuote {
    quote(&Overlay::new(&chain.state), &request(fixed, gas)).unwrap()
}

/// The positions of the pool orders filled, each with its base.
fn filled(q: &TakeQuote) -> Vec<(u32, u64)> {
    let fills = q.outcome.fills.iter().map(|f| {
        let OrderKey::Pool((_, _, pos)) = f.order else {
            panic!("a pool order")
        };
        (pos.0, u64::from(f.units) * 10u64.pow(u32::from(f.q)))
    });
    fills.collect()
}

/// Alice's ask of 10,000 a hundred ticks better than Bob's of 5e12: position 1 at P 2.34467, position 2 at P 2.34567.
fn small_ask_first() -> Chain {
    let mut chain = market(50);
    rest(&mut chain, alice(), ASK - 100, false, u(10_000), 1);
    rest(&mut chain, bob(), ASK, false, u(5_000_000_000_000), 2);
    chain
}

/// Spec: TRANSACTIONS 3 ("Picking orders": each time the best price per unit once the gas it adds is counted; "a small
/// order at the best price can cost more than a larger one behind it"); BACKEND_API 3.3 (`gas`: 72,600, and what its
/// orders add; the amounts are the tokens' alone)
#[test]
fn a_small_order_is_passed_over_when_it_saves_less_than_its_gas() {
    let chain = small_ask_first();
    let million = Fixed::BaseOut(u(1_000_000));
    // At 1/100 wei a gas an order costs 62 wei, and the small ask saves 10,000 × 0.001 = 10. Bob's ask alone: quote
    // 2,345,670, fee ceil(117.28) = 118.
    let q = take(&chain, million, at(1, 100));
    assert_eq!(filled(&q), [(2, 1_000_000)]);
    assert_eq!((q.outcome.quote_amount, q.gas), (u(2_345_788), 78_800));
    // At 1/1,000 it costs 6.2: both. Quote 10,000 × 2.34467 + 990,000 × 2.34567 = 2,345,660, fee 118.
    let q = take(&chain, million, at(1, 1_000));
    assert_eq!(filled(&q), [(1, 10_000), (2, 990_000)]);
    assert_eq!((q.outcome.quote_amount, q.gas), (u(2_345_778), 85_000));
    // By price alone it is taken whatever gas costs.
    assert_eq!(filled(&take(&chain, million, None)), filled(&q));
}

/// Spec: TRANSACTIONS 3 ("Picking orders"), for each amount a request fixes (BACKEND_API 3.2): the same small order is
/// passed over, and the take is what the request's row says of the orders left
#[test]
fn every_kind_of_request_picks_alike() {
    // A budget of what 1,000,000 costs at P 2.34567: 2,345,670 and a fee of 118.
    let chain = small_ask_first();
    let q = take(&chain, Fixed::QuoteIn(u(2_345_788)), at(1, 100));
    assert_eq!(filled(&q), [(2, 1_000_000)]);
    assert_eq!((q.params.amount, q.residual), (u(2_345_788), U256::ZERO));
    // The bids: Alice's 10,000 at P 2.34567, a hundred ticks better than Bob's at P 2.34467.
    let mut chain = market(50);
    rest(&mut chain, alice(), BID + 100, true, u(10_000), 1);
    rest(&mut chain, bob(), BID, true, u(5_000_000_000_000), 2);
    let q = take(&chain, Fixed::BaseIn(u(1_000_000)), at(1, 100));
    // Quote 2,344,670, fee ceil(117.23) = 118.
    assert_eq!(filled(&q), [(2, 1_000_000)]);
    assert_eq!(q.outcome.quote_amount, u(2_344_552));
    let q = take(&chain, Fixed::QuoteOut(u(2_344_552)), at(1, 100));
    assert_eq!(filled(&q), [(2, 1_000_000)]);
    assert_eq!(q.outcome.quote_amount, u(2_344_552));
    let q = take(&chain, Fixed::BaseIn(u(1_000_000)), at(1, 1_000));
    assert_eq!(filled(&q), [(1, 10_000), (2, 990_000)]);
}

/// Spec: TRANSACTIONS 3 ("What an order adds": 7,800 for a batch slot, once, and 1,000 for each of its orders; an order
/// is weighed "at the amount the take still needs from it"; the orders picked are named best price first)
#[test]
fn a_slots_further_orders_cost_only_their_own_gas() {
    let mut chain = market(50);
    let million = u(1_000_000);
    let slot = [
        Some((ASK, false, million)),
        Some((ASK + 30, false, million)),
        None,
        None,
    ];
    post(&mut chain, alice(), 3, slot);
    rest(&mut chain, bob(), ASK + 20, false, million, 1);
    // At 1/100 wei a gas, after the slot's first million 100,000 are left: Bob's ask costs 100,000 × 0.0002 + 62 = 82
    // more than the best price, the slot's second order 100,000 × 0.0003 + 10 = 40.
    let q = take(&chain, Fixed::BaseOut(u(1_100_000)), at(1, 100));
    let key = (MarketId(1), VersionNo(1), alice(), Slot(3));
    let fills: Vec<_> = q.outcome.fills.iter().map(|f| (f.order, f.units)).collect();
    assert_eq!(
        fills,
        [
            (OrderKey::Batch(key, 0), 1_000_000),
            (OrderKey::Batch(key, 1), 100_000)
        ]
    );
    // Quote 2,345,670 + 234,597, fee ceil(129.01) = 130.
    assert_eq!((q.outcome.quote_amount, q.gas), (u(2_580_397), 82_400));
    // By price alone Bob's ask is the second.
    let q = take(&chain, Fixed::BaseOut(u(1_100_000)), None);
    assert_eq!(q.gas, 72_600 + 8_800 + 6_200);
}

/// Spec: TRANSACTIONS 3 ("Picking orders": with gas counted, dust is taken up only by an order worth more than its
/// gas); BACKEND_API 3.2 (a sale's E ≤ X, what is not sold X − E); OLO_ROUTER (the recipe: sell 1,111,000, E =
/// 1,110,000 for 2,602,452)
#[test]
fn dust_is_left_when_it_is_not_worth_its_gas() {
    let mut chain = worked();
    // Bob's bid fills units of 10,000 and leaves 1,000; Alice's, a tick lower, fills them for 2,344.66 of quote.
    rest(&mut chain, alice(), BID - 1, true, u(5_000), 3);
    let sale = Fixed::BaseIn(u(1_111_000));
    let q = take(&chain, sale, at(1, 1));
    assert_eq!(filled(&q), [(2, 1_110_000)]);
    assert_eq!(q.outcome.quote_amount, u(2_602_452));
    assert_eq!((q.residual, q.complete), (u(1_000), true));
    // At 1/10 wei a gas the order costs 620: quote 2,602,583.7 + 2,344.66 = 2,604,928.36, fee ceil(130.25) = 131.
    let q = take(&chain, sale, at(1, 10));
    assert_eq!(filled(&q), [(2, 1_110_000), (3, 1_000)]);
    assert_eq!(q.outcome.quote_amount, u(2_604_797));
    assert_eq!((q.residual, q.complete), (U256::ZERO, true));
}

/// Spec: TRANSACTIONS 3 ("Picking orders", dust); BACKEND_API 3.2 (`A = Q`, the unspent quote at most FOK's maxLeft,
/// the larger of `Q − paid` and the list's largest stop bound); OLO_ROUTER (the recipe: spend 1,111,000, 470,000 for
/// 1,102,521, maxLeft 23,458)
#[test]
fn a_budgets_dust_is_not_spent_on_the_backups() {
    let mut chain = worked();
    // Bob's ask has 48 units of 10,000 left: the budget takes 47 and leaves 8,479.
    fill(&mut chain, 1, 1, u(5_000_000_000_000 - 480_000));
    // Behind it Alice's, whose units of 1 would take that for a gas of 18,600, and Bob's second, of 10,000 again.
    rest(&mut chain, alice(), ASK + 1, false, u(5_000), 3);
    rest(&mut chain, bob(), ASK + 2, false, u(5_000_000_000_000), 4);
    let view = Overlay::new(&chain.state);
    let mut req = request(Fixed::QuoteIn(u(1_111_000)), at(3, 1));
    req.fok = true;
    let q = quote(&view, &req).unwrap();
    assert_eq!(filled(&q), [(1, 470_000)]);
    assert_eq!((q.params.amount, q.residual), (u(1_111_000), u(8_479)));
    let listed = hex_list(&[(1, ASK), (4, ASK + 2)]);
    assert_eq!(q.list.encode().unwrap(), listed);
    // The stop bound of the dearer unit: ceil(23,456.9 × 1.00005).
    assert_eq!(q.params.max_left, u(23_459));
}

/// Spec: BACKEND_API 3.2 (an exact output's A is the smallest amount at or above it that the orders fill in whole
/// units, `maxLeft` A − X), TRANSACTIONS 3 ("Picking orders": what completes an exact output is no dust); OLO_ROUTER
/// (the recipe: buy exactly 1,111,000, B' = 1,120,000 for 2,627,283)
#[test]
fn an_exact_output_rounds_up_rather_than_pay_another_orders_gas() {
    let mut chain = worked();
    rest(&mut chain, alice(), ASK + 1, false, u(5_000), 3);
    let out = Fixed::BaseOut(u(1_111_000));
    let q = take(&chain, out, at(1, 1));
    assert_eq!(filled(&q), [(1, 1_120_000)]);
    assert_eq!(
        (q.params.amount, q.params.max_left),
        (u(1_120_000), u(9_000))
    );
    assert_eq!(q.outcome.quote_amount, u(2_627_283));
    // By price alone the finer ask absorbs the rest (OLO_INDEXING 6, "Absorbers").
    assert_eq!(
        filled(&take(&chain, out, None)),
        [(1, 1_110_000), (3, 1_000)]
    );
}

/// Spec: TRANSACTIONS 3 ("Better": the take that fills more of the request, dust aside; then the one that gives more
/// for what it pays, gas counted), between a market's versions (BACKEND_API 3.4, "One version")
#[test]
fn versions_are_compared_net_of_gas() {
    // Version 1 sells 1,100,000 as eleven orders, version 2 a million as one, 40 ticks dearer.
    let mut chain = market(50);
    for pos in 1..=11 {
        rest(&mut chain, bob(), ASK - 40, false, u(100_000), pos);
    }
    with_version_2(&mut chain, 50, 6_000, 1_000_000);
    let version = |base, gas| take(&chain, Fixed::BaseOut(u(base)), gas).version;
    // 40 ticks on 1,000,000 are 400 wei; nine orders more, 55,800 gas, are 558 at 1/100 wei a gas and 55.8 at 1/1,000.
    assert_eq!(version(1_000_000, at(1, 100)), VersionNo(2));
    assert_eq!(version(1_000_000, at(1, 1_000)), VersionNo(1));
    // Filling the request comes first, however much gas it takes: version 1 alone holds more than a million.
    let q = take(&chain, Fixed::BaseOut(u(1_100_000)), at(1, 1));
    assert_eq!((q.version, filled(&q).len()), (VersionNo(1), 11));
}

/// Spec: BACKEND_API 1.5 (nothing on offer, and less than one whole unit of the best order and of those at most 100 bps
/// worse, are two refusals)
#[test]
fn less_than_a_unit_is_not_an_empty_book() {
    let chain = worked();
    let view = Overlay::new(&chain.state);
    let refused = |fixed, gas| quote(&view, &request(fixed, gas)).unwrap_err();
    for gas in [None, at(1, 1)] {
        // Both orders fill units of 10,000.
        assert_eq!(
            refused(Fixed::BaseIn(u(9_999)), gas),
            EngineError::BelowUnit
        );
        assert_eq!(refused(Fixed::QuoteIn(u(10)), gas), EngineError::BelowUnit);
        let mut own = request(Fixed::BaseIn(u(10_000)), gas);
        own.exclude.insert(bob());
        assert_eq!(quote(&view, &own), Err(EngineError::NothingExecutable));
    }
}

/// Spec: TRANSACTIONS 3 ("The work": each pick weighs the 512 best-priced orders left, and any past them follow by
/// price)
#[test]
fn orders_past_the_first_512_follow_by_price() {
    let picked_first = |small: u32| {
        let mut chain = market(50);
        for i in 0..small {
            rest(&mut chain, alice(), ASK - 10, false, u(1_000), i + 2);
        }
        rest(&mut chain, bob(), ASK, false, u(5_000_000_000_000), 1);
        filled(&take(&chain, Fixed::BaseOut(u(100_000)), at(1, 1)))[0]
    };
    // Bob's ask saves ninety-nine orders' gas and costs 10 wei more; behind 512 others it is not weighed.
    assert_eq!(picked_first(511), (1, 100_000));
    assert_eq!(picked_first(512), (2, 1_000));
}

/// Spec: TRANSACTIONS 3 ("The work"): past the 512 weighed, each order follows once, whichever flips are left out
#[test]
fn an_order_past_the_first_512_is_picked_once() {
    // Two flips of 5,000 come first, and 600 orders of 1,000 behind them. Without the second flip the 512 weighed reach
    // an order further.
    let mut chain = hosting(50);
    for id in [1, 2] {
        let leg = (ASK - 10, u(5_000), U256::ZERO);
        pending_ask(&mut chain, id, leg, 10_000 * id);
    }
    for pos in 0..600 {
        rest(&mut chain, bob(), ASK, false, u(1_000), pos + 1);
    }
    let view = Overlay::new(&chain.state);
    let filter = SideFilter {
        version: None,
        resting: true,
        crossing: false,
    };
    let flips = jit::pending(&view, MarketId(1), false, &BTreeSet::new()).unwrap();
    let idle = BTreeSet::from([flips[1].0.pair()]);
    let flips = flips.into_iter().map(|(flip, order)| Offer {
        order,
        flip: Some(flip),
    });
    let resting = side(&view, MarketId(1), false, filter);
    let resting = resting.into_iter().map(|order| Offer { order, flip: None });
    let need = Need::of(Fixed::BaseOut(u(605_000)), 50).unwrap();
    let offers = Offers::new(flips.chain(resting).collect(), need).unwrap();
    let limits = Limits {
        orders: 1_000,
        flips: 64,
        idle: &idle,
        rests: false,
    };
    let picks = Picker::new(&offers, limits).with_gas(&TAKE_GAS, at(1, 1_000).unwrap());
    let picks = picks.unwrap().picks;
    let base = |pick: &Pick| {
        pick.units * U512::from(10u8).pow(U512::from(offers.all()[pick.at].order.order.q))
    };
    assert_eq!(picks.len(), 601);
    assert_eq!(picks.iter().map(base).sum::<U512>(), U512::from(605_000u32));
}

/// Spec: BACKEND_API 3.2 (an exact quote output: the smallest budget that receives it); TRANSACTIONS 3 ("Picking
/// orders": until the request is filled)
#[test]
fn an_exact_output_that_the_first_order_gives_takes_no_other() {
    // Bob's bid of 1,000,000 at P 2.34467 gives 2,344,670 less a fee of 118, and behind it waits a flip.
    let mut chain = hosting(50);
    rest(&mut chain, bob(), BID, true, u(1_000_000), 1);
    host(
        &mut chain,
        1,
        1,
        (BID - 10, U256::ZERO, 101),
        (ASK, u(1_000_000), 100),
    );
    fill(&mut chain, 100, 1, u(1_000_000));
    let view = Overlay::new(&chain.state);
    for gas in [at(1, 1_000_000), None] {
        for (amount, flips) in [(2_344_552, 0), (2_344_553, 1)] {
            let mut req = request(Fixed::QuoteOut(u(amount)), gas);
            req.max_flips = 64;
            let q = quote(&view, &req).unwrap();
            assert!(q.complete && q.outcome.quote_amount >= u(amount));
            assert_eq!(q.flips.len(), flips, "{amount}");
        }
    }
}

/// Spec: BACKEND_API 3.7 (the router's auto amount is all of `amountIn`: an exact input)
#[test]
fn the_auto_amount_is_of_no_exact_output() {
    let chain = worked();
    let view = Overlay::new(&chain.state);
    for (fixed, refused) in [
        (Fixed::BaseOut(u(1_000_000)), true),
        (Fixed::QuoteOut(u(1_000_000)), true),
        (Fixed::BaseIn(u(1_000_000)), false),
        (Fixed::QuoteIn(u(1_000_000)), false),
    ] {
        let mut req = request(fixed, None);
        req.auto = true;
        let q = quote(&view, &req);
        assert_eq!(q == Err(EngineError::AutoExactOut), refused, "{fixed:?}");
        assert_eq!(q.is_ok(), !refused);
    }
}
