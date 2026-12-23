//! Which versions a swap weighs (TRANSACTIONS 3, "Swaps", "The market"; BACKEND_API 3.7, "Which market"): all of them
//! up to 16, and of more the 16 that a simple take of the input ranks first, wherever their ids are.

use proptest::prelude::*;

use super::*;

/// What the swaps here sell, or spend.
const INPUT: u64 = 1_000_000;
/// A price of gas in quote: an order more is 62 wei, 6 ticks of what [`INPUT`] sells for.
const GAS: Option<(u64, u64)> = Some((1, 100));

/// Bob's orders `(tick, amount)` in market `id` on one side, the market listed first unless it is the first one.
fn stock(chain: &mut Chain, id: u32, is_bid: bool, orders: &[(u32, u64)]) {
    if id > 1 {
        list(chain, id, 50, false);
    }
    for (pos, (tick, amount)) in (1u32..).zip(orders) {
        rest_in(chain, id, (*tick, is_bid), u(*amount), pos);
    }
}

/// Bids for the input a tick above 20 small ones that a take with gas counted passes over: at `tick` less the gas of
/// one order, or less that of 21 for the simple take, which fills them first.
fn crowded(tick: u32) -> Vec<(u32, u64)> {
    let mut bids = vec![(tick + 1, 1_000); 20];
    bids.push((tick, INPUT));
    bids
}

fn taken(chain: &Chain, req: &SwapRequest, gas: Option<(u64, u64)>) -> (u32, u16) {
    let plan = plan(&Overlay::new(&chain.state), req, &ctx(gas)).unwrap();
    (plan.market.0, plan.version.0)
}

/// The markets of `members`, in their order.
fn markets(members: &[Member]) -> Vec<u32> {
    members.iter().map(|member| member.market.0).collect()
}

/// Those of the versions on offer to `req` on the chain, each of a market of its own.
fn on_offer(chain: &Chain, req: &SwapRequest) -> Vec<u32> {
    let view = Overlay::new(&chain.state);
    markets(&members(&view, req, &ctx(GAS)).unwrap())
}

/// Spec: TRANSACTIONS 3 ("Swaps", "The market": at most 16 takes are weighed, one a version; of more versions the 16
/// first by a simple take, which passes over no order for its gas; with 16 or fewer none is left out)
#[test]
fn the_17th_by_a_simple_take_is_not_weighed() {
    for (others, weighed) in [(15, true), (16, false)] {
        for id in [1, 9, others + 1] {
            let mut chain = market(50);
            for market in 1..=others + 1 {
                if market == id {
                    // The best of all, 100 wei above the bid at P 2.34467, but for 1,240 of gas in its simple take.
                    stock(&mut chain, market, true, &crowded(BID + 10));
                } else {
                    stock(&mut chain, market, true, &[(BID - market, INPUT)]);
                }
            }
            let next = if id == 1 { 2 } else { 1 };
            let best = if weighed { id } else { next };
            assert_eq!(taken(&chain, &swap(BASE, INPUT), GAS), (best, 1), "{id}");
        }
    }
}

/// Spec: TRANSACTIONS 3 ("Swaps", "The market": the versions of every market, ranked by what their takes give, not by
/// their ids)
#[test]
fn the_best_of_many_markets_is_found_wherever_its_id_is() {
    for id in [1, 16, 17, 40] {
        let mut chain = market(50);
        for market in 1..=40 {
            let tick = if market == id { BID + 1 } else { BID };
            stock(&mut chain, market, true, &[(tick, INPUT)]);
        }
        for gas in [None, GAS] {
            assert_eq!(taken(&chain, &swap(BASE, INPUT), gas), (id, 1));
        }
    }
}

/// Spec: TRANSACTIONS 3 ("Swaps", "The market": a simple take is of the best-priced orders one after the other, a take
/// that runs out of orders included; "Flips": 1,000 orders are the most a take fills)
#[test]
fn a_simple_take_fills_as_many_orders_as_a_take_may() {
    let weighed_with = |bids: &[(u32, u64)]| {
        let mut chain = market(50);
        for market in 1..=16 {
            stock(&mut chain, market, true, &[(BID, INPUT)]);
        }
        stock(&mut chain, 17, true, bids);
        let (view, req) = (Overlay::new(&chain.state), swap(BASE, INPUT));
        let members = members(&view, &req, &ctx(None)).unwrap();
        markets(&weighed(&view, &req, &members).unwrap())
    };
    // Two halves fill it, a tick above the others.
    assert_eq!(weighed_with(&[(BID + 1, INPUT / 2); 2])[0], 17);
    // 1,000 orders of 999 do not: it takes 1,002.
    let most = weighed_with(&[(BID + 1, 999); 1_002]);
    assert_eq!(most, (1..=16).collect::<Vec<_>>());
}

/// Spec: TRANSACTIONS 3 ("Swaps", "The market": the simple takes are compared as the final ones are, net of gas where
/// the market's gas is priced; "Better")
#[test]
fn small_orders_at_a_better_price_rank_by_what_is_left_after_their_gas() {
    // 16 markets of 20 bids a tick above market 17's one: 10 wei more, for 1,178 more of gas.
    let mut chain = market(50);
    for market in 1..=16 {
        stock(&mut chain, market, true, &[(BID + 1, INPUT / 20); 20]);
    }
    stock(&mut chain, 17, true, &[(BID, INPUT)]);
    assert_eq!(taken(&chain, &swap(BASE, INPUT), GAS), (17, 1));
    assert_eq!(taken(&chain, &swap(BASE, INPUT), None), (1, 1));
}

/// Spec: TRANSACTIONS 3 ("Swaps", "The market": the markets whose gas is priced are compared net of it, the others
/// before it, and the best of each before it), for the simple takes too
#[test]
fn markets_with_and_without_a_gas_price_are_ranked_together() {
    // Market 18 alone is of the one kind, 2 to 17 are of the other: a million sells for 2,344,552 at P 2.34467, and
    // where the base sells the quote, whose gas is not priced, for 2,345,000 at 0.4264 or 2,344,500 at 0.4265.
    for (alone_is_turned, turned) in [(true, 426_400), (false, 426_500)] {
        let ask = crate::protocol::grid::tick_at(turned, -6).unwrap().0;
        let mut chain = market(50);
        for market in 2..=18 {
            if (market == 18) == alone_is_turned {
                list(&mut chain, market, 50, true);
                rest_in(&mut chain, market, (ask, false), u(5 * INPUT), 1);
            } else {
                stock(&mut chain, market, true, &[(BID, INPUT)]);
            }
        }
        assert_eq!(taken(&chain, &swap(BASE, INPUT), GAS), (18, 1));
    }
    // One of either kind after the other, from market 18 down to 2, a thousand wei less each: the first 16, in order.
    let mut chain = market(50);
    for market in 2..=18 {
        let less = 18 - market;
        if market % 2 == 0 {
            stock(&mut chain, market, true, &[(BID - 100 * less, INPUT)]);
        } else {
            let ask = crate::protocol::grid::tick_at(426_499 + 183 * less, -6);
            list(&mut chain, market, 50, true);
            rest_in(&mut chain, market, (ask.unwrap().0, false), u(5 * INPUT), 1);
        }
    }
    let (view, req) = (Overlay::new(&chain.state), swap(BASE, INPUT));
    let members = members(&view, &req, &ctx(GAS)).unwrap();
    let weighed = weighed(&view, &req, &members).unwrap();
    assert_eq!(markets(&weighed), (3..=18).rev().collect::<Vec<_>>());
}

/// `chain` with version `version` of market 1, as its first one, and Bob's bids `(tick, amount)` in it.
fn stock_version(chain: &mut Chain, version: u16, bids: &[(u32, u64)]) {
    if version > 1 {
        // A version changes the fee or its makers' share, here the share.
        let config = Config {
            version,
            maker_bps: 5_000 + u32::from(version),
            ..market_config(1, 1, 2, 50)
        };
        chain.ok(&[vec![market_config_set(1, version, config.word())]]);
    }
    for (pos, (tick, amount)) in (1u32..).zip(bids) {
        let word = maker_word(*tick, true, u(*amount), pos, version);
        chain.ok(&[vec![placed(bob(), word)]]);
    }
}

/// Spec: TRANSACTIONS 3 ("Swaps", "The market": the versions with orders on the side taken are counted over all the
/// markets, those of one that the request names too)
#[test]
fn each_version_of_a_market_is_one_of_the_16() {
    let named = SwapRequest {
        market: Some(MarketId(1)),
        ..swap(BASE, INPUT)
    };
    for (others, best) in [(15, 1), (16, 2)] {
        let mut chain = market(50);
        stock_version(&mut chain, 1, &crowded(BID + 10));
        for version in 2..=1 + others {
            stock_version(&mut chain, version, &[(BID - u32::from(version), INPUT)]);
        }
        for req in [named, swap(BASE, INPUT)] {
            assert_eq!(taken(&chain, &req, GAS), (1, best));
            // The higher version first.
            let members = members(&Overlay::new(&chain.state), &req, &ctx(GAS)).unwrap();
            let versions: Vec<u16> = members.iter().map(|member| member.version.0).collect();
            assert_eq!(versions, (1..=1 + others).rev().collect::<Vec<_>>());
        }
    }
}

/// Spec: TRANSACTIONS 3 ("Swaps", "The market": the versions with orders on the side taken; "Own orders")
#[test]
fn a_market_with_no_order_for_the_swap_is_none_of_the_16() {
    let mut chain = market(50);
    stock(&mut chain, 1, true, &crowded(BID + 10));
    for market in 2..=16 {
        stock(&mut chain, market, true, &[(BID - market, INPUT)]);
    }
    // None at all, an ask, and a bid of the sender's own.
    list(&mut chain, 17, 50, false);
    stock(&mut chain, 18, false, &[(ASK, INPUT)]);
    list(&mut chain, 19, 50, false);
    let own = maker_word(BID, true, u(INPUT), 1, 1) + (u(18) << 192);
    chain.ok(&[vec![placed(alice(), own)]]);
    let sender = swap(BASE, INPUT);
    assert_eq!(on_offer(&chain, &sender), (1..=16).collect::<Vec<_>>());
    assert_eq!(taken(&chain, &sender, GAS), (1, 1));
    // It is an order for anyone else, whose 17 versions leave the crowded one out.
    let from = SwapRequest {
        from: carol(),
        ..sender
    };
    assert_eq!(on_offer(&chain, &from).last(), Some(&19));
    assert_eq!(taken(&chain, &from, GAS), (19, 1));
}

/// Spec: TRANSACTIONS 3 ("Swaps", "The market": a simple take carries no flip; "Flips")
#[test]
fn a_version_that_only_a_flip_brings_an_order_to_is_behind_the_others() {
    let buy = swap(QUOTE, 2 * INPUT);
    for (others, best) in [(15, 1), (16, 2)] {
        let mut chain = hosting(50);
        pending_ask(&mut chain, 1, (ASK - 1_000, u(INPUT), U256::ZERO), 100);
        for market in 2..=1 + others {
            stock(&mut chain, market, false, &[(ASK + market, INPUT)]);
        }
        assert_eq!(taken(&chain, &buy, GAS), (best, 1));
        // It is a version on offer when the swap may carry flips, and the clone's own flip is none.
        let all: Vec<u32> = (1..=1 + others).collect();
        assert_eq!(on_offer(&chain, &buy), all);
        let no_flips = SwapRequest {
            max_flips: Some(0),
            ..buy
        };
        assert_eq!(on_offer(&chain, &no_flips), all[1..]);
        let own = SwapRequest {
            from: clone(),
            ..buy
        };
        assert_eq!(on_offer(&chain, &own), all[1..]);
        assert_eq!(taken(&chain, &no_flips, GAS), (2, 1));
        // Once with an order that rests too, by which it is ranked: its flip is carried again.
        rest(&mut chain, bob(), ASK, false, u(INPUT), 1);
        assert_eq!(on_offer(&chain, &buy), all);
        assert_eq!(taken(&chain, &buy, GAS), (1, 1));
    }
}

/// Spec: TRANSACTIONS 3 ("Swaps", "The market": 16 takes are weighed, those of the versions that a simple take ranks
/// first): one that a simple take fills nothing of is weighed when fewer than 16 are ranked, the lower market first
#[test]
fn versions_that_a_simple_take_fills_nothing_of_are_the_last_weighed() {
    // A flip alone brings market 1 its order. Of 14 markets the ask is dearer, and the best asks are in units of
    // 10,000,000, more than the input buys.
    let mut chain = hosting(50);
    pending_ask(&mut chain, 1, (ASK - 1_000, u(INPUT), U256::ZERO), 100);
    for market in 2..=15 {
        stock(&mut chain, market, false, &[(ASK + market, INPUT)]);
    }
    for market in 16..=17 {
        stock(
            &mut chain,
            market,
            false,
            &[(ASK - 2_000, 5_000_000_000_000_000)],
        );
    }
    let (view, req) = (Overlay::new(&chain.state), swap(QUOTE, 2 * INPUT));
    let members = members(&view, &req, &ctx(GAS)).unwrap();
    assert_eq!(members.len(), 17);
    let weighed = weighed(&view, &req, &members).unwrap();
    let simple = 2..=15;
    assert_eq!(markets(&weighed), simple.chain([1, 16]).collect::<Vec<_>>());
    assert_eq!(taken(&chain, &req, GAS), (1, 1));
}

/// Spec: TRANSACTIONS 3 ("Swaps", "The market": an amount tried is ranked anew); BACKEND_API 3.7 (a swap of
/// `details.maxAmountIn` is not refused)
#[test]
fn an_amount_that_a_refusal_tries_is_ranked_anew() {
    // An order's gas is worth 620,000,000 wei of quote. Market 1 has one ask, 187,502,730,000 left of it in units of
    // 10,000: it costs 494,469,421,245, and a unit 26,372.
    let mut chain = market(50);
    let left = 187_502_730_000;
    stock(&mut chain, 1, false, &[(34_363_700, 5_000_000_000_000)]);
    fill(&mut chain, 1, 1, u(5_000_000_000_000 - left));
    // 16 markets of asks that hold more, in four orders, the last 8.7 times as dear: what is left there is no dust.
    let asks = [
        (ASK + 979, 184_452_000_000),
        (ASK, 4_728),
        (ASK + 771, 38_607_700),
        (ASK + 844_590, 348_930_000_000),
    ];
    for market in 2..=17 {
        stock(&mut chain, market, false, &asks);
    }
    let (asked, gas) = (494_469_449_948, Some((100_000, 1)));
    let refusal = |amount| {
        let view = Overlay::new(&chain.state);
        match plan(&view, &swap(QUOTE, amount), &ctx(gas)) {
            Err(BuildError::Engine(e)) => e,
            other => panic!("{other:?}"),
        }
    };
    // Of the whole input market 1 leaves 28,703, more than a unit, and gives less than the others: it is the 17th. Of
    // what the best of them spends it leaves 20,512, which is dust, and gives the most for its gas.
    let most = 494_469_441_757;
    let short = EngineError::InsufficientDepth {
        max_amount_in: Some(u(most)),
    };
    assert_eq!(refusal(asked), short);
    assert_eq!(taken(&chain, &swap(QUOTE, most), gas), (1, 1));
}

/// The orders of up to 24 markets, each `(ticks behind the best, amount)`: near the best or far behind it, small or
/// not, some in coarse units.
fn many_markets() -> impl Strategy<Value = Vec<Vec<(u32, u64)>>> {
    let behind = prop_oneof![4 => 0u32..40, 1 => 0u32..900_000];
    let amount = prop_oneof![
        2 => 1u64..100_000,
        2 => 100_000u64..5_000_000,
        1 => (1u64..9).prop_map(|n| n * 1_000_000_000_000),
    ];
    let orders = prop::collection::vec((behind, amount), 1..5);
    prop::collection::vec(orders, 14..24)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(200))]

    /// Spec: BACKEND_API 3.7 (a swap of `details.maxAmountIn` is not refused); TRANSACTIONS 3 ("Swaps", "The market":
    /// at most 16 takes are weighed, all of them when there are no more)
    #[test]
    fn no_more_than_16_versions_are_weighed_and_a_refusals_amount_holds(
        markets in many_markets(),
        is_bid in any::<bool>(),
        amount in prop_oneof![1u64..5_000_000, 1u64..100_000_000_000_000],
        gas in prop::option::of((0u32..6).prop_map(|e| (10u64.pow(e), 1_000))),
    ) {
        let mut chain = market(50);
        for (id, orders) in (1u32..).zip(&markets) {
            let ticks = orders.iter().map(|(behind, amount)| {
                (if is_bid { BID - behind } else { ASK + behind }, *amount)
            });
            stock(&mut chain, id, is_bid, &ticks.collect::<Vec<_>>());
        }
        let (view, context) = (Overlay::new(&chain.state), ctx(gas));
        let req = swap(if is_bid { BASE } else { QUOTE }, amount);
        let members = members(&view, &req, &context).unwrap();
        prop_assert_eq!(members.len(), markets.len());
        let weighed = weighed(&view, &req, &members).unwrap();
        prop_assert_eq!(weighed.len(), markets.len().min(16));
        // With 16 or fewer they are as they were, in no other order.
        prop_assert!(markets.len() > 16 || weighed == members);
        let each_once: BTreeSet<_> = weighed.iter().map(|member| member.market).collect();
        prop_assert_eq!(each_once.len(), weighed.len());
        if let Err(BuildError::Engine(EngineError::InsufficientDepth {
            max_amount_in: Some(most),
        })) = plan(&view, &req, &context)
        {
            let again = SwapRequest { amount_in: most, ..req };
            let whole = plan(&view, &again, &context);
            prop_assert!(whole.is_ok(), "{:?} {:?}", most, whole);
        }
    }
}
