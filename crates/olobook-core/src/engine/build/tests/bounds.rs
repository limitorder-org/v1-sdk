//! The bounds the user confirmed, held on every request (TRANSACTIONS 1, "The bounds each request reads"; 2, what the
//! chain enforces of each entry; 5, check 6), one unit either side of what the chain enforces, by the builder and,
//! apart, by the checks before signing on calldata built under looser bounds. Expected amounts are worked out by hand
//! from OLO_ROUTER's recipes and TRANSACTIONS 2's formulas on OLO_INDEXING 6's worked market (6/6 decimals, 50 ppm;
//! Bob's ask and bid of 5e12 at P 2.34567 and 2.34467).

use super::*;
use crate::derived::fixtures::take;
use crate::protocol::batch_word::BatchKind;
use crate::protocol::calls::{Settlement, encode_call};
use crate::protocol::params::Tag;
use crate::protocol::verify::{
    CloneFacts, Facts, MarketFacts, Refusal, TxKind, UnsignedTx, Verified, verify_response,
};

/// The SDK's own facts of market 1 on `chain` (TRANSACTIONS 5, "Facts read on the chain"): K, the tokens' addresses,
/// the current tag as `configOf` gives it, the market's current version's, the clone of `owner()` when the intent goes
/// through one.
pub(super) fn facts(
    chain: &Chain,
    intent: &Intent,
    order_side: Option<bool>,
    live_mask: Option<u8>,
) -> Facts {
    let book_state = chain.state.book();
    let address = |id| book_state.token(TokenId(id)).unwrap().address;
    let market = book_state.market(MarketId(1)).unwrap();
    let current = book_state
        .version((MarketId(1), market.current_version))
        .unwrap();
    Facts {
        chain_id: intent.chain_id,
        book: book(),
        router: ROUTER,
        weth: None,
        market: MarketFacts {
            id: MarketId(1),
            k: market.key,
            base: TokenId(1),
            quote: TokenId(2),
            base_address: address(1),
            quote_address: address(2),
            current: Tag {
                maker_bps: current.maker_bps,
                fee_ppm: current.fee_ppm,
                version: current.version,
            },
        },
        clone: intent.via.map(|address| CloneFacts {
            address,
            factory_clone: true,
            owner: intent.from,
        }),
        order_side,
        hosting: None,
        live_mask,
        fee_on_transfer: BTreeSet::new(),
        older: None,
        now: 1_000,
    }
}

/// The checks before signing on a build's main transaction alone (no approval is outstanding).
fn verify(
    chain: &Chain,
    intent: &Intent,
    bounds: &ConfirmedBounds,
    b: &Build,
) -> Result<Verified, Refusal> {
    verify_with(chain, intent, bounds, b, None, None)
}

fn verify_with(
    chain: &Chain,
    intent: &Intent,
    bounds: &ConfirmedBounds,
    b: &Build,
    order_side: Option<bool>,
    live_mask: Option<u8>,
) -> Result<Verified, Refusal> {
    let main = UnsignedTx {
        kind: TxKind::Main,
        chain_id: intent.chain_id,
        from: intent.from,
        to: b.to,
        value: b.value,
        data: encode_call(&b.main).unwrap(),
    };
    verify_response(
        intent,
        bounds,
        &facts(chain, intent, order_side, live_mask),
        &[main],
    )
}

fn refused(constraint: &'static str) -> Result<(), BuildError> {
    Err(BuildError::Unenforceable { constraint })
}

fn bound(which: &'static str) -> Result<(), Refusal> {
    Err(Refusal::Bound { which })
}

/// A build's outcome without its value.
fn built(r: Result<Build, BuildError>) -> Result<(), BuildError> {
    r.map(|_| ())
}

fn checked(r: Result<Verified, Refusal>) -> Result<(), Refusal> {
    r.map(|_| ())
}

fn sell_quantity(x: u64, kind: OrderType, tif: Option<TimeInForce>) -> Action {
    Action::Order {
        side: Side::Sell,
        order_type: kind,
        time_in_force: tif,
        amount: Amount::Quantity(u(x)),
    }
}

/// Spec: TRANSACTIONS 1 (maxIn bounds the wallet and the book account alike, `book_only` too; held to what section 2
/// derives, to the unit), 2 (a book take's maxIn: the ticks' bound, here `ceil(A × P) + ceil(A × P × f)`; its minOut:
/// FOK in the output's unit, `A − maxLeft`), 5 (check 6); OLO_ROUTER recipes ("exact out, buy exactly 1,111,000 B |
/// buy, base mode, B' = 1,120,000, FOK maxLeft 9,000 | charged 2,627,283 Q": 1,120,000 × 2.34567 = 2,627,150.4, up
/// 2,627,151, its fee 131.3575… up 132)
#[test]
fn a_book_take_holds_max_in_and_min_out_to_the_unit() {
    let chain = worked();
    let view = Overlay::new(&chain.state);
    for funding in [Funding::BookOnly, Funding::BookThenWallet] {
        let i = intent(buy_quantity(1_111_000, OrderType::Market, None), funding);
        let loose = build(&view, &i, &take_bounds(), &ctx()).unwrap();
        for (max_in, min_out, builder, checks) in [
            (2_627_283, 1_111_000, Ok(()), Ok(())),
            (2_627_282, 1_111_000, refused("maxIn"), bound("maxIn")),
            (2_627_283, 1_111_001, refused("minOut"), bound("minOut")),
        ] {
            let b = ConfirmedBounds {
                max_in: Some(u(max_in)),
                min_out: Some(u(min_out)),
                ..take_bounds()
            };
            assert_eq!(
                (
                    built(build(&view, &i, &b, &ctx())),
                    checked(verify(&chain, &i, &b, &loose))
                ),
                (builder, checks),
                "{funding:?}"
            );
        }
        // Neither is required of a book take (TRANSACTIONS 1): without them it builds as before.
        let none = ConfirmedBounds {
            max_in: None,
            min_out: None,
            ..take_bounds()
        };
        assert_eq!(
            (
                built(build(&view, &i, &none, &ctx())),
                checked(verify(&chain, &i, &none, &loose))
            ),
            (Ok(()), Ok(()))
        );
    }
}

/// Spec: TRANSACTIONS 2 (a sell's maxIn: the amount in the input's unit; its minOut: the ticks' bound with FOK, 0 with
/// IOC), 1 (held to the unit), 5 (check 6); OLO_ROUTER recipes ("exact in, sell 1,111,000 B | sell, base mode, E =
/// 1,110,000, FOK maxLeft 0 | charged 1,110,000 B; 2,602,452 Q received": 1,110,000 × 2.34467 = 2,602,583.7, down
/// 2,602,583, less its fee ceil(2,602,584 × 50 / 10^6) = 131)
#[test]
fn a_book_sell_holds_its_amount_and_the_ticks_least_output() {
    let chain = worked();
    let view = Overlay::new(&chain.state);
    let fok = intent(
        sell_quantity(1_111_000, OrderType::Limit, Some(TimeInForce::Fok)),
        Funding::BookOnly,
    );
    let sell_bounds = ConfirmedBounds {
        limit_tick: Some(Tick(BID)),
        version: Some(VersionNo(1)),
        max_unsold: Some(u(1_000)),
        ..ConfirmedBounds::default()
    };
    let loose = build(&view, &fok, &sell_bounds, &ctx()).unwrap();
    for (max_in, min_out, builder, checks) in [
        (1_110_000, 2_602_452, Ok(()), Ok(())),
        (1_109_999, 2_602_452, refused("maxIn"), bound("maxIn")),
        (1_110_000, 2_602_453, refused("minOut"), bound("minOut")),
    ] {
        let b = ConfirmedBounds {
            max_in: Some(u(max_in)),
            min_out: Some(u(min_out)),
            ..sell_bounds
        };
        assert_eq!(
            (
                built(build(&view, &fok, &b, &ctx())),
                checked(verify(&chain, &fok, &b, &loose))
            ),
            (builder, checks)
        );
    }
    // With IOC nothing guarantees a least output: 0 holds, 1 does not.
    let ioc = intent(
        sell_quantity(1_111_000, OrderType::Market, None),
        Funding::BookOnly,
    );
    let loose = build(&view, &ioc, &sell_bounds, &ctx()).unwrap();
    for (min_out, builder, checks) in [(0, Ok(()), Ok(())), (1, refused("minOut"), bound("minOut"))]
    {
        let b = ConfirmedBounds {
            min_out: Some(u(min_out)),
            ..sell_bounds
        };
        assert_eq!(
            (
                built(build(&view, &ioc, &b, &ctx())),
                checked(verify(&chain, &ioc, &b, &loose))
            ),
            (builder, checks)
        );
    }
}

/// Spec: TRANSACTIONS 2 (a crossing LIMIT GTC buy is a takeThenRest, its maxIn `ceil(A × P(limitTick)) + ceil(A ×
/// P(limitTick) × f) + 1`: 1,000,000 × 2.34567 = 2,345,670, its fee ceil(117.2835) = 118, so 2,345,789; its minOut
/// none), 1 (a LIMIT reads no minOut: refused, never ignored), 5 (check 6)
#[test]
fn a_take_then_rest_holds_max_in_and_refuses_a_min_out() {
    let chain = worked();
    let view = Overlay::new(&chain.state);
    let at_ask = ConfirmedBounds {
        limit_tick: Some(Tick(ASK)),
        version: Some(VersionNo(1)),
        ..ConfirmedBounds::default()
    };
    for funding in [Funding::BookOnly, Funding::Wallet] {
        let i = intent(
            buy_quantity(1_000_000, OrderType::Limit, Some(TimeInForce::Gtc)),
            funding,
        );
        let loose = build(&view, &i, &at_ask, &ctx()).unwrap();
        assert!(matches!(
            loose.main,
            Call::Book(BookCall::Op(MarketOp::TakeThenRest { .. }))
        ));
        for (max_in, builder, checks) in [
            (2_345_789, Ok(()), Ok(())),
            (2_345_788, refused("maxIn"), bound("maxIn")),
        ] {
            let b = ConfirmedBounds {
                max_in: Some(u(max_in)),
                ..at_ask
            };
            assert_eq!(
                (
                    built(build(&view, &i, &b, &ctx())),
                    checked(verify(&chain, &i, &b, &loose))
                ),
                (builder, checks),
                "{funding:?}"
            );
        }
        let min_out = ConfirmedBounds {
            min_out: Some(u(1)),
            ..at_ask
        };
        assert_eq!(
            (
                built(build(&view, &i, &min_out, &ctx())),
                checked(verify(&chain, &i, &min_out, &loose))
            ),
            (refused("minOut"), bound("minOut"))
        );
    }
}

/// Spec: TRANSACTIONS 2 (a place's maxIn its escrow: a bid's `quoteUp(stored, tick)`, 1,000,000 × 2.34566 =
/// 2,345,660; an ask's stored base), 1 (held whatever the funding, to the unit; a LIMIT reads no minOut and no
/// deadline), 5 (check 6)
#[test]
fn a_place_holds_its_escrow_as_max_in() {
    let chain = worked();
    let view = Overlay::new(&chain.state);
    for (action, limit, escrow) in [
        (
            buy_quantity(1_000_000, OrderType::LimitMaker, None),
            ASK - 1,
            2_345_660,
        ),
        (
            sell_quantity(1_000_000, OrderType::Limit, Some(TimeInForce::Gtc)),
            BID + 1,
            1_000_000,
        ),
    ] {
        for funding in [Funding::BookOnly, Funding::BookThenWallet, Funding::Wallet] {
            let i = intent(action, funding);
            let at = ConfirmedBounds {
                limit_tick: Some(Tick(limit)),
                ..ConfirmedBounds::default()
            };
            let loose = build(&view, &i, &at, &ctx()).unwrap();
            assert!(matches!(
                loose.main,
                Call::Book(BookCall::Op(MarketOp::Place { .. }))
            ));
            for (max_in, builder, checks) in [
                (escrow, Ok(()), Ok(())),
                (escrow - 1, refused("maxIn"), bound("maxIn")),
            ] {
                let b = ConfirmedBounds {
                    max_in: Some(u(max_in)),
                    ..at
                };
                assert_eq!(
                    (
                        built(build(&view, &i, &b, &ctx())),
                        checked(verify(&chain, &i, &b, &loose))
                    ),
                    (builder, checks),
                    "{funding:?}"
                );
            }
            for (b, name) in [
                (
                    ConfirmedBounds {
                        min_out: Some(u(1)),
                        ..at
                    },
                    "minOut",
                ),
                (
                    ConfirmedBounds {
                        deadline: Some(2_000),
                        ..at
                    },
                    "deadline",
                ),
                (
                    ConfirmedBounds {
                        max_unsold: Some(u(0)),
                        ..at
                    },
                    "maxUnsold",
                ),
            ] {
                assert_eq!(
                    (
                        built(build(&view, &i, &b, &ctx())),
                        checked(verify(&chain, &i, &b, &loose))
                    ),
                    (refused(name), bound(name))
                );
            }
        }
    }
}

/// Spec: TRANSACTIONS 1 (a LIMIT_MAKER never takes and is refused with a `version`, `-1100` naming it, by the builder
/// and by the checks before signing; a LIMIT GTC that does not cross leaves the one it is given unread: the same
/// call); BACKEND_API 3.6 (so, whether or not it crosses, which only the view tells)
#[test]
fn a_version_is_refused_on_a_limit_maker_and_unread_by_a_limit_that_rests() {
    let chain = worked();
    let view = Overlay::new(&chain.state);
    let at = |version| ConfirmedBounds {
        limit_tick: Some(Tick(ASK - 1)),
        version,
        ..ConfirmedBounds::default()
    };
    let (none, one) = (at(None), at(Some(VersionNo(1))));
    let maker = intent(
        buy_quantity(1_000_000, OrderType::LimitMaker, None),
        Funding::Wallet,
    );
    let place = build(&view, &maker, &none, &ctx()).unwrap();
    assert_eq!(checked(verify(&chain, &maker, &none, &place)), Ok(()));
    let illegal = Illegal {
        parameter: "version",
    };
    assert_eq!(
        built(build(&view, &maker, &one, &ctx())),
        Err(BuildError::Illegal(illegal))
    );
    assert_eq!(
        checked(verify(&chain, &maker, &one, &place)),
        Err(Refusal::Illegal(illegal))
    );
    let gtc = intent(
        buy_quantity(1_000_000, OrderType::Limit, Some(TimeInForce::Gtc)),
        Funding::Wallet,
    );
    let rests = build(&view, &gtc, &one, &ctx()).unwrap();
    assert_eq!(rests, build(&view, &gtc, &none, &ctx()).unwrap());
    assert_eq!(checked(verify(&chain, &gtc, &one, &rests)), Ok(()));
}

/// Spec: TRANSACTIONS 1 (an amend requires maxIn: without it a refusal; it reads no limitTick, its `tick` being its
/// price), 2 (its maxIn the whole new escrow: an ask's stored base, 1,200,000), 5 (check 6: a bound the request
/// requires that the user did not confirm); BACKEND_API 1.5 (a build without a required bound is refused)
#[test]
fn an_amend_requires_max_in() {
    let mut chain = worked();
    rest(&mut chain, alice(), ASK + 5, false, u(1_000_000), 7);
    let view = Overlay::new(&chain.state);
    let i = intent(
        Action::Amend {
            order: OrderRef::Pool {
                version: VersionNo(1),
                pos: Pos(7),
            },
            new_tick: Tick(ASK + 9),
            new_quantity: u(1_200_000),
        },
        Funding::BookOnly,
    );
    let exact = ConfirmedBounds {
        max_in: Some(u(1_200_000)),
        ..ConfirmedBounds::default()
    };
    let loose = build(&view, &i, &exact, &ctx()).unwrap();
    let side = Some(false);
    assert_eq!(
        checked(verify_with(&chain, &i, &exact, &loose, side, None)),
        Ok(())
    );
    let none = ConfirmedBounds::default();
    assert_eq!(
        (
            built(build(&view, &i, &none, &ctx())),
            checked(verify_with(&chain, &i, &none, &loose, side, None))
        ),
        (
            Err(BuildError::MissingBounds {
                missing: vec!["maxIn"]
            }),
            Err(Refusal::Unconfirmed { bound: "maxIn" })
        )
    );
    let tight = ConfirmedBounds {
        max_in: Some(u(1_199_999)),
        ..exact
    };
    assert_eq!(
        (
            built(build(&view, &i, &tight, &ctx())),
            checked(verify_with(&chain, &i, &tight, &loose, side, None))
        ),
        (refused("maxIn"), bound("maxIn"))
    );
    let limited = ConfirmedBounds {
        limit_tick: Some(Tick(ASK + 9)),
        ..exact
    };
    assert_eq!(
        (
            built(build(&view, &i, &limited, &ctx())),
            checked(verify_with(&chain, &i, &limited, &loose, side, None))
        ),
        (refused("limitTick"), bound("limitTick"))
    );
}

/// Spec: TRANSACTIONS 3 ("Nothing to claim": the book reverts a claim that pays nothing; a pool order's claim needs an
/// unclaimed fill, a batch claim one in its slot, the book claiming the slot's every filled sub-order); BACKEND_API 1.5
/// (-2011: nothing to claim)
#[test]
fn a_claim_with_nothing_to_claim_is_refused() {
    let mut chain = worked();
    rest(&mut chain, alice(), ASK, false, u(1_000_000), 7);
    let pool = OrderRef::Pool {
        version: VersionNo(1),
        pos: Pos(7),
    };
    let claim = |order| intent(Action::Claim { order }, Funding::Wallet);
    let none = ConfirmedBounds::default();
    assert_eq!(
        built(build(
            &Overlay::new(&chain.state),
            &claim(pool),
            &none,
            &ctx()
        )),
        Err(BuildError::NothingToDo)
    );
    take(&mut chain, bob(), true, 7, 1_000, 2_346, 1);
    assert_eq!(
        built(build(
            &Overlay::new(&chain.state),
            &claim(pool),
            &none,
            &ctx()
        )),
        Ok(())
    );
    // A slot of two asks, nothing filled: nothing to claim.
    post(
        &mut chain,
        alice(),
        9,
        [
            Some((ASK + 10, false, u(1_000_000))),
            Some((ASK + 20, false, u(1_000_000))),
            None,
            None,
        ],
    );
    let slot = OrderRef::Slot {
        version: VersionNo(1),
        slot: Slot(9),
    };
    assert_eq!(
        built(build(
            &Overlay::new(&chain.state),
            &claim(slot),
            &none,
            &ctx()
        )),
        Err(BuildError::NothingToDo)
    );
}

/// Spec: TRANSACTIONS 3 ("A batch claim names its slot": the book claims a slot's every filled sub-order, so a claim
/// names the slot and its version; one by a sub-order's index refused); BACKEND_API 1.5 (an order of a kind the request
/// does not take, a sub-order for a claim or a slot for an amend or a cancel: `-1100`, `order.kind`); TRANSACTIONS 2 (a
/// batch claim is manageBatchSubs's)
#[test]
fn a_batch_claim_names_its_slot() {
    let mut chain = worked();
    post(
        &mut chain,
        alice(),
        9,
        [
            Some((ASK, false, u(1_000_000))),
            Some((ASK + 20, false, u(1_000_000))),
            None,
            None,
        ],
    );
    // Bob buys 1,000 of index 0 at the ask's tick: the pool take's sums above, at the same tick.
    let bought = TakeEv {
        key: market_key(1, 1),
        taker: bob(),
        buy: true,
        count: 1,
        base: 1_000,
        quote: 2_346,
        fee: 1,
        fills: batch_fills(alice(), 9, &[(0, 0, 1_000)]),
    };
    chain.ok(&[vec![bought.ev()]]);
    let claim = |order| intent(Action::Claim { order }, Funding::Wallet);
    let none = ConfirmedBounds::default();
    let slot = OrderRef::Slot {
        version: VersionNo(1),
        slot: Slot(9),
    };
    let main = build(&Overlay::new(&chain.state), &claim(slot), &none, &ctx())
        .unwrap()
        .main;
    let Call::Book(BookCall::Op(MarketOp::Batch { p, .. })) = main else {
        panic!("not a batch call: {main:?}");
    };
    assert_eq!((p.kind, p.slot), (BatchKind::Claim, Slot(9)));
    for index in [0, 1, 2] {
        let one = OrderRef::Batch {
            version: VersionNo(1),
            slot: Slot(9),
            index,
        };
        assert_eq!(
            build(&Overlay::new(&chain.state), &claim(one), &none, &ctx()).map(|_| ()),
            Err(BuildError::Illegal(Illegal {
                parameter: "order.kind"
            }))
        );
    }
    let cancel = intent(Action::Cancel { order: slot }, Funding::Wallet);
    let amend = Action::Amend {
        order: slot,
        new_tick: Tick(ASK + 9),
        new_quantity: u(1_000_000),
    };
    let escrow = ConfirmedBounds {
        max_in: Some(u(1_000_000)),
        ..ConfirmedBounds::default()
    };
    for (i, bounds) in [(cancel, none), (intent(amend, Funding::Wallet), escrow)] {
        assert_eq!(
            build(&Overlay::new(&chain.state), &i, &bounds, &ctx()).map(|_| ()),
            Err(BuildError::Illegal(Illegal {
                parameter: "order.kind"
            }))
        );
    }
}

/// Spec: TRANSACTIONS 2 ("Through a Broker clone", "Payouts": only a cancel or a claim settles by the release asked;
/// every other operation settles Internal, a batch modify's included, whatever `manageBatch` names (Broker `_exec`),
/// and a request asking its release to the wallet for one is refused, -1100 `release`), 5 (check 5: the Settlement)
#[test]
fn through_a_clone_only_a_cancel_or_a_claim_releases_to_the_wallet() {
    let mut chain = worked();
    with_clone(&mut chain);
    post(
        &mut chain,
        clone(),
        7,
        [Some((ASK + 10, false, u(1_000_000))), None, None, None],
    );
    let view = Overlay::new(&chain.state);
    let order = OrderRef::Batch {
        version: VersionNo(1),
        slot: Slot(7),
        index: 0,
    };
    let amend = through_the_clone(Action::Amend {
        order,
        new_tick: Tick(ASK + 11),
        new_quantity: u(1_000_000),
    });
    let max_in = ConfirmedBounds {
        max_in: Some(u(1_000_000)),
        ..ConfirmedBounds::default()
    };
    let internal = build(&view, &amend, &max_in, &ctx()).unwrap();
    let Call::Broker(BrokerCall::Op { settlement, .. }) = &internal.main else {
        panic!("the clone's manageBatch")
    };
    assert_eq!(*settlement, Some(Settlement::Internal));
    let side = Some(false);
    assert_eq!(
        checked(verify_with(&chain, &amend, &max_in, &internal, side, None)),
        Ok(())
    );
    let to_wallet = Intent {
        release: Some(Release::Wallet),
        ..amend
    };
    let illegal = Illegal {
        parameter: "release",
    };
    assert_eq!(
        (
            built(build(&view, &to_wallet, &max_in, &ctx())),
            checked(verify_with(
                &chain, &to_wallet, &max_in, &internal, side, None
            ))
        ),
        (
            Err(BuildError::Illegal(illegal)),
            Err(Refusal::Illegal(illegal))
        )
    );
    // A cancel goes where its release asks.
    let cancel = Intent {
        release: Some(Release::Wallet),
        ..through_the_clone(Action::Cancel { order })
    };
    let b = build(&view, &cancel, &ConfirmedBounds::default(), &ctx()).unwrap();
    let Call::Broker(BrokerCall::Op { settlement, .. }) = &b.main else {
        panic!("the clone's manageBatch")
    };
    assert_eq!(*settlement, Some(Settlement::OwnerWallet));
}

/// Spec: TRANSACTIONS 3 ("Deadline": a router swap's deadline; one at or before the view's block time the router would
/// revert, `Expired`), 1 (a router swap takes a deadline); BACKEND_API 1.5 (-1100, `deadline`)
#[test]
fn a_deadline_past_at_the_view_is_refused() {
    let chain = worked();
    let view = Overlay::new(&chain.state);
    let now = chain.state.book().cursor().time;
    let i = intent(
        buy_quantity(1_111_000, OrderType::Market, None),
        Funding::Wallet,
    );
    let at = |deadline| ConfirmedBounds {
        deadline: Some(deadline),
        ..take_bounds()
    };
    assert_eq!(
        built(build(&view, &i, &at(now), &ctx())),
        Err(BuildError::Illegal(Illegal {
            parameter: "deadline"
        }))
    );
    assert_eq!(built(build(&view, &i, &at(now + 1), &ctx())), Ok(()));
}

mod ladder;
mod round_trip;
mod unread;
