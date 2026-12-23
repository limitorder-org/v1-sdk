//! Builds on OLO_INDEXING 6's worked market (6/6 decimals, 50 ppm; Bob's ask and bid of 5e12, q 4, at P 2.34567 and
//! 2.34467), held to TRANSACTIONS 1-4 and OLO_ROUTER's recipes.

use alloy_primitives::{Address, U256};

use super::*;
use crate::derived::fixtures::{clone, owner, with_clone};
use crate::engine::fixtures::*;
use crate::protocol::calls::{BookCall, BrokerCall, RouterCall};
use crate::protocol::ids::{Pos, Slot, VersionNo};
use crate::protocol::intent::{
    Amount, ApprovalMode, LadderOrder, OrderType, Release, Side, TimeInForce,
};
use crate::state::test_support::logs::*;

fn u(v: u64) -> U256 {
    U256::from(v)
}

mod bounds;
mod pair;
mod properties;
mod rests;
mod router;

const ROUTER: Address = Address::repeat_byte(0x77);
const CLONE: Address = Address::repeat_byte(0xc1);

fn ctx() -> BuildContext {
    BuildContext {
        book: book(),
        router: ROUTER,
        weth: None,
        fee_on_transfer: BTreeSet::new(),
        seed: 9,
        gas: GasPrices::default(),
    }
}

fn intent(action: Action, funding: Funding) -> Intent {
    Intent {
        chain_id: 56,
        from: alice(),
        market: MarketId(1),
        action,
        funding,
        via: None,
        release: None,
        approval: ApprovalMode::Exact,
        native_in: false,
        native_out: false,
        recipient: None,
        max_flips: None,
    }
}

fn buy_quantity(x: u64, kind: OrderType, tif: Option<TimeInForce>) -> Action {
    Action::Order {
        side: Side::Buy,
        order_type: kind,
        time_in_force: tif,
        amount: Amount::Quantity(u(x)),
    }
}

fn take_bounds() -> ConfirmedBounds {
    ConfirmedBounds {
        limit_tick: Some(Tick(ASK)),
        version: Some(VersionNo(1)),
        max_in: Some(u(2_700_000)),
        min_out: Some(u(1_111_000)),
        max_extra_out: Some(u(9_000)),
        ..ConfirmedBounds::default()
    }
}

/// Spec: TRANSACTIONS 2 (a wallet-funded MARKET is router swap: amountIn ≤ maxIn and amountOut ≥ minOut enforced, the
/// router's WALLET | CALLBACK; approval of the router for amountIn, TRANSACTIONS 4); BACKEND_API 3.2 (exact out: B',
/// FOK maxLeft A − X; amountOut at least X); OLO_ROUTER recipes ("max 2,700,000 / 1,111,000 | buy, base mode, B' =
/// 1,120,000, FOK maxLeft 9,000")
#[test]
fn a_wallet_market_buy_is_a_router_swap() {
    let chain = worked();
    let view = Overlay::new(&chain.state);
    let b = build(
        &view,
        &intent(
            buy_quantity(1_111_000, OrderType::Market, None),
            Funding::Wallet,
        ),
        &take_bounds(),
        &ctx(),
    )
    .unwrap();
    let Call::Router(RouterCall::Swap(swap)) = &b.main else {
        panic!("a swap")
    };
    assert_eq!(
        (swap.take.amount, swap.take.max_left, swap.take.mode),
        (u(1_120_000), u(9_000), mode::FOK)
    );
    assert!(swap.take.tag.is_none());
    assert_eq!(
        (swap.amounts.amount_in, swap.amounts.amount_out),
        (u(2_700_000), u(1_111_000))
    );
    assert_eq!((b.to, b.value), (ROUTER, U256::ZERO));
    assert_eq!(
        b.needs,
        vec![Need {
            token: TokenId(2),
            spender: ROUTER,
            amount: u(2_700_000)
        }]
    );
    assert_eq!(
        (b.enforced.max_in, b.enforced.min_out),
        (Some(u(2_700_000)), Some(u(1_111_000)))
    );
    assert_eq!(b.estimated.unwrap().amount_in, u(2_627_283));
    // A take is no limit order, and makes none.
    assert_eq!((b.crosses, b.expected_order), (None, None));
}

/// Spec: TRANSACTIONS 1 (a take build without the confirmed bounds is refused; a hard constraint no entry
/// enforces is `unenforceable`, naming it; the deadline only on router rows, TRANSACTIONS 3); BACKEND_API 3.5 (the
/// rounding held to the confirmed bound)
#[test]
fn bounds_the_build_cannot_enforce_are_refused() {
    let chain = worked();
    let view = Overlay::new(&chain.state);
    let market = intent(
        buy_quantity(1_111_000, OrderType::Market, None),
        Funding::Wallet,
    );
    let no_limit = ConfirmedBounds {
        limit_tick: None,
        ..take_bounds()
    };
    assert_eq!(
        build(&view, &market, &no_limit, &ctx()),
        Err(BuildError::MissingBounds {
            missing: vec!["limitTick"]
        })
    );
    let no_min = ConfirmedBounds {
        min_out: None,
        ..take_bounds()
    };
    assert_eq!(
        build(&view, &market, &no_min, &ctx()),
        Err(BuildError::MissingBounds {
            missing: vec!["minOut"]
        })
    );
    let tight = ConfirmedBounds {
        max_extra_out: Some(u(8_999)),
        ..take_bounds()
    };
    assert_eq!(
        build(&view, &market, &tight, &ctx()),
        Err(BuildError::Unenforceable {
            constraint: "maxExtraOut"
        })
    );
    let book_take = intent(
        buy_quantity(1_111_000, OrderType::Market, None),
        Funding::BookOnly,
    );
    let late = ConfirmedBounds {
        deadline: Some(5),
        ..take_bounds()
    };
    assert_eq!(
        build(&view, &book_take, &late, &ctx()),
        Err(BuildError::Unenforceable {
            constraint: "deadline"
        })
    );
    let mut fot = ctx();
    fot.fee_on_transfer.insert(TokenId(1));
    assert_eq!(
        build(&view, &market, &take_bounds(), &fot),
        Err(BuildError::Unenforceable {
            constraint: "minOut"
        })
    );
    // A minOut of 0 holds nothing the token's fee could take from.
    let none_held = ConfirmedBounds {
        min_out: Some(U256::ZERO),
        ..take_bounds()
    };
    assert!(build(&view, &market, &none_held, &fot).is_ok());
}

/// Spec: BACKEND_API 3.6 (`details.missing`: every bound the request requires that it lacks, at once, in
/// TRANSACTIONS 1's order: `limitTick`, `maxIn`, `minOut`, the rounding bound, then `version`); TRANSACTIONS 1 (a
/// router swap requires limitTick, maxIn, minOut and its rounding bound, a book take limitTick and its rounding bound;
/// a take its version)
#[test]
fn a_refusal_lists_every_bound_the_build_lacks() {
    let chain = worked();
    let view = Overlay::new(&chain.state);
    let none = ConfirmedBounds::default();
    let swap = intent(
        buy_quantity(1_111_000, OrderType::Market, None),
        Funding::Wallet,
    );
    assert_eq!(
        build(&view, &swap, &none, &ctx()),
        Err(BuildError::MissingBounds {
            missing: vec!["limitTick", "maxIn", "minOut", "maxExtraOut", "version"]
        })
    );
    let book_take = intent(
        buy_quantity(1_111_000, OrderType::Market, None),
        Funding::BookOnly,
    );
    assert_eq!(
        build(&view, &book_take, &none, &ctx()),
        Err(BuildError::MissingBounds {
            missing: vec!["limitTick", "maxExtraOut", "version"]
        })
    );
    let no_version = ConfirmedBounds {
        version: None,
        ..take_bounds()
    };
    assert_eq!(
        build(&view, &swap, &no_version, &ctx()),
        Err(BuildError::MissingBounds {
            missing: vec!["version"]
        })
    );
}

/// Spec: TRANSACTIONS 2 (book take: book_only no flag, book_then_wallet AUTO; through a clone the clone's take, AUTO at
/// most), 4 (a book entry with AUTO needs the book's allowance for its maxIn, without a flag none; a clone's entry with
/// AUTO the clone's)
#[test]
fn a_book_take_settles_by_its_funding() {
    let chain = worked();
    let view = Overlay::new(&chain.state);
    let only = build(
        &view,
        &intent(
            buy_quantity(1_111_000, OrderType::Market, None),
            Funding::BookOnly,
        ),
        &take_bounds(),
        &ctx(),
    )
    .unwrap();
    let Call::Book(BookCall::Op(MarketOp::Take { p, .. })) = &only.main else {
        panic!("a book take")
    };
    assert_eq!((p.mode, p.tag.version), (mode::FOK, VersionNo(1)));
    assert!(only.needs.is_empty());
    let then = build(
        &view,
        &intent(
            buy_quantity(1_111_000, OrderType::Market, None),
            Funding::BookThenWallet,
        ),
        &take_bounds(),
        &ctx(),
    )
    .unwrap();
    let Call::Book(BookCall::Op(MarketOp::Take { p, .. })) = &then.main else {
        panic!("a book take")
    };
    assert_eq!(p.mode, mode::FOK | mode::AUTO);
    // A base-mode buy's input is bounded by the ticks: 1,120,000 at P 2.34567 is 2,627,150.4, so 2,627,151 +
    // ceil(131.36) = 2,627,283.
    assert_eq!(
        then.needs,
        vec![Need {
            token: TokenId(2),
            spender: book(),
            amount: u(2_627_283)
        }]
    );
    let clone = Intent {
        via: Some(CLONE),
        ..intent(
            buy_quantity(1_111_000, OrderType::Market, None),
            Funding::BookThenWallet,
        )
    };
    let b = build(&view, &clone, &take_bounds(), &ctx()).unwrap();
    assert!(matches!(
        b.main,
        Call::Broker(BrokerCall::Op {
            op: MarketOp::Take { .. },
            settlement: None
        })
    ));
    assert_eq!((b.to, b.needs[0].spender), (CLONE, CLONE));
}

/// Spec: TRANSACTIONS 2 (LIMIT GTC that does not cross: book place, its escrow the maxIn; the settle flags by funding),
/// 3 (a place lands at the build's pos or one of the next probes); BACKEND_API 3.6 (expectedPosition)
#[test]
fn a_resting_limit_is_a_place() {
    let chain = worked();
    let view = Overlay::new(&chain.state);
    let bounds = ConfirmedBounds {
        limit_tick: Some(Tick(ASK - 1)),
        ..ConfirmedBounds::default()
    };
    let b = build(
        &view,
        &intent(
            buy_quantity(1_000_000, OrderType::Limit, Some(TimeInForce::Gtc)),
            Funding::Wallet,
        ),
        &bounds,
        &ctx(),
    )
    .unwrap();
    let Call::Book(BookCall::Op(MarketOp::Place { p, .. })) = &b.main else {
        panic!("a place")
    };
    // WALLET 0x02 and 8 probes in bits 4-7.
    assert_eq!(
        (p.flags & 0x0f, p.flags >> 4, p.tick),
        (0x02, 8, Tick(ASK - 1))
    );
    // quoteUp(1,000,000, P 2.34566) = 2,345,660.
    assert_eq!(
        b.needs,
        vec![Need {
            token: TokenId(2),
            spender: book(),
            amount: u(2_345_660)
        }]
    );
    let lands = OrderRef::Pool {
        version: VersionNo(1),
        pos: p.pos,
    };
    assert_eq!((b.crosses, b.expected_order), (Some(false), Some(lands)));
    assert_eq!(b.estimated, None);
    let maker = intent(
        buy_quantity(1_000_000, OrderType::LimitMaker, None),
        Funding::BookOnly,
    );
    let crossing = ConfirmedBounds {
        limit_tick: Some(Tick(ASK)),
        ..bounds
    };
    assert_eq!(
        build(&view, &maker, &crossing, &ctx()),
        Err(BuildError::Engine(EngineError::WouldCross))
    );
}

/// Spec: TRANSACTIONS 2 (cancel, claim: none into the book account or WALLET to the wallet; a clone's release by
/// Settlement, Internal or OwnerWallet); BACKEND_API 3.6 (`release`), 1.5 (-2011: not the user's order)
#[test]
fn a_cancel_releases_where_the_user_asked() {
    let mut chain = worked();
    rest(&mut chain, alice(), ASK + 5, false, u(1_000_000), 7);
    let view = Overlay::new(&chain.state);
    let order = OrderRef::Pool {
        version: VersionNo(1),
        pos: Pos(7),
    };
    let to_wallet = Intent {
        release: Some(Release::Wallet),
        ..intent(Action::Cancel { order }, Funding::Wallet)
    };
    let b = build(&view, &to_wallet, &ConfirmedBounds::default(), &ctx()).unwrap();
    let Call::Book(BookCall::Op(MarketOp::Cancel { p, .. })) = &b.main else {
        panic!("a cancel")
    };
    assert_eq!(
        (p.pos, p.flags, p.tag.version),
        (Pos(7), 0x02, VersionNo(1))
    );
    let bobs = OrderRef::Pool {
        version: VersionNo(1),
        pos: Pos(1),
    };
    assert_eq!(
        build(
            &view,
            &intent(Action::Cancel { order: bobs }, Funding::Wallet),
            &ConfirmedBounds::default(),
            &ctx()
        ),
        Err(BuildError::NothingToDo)
    );
}

/// Spec: TRANSACTIONS 2 (ladder: manageBatchSubs, maxIn the sum of the new escrows), 4 (an approval for the token an
/// entry pays through); BACKEND_API 3.6 (one approval in the shape: a ladder of both sides pays two tokens)
#[test]
fn a_ladder_of_both_sides_needs_both_tokens() {
    let chain = worked();
    let view = Overlay::new(&chain.state);
    let orders = [
        Some(LadderOrder {
            tick: Tick(ASK + 100),
            is_bid: false,
            amount: u(1_000_000),
        }),
        Some(LadderOrder {
            tick: Tick(BID - 100),
            is_bid: true,
            amount: u(1_000_000),
        }),
        None,
        None,
    ];
    let b = build(
        &view,
        &intent(
            Action::Ladder {
                slot: Slot(1),
                orders,
                mask: None,
            },
            Funding::Wallet,
        ),
        &ConfirmedBounds::default(),
        &ctx(),
    )
    .unwrap();
    assert!(matches!(
        b.main,
        Call::Book(BookCall::Op(MarketOp::Batch { .. }))
    ));
    // The ask escrows 1,000,000 base; the bid quoteUp(1,000,000, P 2.34367) = 2,343,670 quote.
    assert_eq!(
        b.needs,
        vec![
            Need {
                token: TokenId(1),
                spender: book(),
                amount: u(1_000_000)
            },
            Need {
                token: TokenId(2),
                spender: book(),
                amount: u(2_343_670)
            }
        ]
    );
}

/// Spec: TRANSACTIONS 2 (a book entry's settle flags by funding: book_then_wallet is AUTO, which takes the account
/// first, and needs the wallet's allowance for the whole maxIn, TRANSACTIONS 4); OLO_INDEXING 3 (AUTO 0x04)
#[test]
fn a_place_from_the_book_then_the_wallet_is_auto() {
    let chain = worked();
    let view = Overlay::new(&chain.state);
    let bounds = ConfirmedBounds {
        limit_tick: Some(Tick(ASK - 1)),
        ..ConfirmedBounds::default()
    };
    let gtc = buy_quantity(1_000_000, OrderType::Limit, Some(TimeInForce::Gtc));
    let b = build(
        &view,
        &intent(gtc, Funding::BookThenWallet),
        &bounds,
        &ctx(),
    )
    .unwrap();
    let Call::Book(BookCall::Op(MarketOp::Place { p, .. })) = &b.main else {
        panic!("a place")
    };
    assert_eq!(p.flags & 0x0f, 0x04);
    // quoteUp(1,000,000, P 2.34566) = 2,345,660, as from the wallet alone.
    assert_eq!(
        b.needs,
        vec![Need {
            token: TokenId(2),
            spender: book(),
            amount: u(2_345_660)
        }]
    );
    let only = build(&view, &intent(gtc, Funding::BookOnly), &bounds, &ctx()).unwrap();
    let Call::Book(BookCall::Op(MarketOp::Place { p, .. })) = &only.main else {
        panic!("a place")
    };
    assert_eq!((p.flags & 0x0f, only.needs.len()), (0x00, 0));
}

/// P 2.345 (d = 38, j = 134,500): between the worked bid and ask.
const MID: u32 = 34_334_500;

/// The worked market, the clone of `owner()` registered through the factory (EVENTS 2.1), and the clone's ask of
/// 1,000,000 at `tick`, position 7.
fn with_a_clones_ask(tick: u32) -> crate::state::test_support::logs::Chain {
    let mut chain = worked();
    with_clone(&mut chain);
    rest(&mut chain, clone(), tick, false, u(1_000_000), 7);
    chain
}

/// `owner()`'s intent through its clone.
fn through_the_clone(action: Action) -> Intent {
    Intent {
        from: owner(),
        via: Some(clone()),
        ..intent(action, Funding::BookOnly)
    }
}

/// Spec: TRANSACTIONS 3 ("Crossing": another maker is anyone but the request's maker, the wallet or the clone it goes
/// `via`; a crossing LIMIT_MAKER is refused, -2010), 2 (a LIMIT GTC that does not cross and a LIMIT_MAKER are a place,
/// through a clone its entry; only a crossing one needs the confirmed version); OLO_INDEXING 2 (the clone is its ask's
/// maker); BACKEND_API 1.5 (-2010)
#[test]
fn through_its_clone_a_limit_at_the_clones_own_ask_rests() {
    let chain = with_a_clones_ask(MID);
    let view = Overlay::new(&chain.state);
    let at_mid = ConfirmedBounds {
        limit_tick: Some(Tick(MID)),
        ..ConfirmedBounds::default()
    };
    // No version is confirmed: a takeThenRest would need one, a place does not.
    for (kind, tif) in [
        (OrderType::Limit, Some(TimeInForce::Gtc)),
        (OrderType::LimitMaker, None),
    ] {
        let b = build(
            &view,
            &through_the_clone(buy_quantity(1_000_000, kind, tif)),
            &at_mid,
            &ctx(),
        )
        .unwrap();
        let Call::Broker(BrokerCall::Op {
            op: MarketOp::Place { p, .. },
            settlement: None,
        }) = &b.main
        else {
            panic!("the clone's place")
        };
        assert_eq!((b.to, p.is_bid, p.tick), (clone(), true, Tick(MID)));
    }
    // From the wallet itself the clone is another maker: its LIMIT_MAKER would cross.
    let direct = Intent {
        from: owner(),
        ..intent(
            buy_quantity(1_000_000, OrderType::LimitMaker, None),
            Funding::BookOnly,
        )
    };
    assert_eq!(
        build(&view, &direct, &at_mid, &ctx()),
        Err(BuildError::Engine(EngineError::WouldCross))
    );
}

/// Spec: OLO_INDEXING 3 (modify, cancel, claim: NotOrderOwner unless the caller is the address the word holds), 2 (a
/// pool word's owner field is the maker's whole address, the clone's for its order); TRANSACTIONS 2 (through a clone,
/// its owner's amend and cancel are the clone's entries; an amend's maxIn its whole new escrow), 1 (an amend requires
/// maxIn); BACKEND_API 1.5 (-2011: not the user's order)
#[test]
fn a_clones_order_is_amended_and_cancelled_through_the_clone_alone() {
    let chain = with_a_clones_ask(ASK + 5);
    let view = Overlay::new(&chain.state);
    let order = OrderRef::Pool {
        version: VersionNo(1),
        pos: Pos(7),
    };
    let none = ConfirmedBounds::default();
    let cancel = build(
        &view,
        &through_the_clone(Action::Cancel { order }),
        &none,
        &ctx(),
    )
    .unwrap();
    let Call::Broker(BrokerCall::Op {
        op: MarketOp::Cancel { p, .. },
        ..
    }) = &cancel.main
    else {
        panic!("the clone's cancel")
    };
    assert_eq!((cancel.to, p.pos), (clone(), Pos(7)));
    let amend = Action::Amend {
        order,
        new_tick: Tick(ASK + 6),
        new_quantity: u(1_000_000),
    };
    // An ask's whole new escrow, its stored base (TRANSACTIONS 2), the maxIn an amend requires (1).
    let escrow = ConfirmedBounds {
        max_in: Some(u(1_000_000)),
        ..none
    };
    let b = build(&view, &through_the_clone(amend), &escrow, &ctx()).unwrap();
    let Call::Broker(BrokerCall::Op {
        op: MarketOp::Modify { p, .. },
        ..
    }) = &b.main
    else {
        panic!("the clone's amend")
    };
    assert_eq!((b.to, p.pos, p.new_tick), (clone(), Pos(7), Tick(ASK + 6)));
    // From the wallet itself the order is not its own: the book would refuse its cancel (NotOrderOwner).
    let direct = Intent {
        from: owner(),
        ..intent(Action::Cancel { order }, Funding::Wallet)
    };
    assert_eq!(
        build(&view, &direct, &none, &ctx()),
        Err(BuildError::NothingToDo)
    );
}

/// The positions a list names, in order.
fn positions_of(list: &crate::protocol::take_list::TakeList) -> Vec<(u32, u32)> {
    list.items()
        .filter_map(|item| match item {
            crate::protocol::take_list::ListItem::Pool(e) => Some((e.pos.0, e.tick)),
            crate::protocol::take_list::ListItem::Batch(_) => None,
        })
        .collect()
}

/// The worked market, the clone of `owner()` (EVENTS 2.1) with an ask of 1,000,000 at MID (position 7), and the owner's
/// own ask of 1,000,000 at MID − 10 (P 2.3449, position 8), the best; Bob's ask at ASK above both.
fn with_the_clones_and_the_owners_asks() -> crate::state::test_support::logs::Chain {
    let mut chain = with_a_clones_ask(MID);
    rest(&mut chain, owner(), MID - 10, false, u(1_000_000), 8);
    chain
}

/// A market buy of exactly 500,000 base within Bob's ask, every bound confirmed.
fn market_bounds() -> ConfirmedBounds {
    ConfirmedBounds {
        limit_tick: Some(Tick(ASK)),
        version: Some(VersionNo(1)),
        max_in: Some(u(1_200_000)),
        min_out: Some(u(500_000)),
        max_extra_out: Some(U256::ZERO),
        ..ConfirmedBounds::default()
    }
}

/// Spec: TRANSACTIONS 3 ("Own orders": a take's list leaves out the orders of the request's maker, the wallet or the
/// clone it goes `via`, by the address each order's word holds; the wallet's other clones are other makers), 2 (a
/// wallet-funded MARKET is a router swap); OLO_INDEXING 6 (best price first, each order at the tick seen), 2 (the clone
/// is its ask's maker), 3 (a buy's quote is its exact sum rounded up, its fee `ceil(sum × feePpm / 10^6)`)
#[test]
fn a_wallets_market_buy_fills_its_clones_ask_and_leaves_its_own_out() {
    let chain = with_the_clones_and_the_owners_asks();
    let view = Overlay::new(&chain.state);
    let direct = Intent {
        from: owner(),
        ..intent(
            buy_quantity(500_000, OrderType::Market, None),
            Funding::Wallet,
        )
    };
    let b = build(&view, &direct, &market_bounds(), &ctx()).unwrap();
    let Call::Router(RouterCall::Swap(swap)) = &b.main else {
        panic!("a router swap")
    };
    // The owner's own ask, the best, is not named: the clone's at MID comes first, at the tick seen.
    assert_eq!(positions_of(&swap.list)[0], (7, MID));
    assert!(!positions_of(&swap.list).iter().any(|(pos, _)| *pos == 8));
    // 500,000 × 2.345 = 1,172,500 exactly; its fee ceil(58.625) = 59.
    let take = b.estimated.unwrap();
    assert_eq!(
        (take.amount_out, take.amount_in, take.fee),
        (u(500_000), u(1_172_559), u(59))
    );
}

/// Spec: TRANSACTIONS 3 ("Own orders": the clone's own orders are the request's maker's, the wallet's are another
/// maker's), 2 (through a clone, a MARKET is the clone's take); OLO_INDEXING 6, 2, 3 (as above)
#[test]
fn a_clones_market_buy_leaves_its_own_ask_out_and_fills_the_wallets() {
    let chain = with_the_clones_and_the_owners_asks();
    let view = Overlay::new(&chain.state);
    let through = through_the_clone(buy_quantity(500_000, OrderType::Market, None));
    let b = build(&view, &through, &market_bounds(), &ctx()).unwrap();
    let Call::Broker(BrokerCall::Op {
        op: MarketOp::Take { list, .. },
        ..
    }) = &b.main
    else {
        panic!("the clone's take")
    };
    // The owner's direct ask at MID − 10 first; the clone's own at MID is not named.
    assert_eq!(positions_of(list)[0], (8, MID - 10));
    assert!(!positions_of(list).iter().any(|(pos, _)| *pos == 7));
    // 500,000 × 2.3449 = 1,172,450 exactly; its fee ceil(58.6225) = 59.
    let take = b.estimated.unwrap();
    assert_eq!(
        (take.amount_out, take.amount_in, take.fee),
        (u(500_000), u(1_172_509), u(59))
    );
}
