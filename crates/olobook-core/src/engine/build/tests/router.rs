//! Builds of the router rows (TRANSACTIONS 2, the first two) on OLO_INDEXING 6's worked market: who receives the
//! output, the call of a take with flips, and the take a build makes when gas counts (TRANSACTIONS 3, "Picking orders",
//! "When gas moves").

use super::*;
use crate::derived::fixtures::strategy;
use crate::engine::gas::GasPrice;
use crate::engine::quote::{quote, suggested_bounds, worst_of};
use crate::protocol::params::hop;
use crate::protocol::router_words::Amounts;
use crate::protocol::take_list::ListItem;

const FRIEND: Address = Address::repeat_byte(0x55);

fn market_buy(recipient: Option<Address>) -> Intent {
    Intent {
        recipient,
        ..intent(
            buy_quantity(1_111_000, OrderType::Market, None),
            Funding::Wallet,
        )
    }
}

/// Spec: TRANSACTIONS 3 ("Recipient": the router's recipient is the request's, written as 0, the sender, when that is
/// the sender itself; any other address is taken as given), 1 (the user unless the request names another)
#[test]
fn the_routers_recipient_is_the_requests() {
    let chain = worked();
    let view = Overlay::new(&chain.state);
    let written = |named| {
        let b = build(&view, &market_buy(named), &take_bounds(), &ctx()).unwrap();
        let Call::Router(router) = &b.main else {
            panic!("a router call")
        };
        router.one_take().unwrap().dest.recipient
    };
    assert_eq!(written(Some(FRIEND)), FRIEND);
    assert_eq!(written(Some(alice())), Address::ZERO);
    assert_eq!(written(None), Address::ZERO);
}

/// Spec: TRANSACTIONS 3 ("Recipient": an address the router refuses, the router, the book or its WETH, is refused, and
/// so is the zero address: `-1100`, `recipient`); OLO_ROUTER ("BadRecipient"); TRANSACTIONS 1 (refused on a request
/// that reads none)
#[test]
fn a_recipient_the_router_refuses_is_refused() {
    let chain = worked();
    let view = Overlay::new(&chain.state);
    let with_weth = BuildContext {
        weth: Some(TokenId(1)),
        ..ctx()
    };
    let refused = Err(BuildError::Illegal(Illegal {
        parameter: "recipient",
    }));
    for to in [ROUTER, book(), base_token(), Address::ZERO] {
        let b = build(&view, &market_buy(Some(to)), &take_bounds(), &with_weth);
        assert_eq!(b, refused, "{to}");
    }
    // Any other token's address, WETH's included where the router has none.
    for (to, context) in [(quote_token(), with_weth), (base_token(), ctx())] {
        assert!(build(&view, &market_buy(Some(to)), &take_bounds(), &context).is_ok());
    }
    let resting = Intent {
        action: buy_quantity(1_000_000, OrderType::Limit, Some(TimeInForce::Gtc)),
        ..market_buy(Some(FRIEND))
    };
    let bounds = ConfirmedBounds {
        limit_tick: Some(Tick(ASK - 1)),
        ..ConfirmedBounds::default()
    };
    assert_eq!(build(&view, &resting, &bounds, &ctx()), refused);
}

/// Spec: TRANSACTIONS 2 (native ETH in: `msg.value` = `amountIn`), 5 (check 7's unwrap bit); BACKEND_API 3.6
/// (`nativeIn`, `nativeOut`: the WETH side alone), 1.5 (`details.param` the field's name)
#[test]
fn native_eth_is_the_calls_value_or_its_unwrap_bit() {
    let chain = worked();
    let view = Overlay::new(&chain.state);
    let run = |native_in, native_out, weth: Option<u32>| {
        let i = Intent {
            native_in,
            native_out,
            ..market_buy(None)
        };
        let at = BuildContext {
            weth: weth.map(TokenId),
            ..ctx()
        };
        build(&view, &i, &take_bounds(), &at)
    };
    let unwraps = |b: &Build| {
        let Call::Router(router) = &b.main else {
            panic!("a router call")
        };
        router.one_take().unwrap().dest.unwrap
    };
    let plain = run(false, false, Some(1)).unwrap();
    assert!(!unwraps(&plain) && plain.value.is_zero() && !plain.needs.is_empty());
    let out = run(false, true, Some(1)).unwrap();
    assert!(unwraps(&out) && out.value.is_zero());
    let paid = run(true, false, Some(2)).unwrap();
    assert!(!unwraps(&paid) && paid.needs.is_empty());
    assert_eq!(paid.value, u(2_700_000));
    // It buys token 1 with token 2.
    for (native_in, native_out, weth, parameter) in [
        (true, false, Some(1), "nativeIn"),
        (true, false, None, "nativeIn"),
        (false, true, Some(2), "nativeOut"),
        (false, true, None, "nativeOut"),
    ] {
        let refused = Err(BuildError::Illegal(Illegal { parameter }));
        assert_eq!(run(native_in, native_out, weth), refused);
    }
}

/// Spec: BACKEND_API 1.5 (a `maxFlips` above 64: `-1100`, `details.param` `maxFlips`), 3.3 (0 to 64)
#[test]
fn a_build_that_allows_more_flips_than_a_take_carries_is_refused() {
    let chain = worked();
    let view = Overlay::new(&chain.state);
    let run = |most| {
        let i = Intent {
            max_flips: Some(most),
            ..market_buy(None)
        };
        build(&view, &i, &take_bounds(), &ctx()).map(|_| ())
    };
    assert_eq!(run(64), Ok(()));
    let parameter = "maxFlips";
    assert_eq!(run(65), Err(BuildError::Illegal(Illegal { parameter })));
}

/// A context whose gas costs `num / den` quote wei.
fn gas_at(num: u64, den: u64) -> BuildContext {
    let price = GasPrice::new(u(num), u(den)).unwrap();
    BuildContext {
        gas: [(TokenId(2), price)].into_iter().collect(),
        ..ctx()
    }
}

/// Alice's exact buy of `x` for at most `max_in`, at Bob's ask or better, with up to `extra` more.
fn buy_of(x: u64, max_in: u64, extra: u64) -> (Intent, ConfirmedBounds) {
    let action = buy_quantity(x, OrderType::Market, None);
    let bounds = ConfirmedBounds {
        max_in: Some(u(max_in)),
        min_out: Some(u(x)),
        max_extra_out: Some(u(extra)),
        ..take_bounds()
    };
    (intent(action, Funding::Wallet), bounds)
}

/// The base each order of a build's take fills.
fn filled(b: &Build) -> Vec<u64> {
    let take = b.estimated.as_ref().unwrap();
    take.fills.iter().map(|f| f.base.to::<u64>()).collect()
}

/// Spec: TRANSACTIONS 3 ("Flips": `swapRoute` of one hop, `FROM_PAYER | TO_RECIPIENT | FLIPS` with a keep of 0: the
/// take and list `swap` would carry, then the flips, the `entry` of each the offset of its leg's entry), 2 (as `swap`:
/// amountIn, amountOut, the recipient), 4 (the router's need); BACKEND_API 3.3, 3.6 (`estimated.flips`,
/// `estimated.gas`)
#[test]
fn a_take_with_flips_is_a_route_of_one_hop() {
    let mut chain = hosting(50);
    rest(&mut chain, bob(), ASK, false, u(5_000_000_000_000), 1);
    pending_ask(&mut chain, 1, (ASK - 1_000, u(1_000_000), U256::ZERO), 100);
    let view = Overlay::new(&chain.state);
    let (i, bounds) = buy_of(1_000_000, 2_400_000, 0);
    let to_a_friend = Intent {
        recipient: Some(FRIEND),
        ..i
    };
    // A flip and its order cost 7,620 at 1/10 wei a gas, and save 10,000.
    let b = build(&view, &to_a_friend, &bounds, &gas_at(1, 10)).unwrap();
    let Call::Router(RouterCall::SwapRoute {
        amounts,
        dest,
        hops,
    }) = &b.main
    else {
        panic!("a route")
    };
    assert_eq!(
        (amounts.amount_in, amounts.amount_out),
        (u(2_400_000), u(1_000_000))
    );
    assert_eq!(dest.recipient, FRIEND);
    let [one] = hops.as_slice() else {
        panic!("one hop")
    };
    assert_eq!(
        one.take.router,
        hop::FROM_PAYER | hop::TO_RECIPIENT | hop::FLIPS
    );
    assert_eq!((one.keep, one.take.amount), (U256::ZERO, u(1_000_000)));
    let first = one.list.items().next().unwrap();
    assert!(matches!(first, ListItem::Pool(e) if (e.pos.0, e.tick) == (101, ASK - 1_000)));
    let [flip] = one.flips.as_slice() else {
        panic!("one flip")
    };
    assert_eq!((flip.pair_id, flip.entry, flip.version_tag), (1, 3, 0));
    let take = b.estimated.unwrap();
    assert_eq!((take.flips.len(), take.gas), (1, Some(148_800)));
    let ran = take.flips[0];
    assert_eq!((ran.clone, ran.strategy), (clone(), strategy()));
    assert_eq!((ran.pair_id, ran.tick), (1, Tick(ASK - 1_000)));
    assert_eq!(ran.quantity, u(1_000_000));
    assert_eq!(b.needs[0].amount, u(2_400_000));
    // The same request that allows no flip, and one from the book account, which no router flips for.
    let none = Intent {
        max_flips: Some(0),
        ..i
    };
    let b = build(&view, &none, &bounds, &gas_at(1, 10)).unwrap();
    assert!(matches!(b.main, Call::Router(RouterCall::Swap(_))));
    let from_the_book = Intent {
        funding: Funding::BookOnly,
        ..i
    };
    let b = build(&view, &from_the_book, &bounds, &gas_at(1, 10)).unwrap();
    assert!(matches!(
        b.main,
        Call::Book(BookCall::Op(MarketOp::Take { .. }))
    ));
    let take = b.estimated.unwrap();
    assert_eq!((take.flips.len(), take.gas), (0, None));
}

/// Alice's own orders aside, a small ask of the clone's owner a hundred ticks better than Bob's of 5e12.
fn small_ask_first(small: u64) -> Chain {
    let mut chain = market(50);
    rest(&mut chain, owner(), ASK - 100, false, u(small), 1);
    rest(&mut chain, bob(), ASK, false, u(5_000_000_000_000), 2);
    chain
}

/// Spec: TRANSACTIONS 3 ("When gas moves": a build whose picked take misses a confirmed bound, in what the chain holds
/// of it or in what it does on the view, makes the take by price alone instead; one is refused only when the best
/// prices do not meet it); BACKEND_API 1.5 (by the bound's name)
#[test]
fn a_take_that_misses_a_bound_for_its_gas_gives_way_to_the_best_prices() {
    // At 1/100 wei a gas the small ask is passed over: Bob's alone costs 2,345,788, with it 2,345,778.
    let chain = small_ask_first(10_000);
    let view = Overlay::new(&chain.state);
    let made = |max_in, extra| {
        let (i, bounds) = buy_of(1_000_000, max_in, extra);
        build(&view, &i, &bounds, &gas_at(1, 100))
    };
    assert_eq!(filled(&made(2_345_788, 0).unwrap()), [1_000_000]);
    // On the view, the router would find the first over its amountIn.
    assert_eq!(filled(&made(2_345_787, 0).unwrap()), [10_000, 990_000]);
    assert_eq!(filled(&made(2_345_778, 0).unwrap()), [10_000, 990_000]);
    let refused = |constraint| Err(BuildError::Unenforceable { constraint });
    assert_eq!(made(2_345_777, 0), refused("maxIn"));
    // Of a sale, amountOut: 1,000,000 into Bob's bid alone give 2,344,552, behind a bid of 10,000 a hundred ticks
    // better 2,344,562.
    let mut bids = market(50);
    rest(&mut bids, owner(), BID + 100, true, u(10_000), 1);
    rest(&mut bids, bob(), BID, true, u(5_000_000_000_000), 2);
    let sold = |min_out| {
        let bounds = ConfirmedBounds {
            limit_tick: Some(Tick(BID)),
            version: Some(VersionNo(1)),
            max_in: Some(u(1_000_000)),
            min_out: Some(u(min_out)),
            max_unsold: Some(U256::ZERO),
            ..ConfirmedBounds::default()
        };
        let action = Action::Order {
            side: Side::Sell,
            order_type: OrderType::Market,
            time_in_force: None,
            amount: Amount::Quantity(u(1_000_000)),
        };
        let view = Overlay::new(&bids.state);
        build(
            &view,
            &intent(action, Funding::Wallet),
            &bounds,
            &gas_at(1, 100),
        )
    };
    assert_eq!(filled(&sold(2_344_552).unwrap()), [1_000_000]);
    assert_eq!(filled(&sold(2_344_562).unwrap()), [10_000, 990_000]);
    assert_eq!(sold(2_344_563), refused("minOut"));
    // In what the chain holds: 1,111,000 take 112 of Bob's units of 10,000, 9,000 too many; behind an ask of 1,000,
    // 111.
    let chain = small_ask_first(1_000);
    let view = Overlay::new(&chain.state);
    let made = |x, extra| {
        let (i, bounds) = buy_of(x, 2_700_000, extra);
        build(&view, &i, &bounds, &gas_at(1, 100))
    };
    assert_eq!(filled(&made(1_111_000, 9_000).unwrap()), [1_120_000]);
    assert_eq!(filled(&made(1_111_000, 8_999).unwrap()), [1_000, 1_110_000]);
    // 500 more: 8,500 too many of Bob's alone, 9,500 behind the small ask.
    assert_eq!(made(1_111_500, 8_499), refused("maxExtraOut"));
}

/// Spec: TRANSACTIONS 3 ("Which takes": every IOC and FOK take counts gas, the book account's too; a LIMIT GTC that
/// crosses is picked by price alone: an order passed over would lie crossed behind its rest)
#[test]
fn a_crossing_limit_order_leaves_no_order_crossed_for_its_gas() {
    let chain = small_ask_first(10_000);
    let view = Overlay::new(&chain.state);
    let (i, bounds) = buy_of(1_000_000, 2_400_000, 0);
    let from_the_book = Intent {
        funding: Funding::BookOnly,
        ..i
    };
    let b = build(&view, &from_the_book, &bounds, &gas_at(1, 100)).unwrap();
    assert_eq!(filled(&b), [1_000_000]);
    let resting = Intent {
        action: buy_quantity(1_000_000, OrderType::Limit, Some(TimeInForce::Gtc)),
        ..i
    };
    let bounds = ConfirmedBounds {
        limit_tick: Some(Tick(ASK)),
        version: Some(VersionNo(1)),
        ..ConfirmedBounds::default()
    };
    let b = build(&view, &resting, &bounds, &gas_at(1, 100)).unwrap();
    assert_eq!(filled(&b), [10_000, 990_000]);
    // It crosses, and its rest is no order of the build's: its position is the book's to pick.
    assert_eq!((b.crosses, b.expected_order), (Some(true), None));
    let take = b.estimated.unwrap();
    assert_eq!((take.flips.len(), take.gas), (0, None));
}

/// A market take of `amount` from Alice's wallet.
fn market_take(side: Side, amount: Amount, tif: TimeInForce) -> Intent {
    let action = Action::Order {
        side,
        order_type: OrderType::Market,
        time_in_force: Some(tif),
        amount,
    };
    intent(action, Funding::Wallet)
}

/// The bounds that a quote of [`market_take`] suggests for `slippage_bps`.
fn bounds_of(
    view: &Overlay<'_>,
    (side, amount, tif): (Side, Amount, TimeInForce),
    slippage_bps: u32,
) -> ConfirmedBounds {
    let mut req = TakeRequest::new(MarketId(1), Fixed::of(side, amount), None);
    req.fok = tif == TimeInForce::Fok;
    req.exclude.insert(alice());
    let quoted = quote(view, &req).unwrap();
    suggested_bounds(view, &req, &quoted, slippage_bps, true).unwrap()
}

/// What a router build holds the chain to: its call's `amountIn` and `amountOut`.
fn encoded(build: &Build) -> Amounts {
    let Call::Router(call) = &build.main else {
        panic!("a router call")
    };
    call.amounts()
}

/// On each side 1,000,000 at the best price and 100,000 forty percent worse; and takes that end in the second.
fn a_dear_last_fill() -> (Chain, [(Side, Amount, TimeInForce); 6]) {
    let mut chain = market(50);
    rest(&mut chain, bob(), ASK, false, u(1_000_000), 1);
    rest(&mut chain, bob(), ASK + 94_000, false, u(100_000), 2);
    rest(&mut chain, bob(), BID, true, u(1_000_000), 3);
    rest(&mut chain, bob(), BID - 94_000, true, u(100_000), 4);
    let (ioc, fok) = (TimeInForce::Ioc, TimeInForce::Fok);
    let takes = [
        (Side::Buy, Amount::QuoteOrderQty(u(2_500_000)), ioc),
        (Side::Buy, Amount::QuoteOrderQty(u(2_500_000)), fok),
        (Side::Buy, Amount::Quantity(u(1_050_000)), fok),
        (Side::Sell, Amount::Quantity(u(1_050_000)), ioc),
        (Side::Sell, Amount::Quantity(u(1_050_000)), fok),
        (Side::Sell, Amount::QuoteOrderQty(u(2_400_000)), fok),
    ];
    (chain, takes)
}

/// Spec: BACKEND_API 3.4 (`minOut` and `maxIn` of what the takes give and pay, moved by the slippage), 3.5 (on the
/// router they are its `amountOut` and `amountIn`); TRANSACTIONS 1, 2 (its `amountOut` enforces `minOut`, its
/// `amountIn` `maxIn`): a bound tighter than what every fill at `limitTick` would do is encoded as it is, with FOK or
/// without
#[test]
fn a_bound_tighter_than_the_ticks_is_the_one_encoded() {
    let (chain, takes) = a_dear_last_fill();
    let view = Overlay::new(&chain.state);
    for take in takes {
        let (side, amount, tif) = take;
        let bounds = bounds_of(&view, take, 50);
        let built = build(&view, &market_take(side, amount, tif), &bounds, &ctx()).unwrap();
        let amounts = encoded(&built);
        let limit = bounds.limit_tick.unwrap();
        let fixed = Fixed::of(side, amount);
        // What the ticks alone say of the side left open, every fill at the limit; it is a fifth looser at least.
        let at_limit = |amount| {
            let of = worst_of(
                fixed.buy(),
                fixed.quote_mode(),
                amount,
                U256::ZERO,
                limit,
                50,
            );
            let (quote, base) = of.unwrap();
            // A buy's input and a sale's output are quote.
            let is_quote = fixed.buy() == fixed.exact_out();
            if is_quote { quote } else { base }
        };
        if fixed.exact_out() {
            assert_eq!(Some(amounts.amount_in), bounds.max_in);
            assert_eq!(amounts.amount_out, fixed.amount());
            let loose = at_limit(fixed.amount());
            assert!(amounts.amount_in * u(12) < loose * u(10), "{take:?}");
        } else {
            assert_eq!(Some(amounts.amount_out), bounds.min_out);
            assert!(Some(amounts.amount_in) <= bounds.max_in);
            let loose = at_limit(amounts.amount_in);
            assert!(loose * u(12) < amounts.amount_out * u(10), "{take:?}");
        }
    }
}

/// Spec: BACKEND_API 3.5 (the client builds with the bounds the user confirmed, edited or not); TRANSACTIONS 1 (a bound
/// the build cannot hold is refused by its name): one as tight as what the take does on the view is built, and one a
/// wei tighter refused
#[test]
fn a_bound_is_built_down_to_what_the_take_does() {
    let (chain, takes) = a_dear_last_fill();
    let view = Overlay::new(&chain.state);
    for take in takes {
        let (side, amount, tif) = take;
        let bounds = bounds_of(&view, take, 50);
        let intent = market_take(side, amount, tif);
        let made = build(&view, &intent, &bounds, &ctx()).unwrap();
        let made = made.estimated.unwrap();
        let tightest = |wei: u64| match (Fixed::of(side, amount).exact_out(), side) {
            (true, Side::Buy) => (Some(made.amount_in - u(wei)), bounds.min_out),
            (true, Side::Sell) => (Some(made.amount_in - u(wei)), bounds.min_out),
            (false, Side::Buy) => (bounds.max_in, Some(made.amount_out + u(wei))),
            (false, Side::Sell) => (bounds.max_in, Some(made.amount_out + u(wei))),
        };
        for (wei, holds) in [(0, true), (1, false)] {
            let (max_in, min_out) = tightest(wei);
            let confirmed = ConfirmedBounds {
                max_in,
                min_out,
                ..bounds
            };
            let built = build(&view, &intent, &confirmed, &ctx());
            assert_eq!(built.is_ok(), holds, "{take:?} {wei}");
        }
    }
}
