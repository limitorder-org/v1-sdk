//! The bounds a request does not read (TRANSACTIONS 1, "The bounds each request reads", "—") and what another request
//! alone reads (BACKEND_API 3.6): each refused alone, by the builder and by the checks before signing on calldata built
//! without it.

use super::*;

/// Every bound a request may be given, one at a time, with its name.
fn each_bound() -> [(ConfirmedBounds, &'static str); 7] {
    let one = |f: fn(&mut ConfirmedBounds)| {
        let mut b = ConfirmedBounds::default();
        f(&mut b);
        b
    };
    [
        (one(|b| b.limit_tick = Some(Tick(ASK))), "limitTick"),
        (one(|b| b.max_in = Some(u(u64::MAX))), "maxIn"),
        (one(|b| b.min_out = Some(u(0))), "minOut"),
        (one(|b| b.deadline = Some(1_100)), "deadline"),
        (one(|b| b.max_extra_out = Some(u(0))), "maxExtraOut"),
        (one(|b| b.max_unspent = Some(u(0))), "maxUnspent"),
        (one(|b| b.max_unsold = Some(u(0))), "maxUnsold"),
    ]
}

/// Alice's ask of 1,000,000 at ASK, position 7 (q 0), of which Bob bought 1,000 units: 1,000 × 2.34567 = 2,345.67, a
/// buy's quote up, 2,346, its fee ceil(0.117…) = 1 (OLO_INDEXING 3).
fn with_a_filled_ask() -> Chain {
    let mut chain = worked();
    rest(&mut chain, alice(), ASK, false, u(1_000_000), 7);
    take(&mut chain, bob(), true, 7, 1_000, 2_346, 1);
    chain
}

/// Spec: TRANSACTIONS 1 (a cancel and a claim read no bound: one given is refused with `unenforceable`, naming it,
/// never built as if it were absent; a deadline among them, the book's entries having none, 3 "Deadline"), 5 (check
/// 6: a bound the user confirmed that the request does not read); BACKEND_API 1.5 (-1013)
#[test]
fn a_cancel_or_a_claim_refuses_every_bound() {
    let chain = with_a_filled_ask();
    let view = Overlay::new(&chain.state);
    let order = OrderRef::Pool {
        version: VersionNo(1),
        pos: Pos(7),
    };
    for action in [Action::Cancel { order }, Action::Claim { order }] {
        let i = intent(action, Funding::Wallet);
        let plain = build(&view, &i, &ConfirmedBounds::default(), &ctx()).unwrap();
        assert_eq!(
            checked(verify(&chain, &i, &ConfirmedBounds::default(), &plain)),
            Ok(())
        );
        for (b, name) in each_bound() {
            assert_eq!(
                (
                    built(build(&view, &i, &b, &ctx())),
                    checked(verify(&chain, &i, &b, &plain))
                ),
                (refused(name), bound(name)),
                "{action:?}"
            );
        }
    }
}

/// Spec: TRANSACTIONS 1 (a ladder reads no bound, a maxIn included: its orders escrow each token on its own, 2), 5
/// (check 6)
#[test]
fn a_ladder_refuses_every_bound() {
    let chain = worked();
    let view = Overlay::new(&chain.state);
    let i = intent(
        Action::Ladder {
            slot: Slot(7),
            orders: [
                Some(LadderOrder {
                    is_bid: false,
                    tick: Tick(ASK + 10),
                    amount: u(1_000_000),
                }),
                None,
                None,
                None,
            ],
            mask: None,
        },
        Funding::BookOnly,
    );
    let plain = build(&view, &i, &ConfirmedBounds::default(), &ctx()).unwrap();
    assert_eq!(
        checked(verify(&chain, &i, &ConfirmedBounds::default(), &plain)),
        Ok(())
    );
    for (b, name) in each_bound() {
        assert_eq!(
            (
                built(build(&view, &i, &b, &ctx())),
                checked(verify(&chain, &i, &b, &plain))
            ),
            (refused(name), bound(name))
        );
    }
}

/// Spec: TRANSACTIONS 1 (a deposit reads maxIn alone, held as its `amount`; a withdrawal reads none), 2 ("Deposits and
/// withdrawals": exactly `amount` leaves the wallet), 5 (check 6)
#[test]
fn a_deposit_holds_max_in_and_a_withdrawal_refuses_every_bound() {
    let chain = worked();
    let view = Overlay::new(&chain.state);
    let token = chain.state.book().token(TokenId(2)).unwrap().address;
    let amount = u(5_000_000);
    let deposit = intent(Action::Deposit { token, amount }, Funding::Wallet);
    let plain = build(&view, &deposit, &ConfirmedBounds::default(), &ctx()).unwrap();
    for (max_in, builder, checks) in [
        (5_000_000, Ok(()), Ok(())),
        (4_999_999, refused("maxIn"), bound("maxIn")),
    ] {
        let b = ConfirmedBounds {
            max_in: Some(u(max_in)),
            ..ConfirmedBounds::default()
        };
        assert_eq!(
            (
                built(build(&view, &deposit, &b, &ctx())),
                checked(verify(&chain, &deposit, &b, &plain))
            ),
            (builder, checks)
        );
    }
    for (b, name) in each_bound().into_iter().filter(|(_, n)| *n != "maxIn") {
        assert_eq!(
            (
                built(build(&view, &deposit, &b, &ctx())),
                checked(verify(&chain, &deposit, &b, &plain))
            ),
            (refused(name), bound(name))
        );
    }
    let withdraw = intent(Action::Withdraw { token, amount }, Funding::Wallet);
    let plain = build(&view, &withdraw, &ConfirmedBounds::default(), &ctx()).unwrap();
    for (b, name) in each_bound() {
        assert_eq!(
            (
                built(build(&view, &withdraw, &b, &ctx())),
                checked(verify(&chain, &withdraw, &b, &plain))
            ),
            (refused(name), bound(name))
        );
    }
}

/// Spec: TRANSACTIONS 1 (a take reads the rounding BACKEND_API 3.5 names for its request, and refuses the other two),
/// 5 (check 6)
#[test]
fn a_take_refuses_another_requests_rounding() {
    let chain = worked();
    let view = Overlay::new(&chain.state);
    for funding in [Funding::Wallet, Funding::BookOnly] {
        let i = intent(buy_quantity(1_111_000, OrderType::Market, None), funding);
        let fit = take_bounds();
        let loose = build(&view, &i, &fit, &ctx()).unwrap();
        for (b, name) in [
            (
                ConfirmedBounds {
                    max_unspent: Some(u(0)),
                    ..fit
                },
                "maxUnspent",
            ),
            (
                ConfirmedBounds {
                    max_unsold: Some(u(0)),
                    ..fit
                },
                "maxUnsold",
            ),
        ] {
            assert_eq!(
                (
                    built(build(&view, &i, &b, &ctx())),
                    checked(verify(&chain, &i, &b, &loose))
                ),
                (refused(name), bound(name)),
                "{funding:?}"
            );
        }
    }
}

/// Spec: TRANSACTIONS 1 (a bound the request does not read is refused, before anything else of the request is read: a
/// cancel's or a claim's deadline whatever its order, an amend's deadline though its required maxIn is missing);
/// BACKEND_API 1.5 (-1013 before -2011 or a missing bound)
#[test]
fn a_bound_not_read_is_refused_before_anything_else() {
    let mut chain = worked();
    rest(&mut chain, alice(), ASK, false, u(1_000_000), 7);
    let view = Overlay::new(&chain.state);
    let late = ConfirmedBounds {
        deadline: Some(u64::MAX),
        ..ConfirmedBounds::default()
    };
    let bobs = OrderRef::Pool {
        version: VersionNo(1),
        pos: Pos(1),
    };
    let unfilled = OrderRef::Pool {
        version: VersionNo(1),
        pos: Pos(7),
    };
    for action in [
        Action::Cancel { order: bobs },
        Action::Claim { order: unfilled },
        Action::Amend {
            order: unfilled,
            new_tick: Tick(ASK + 1),
            new_quantity: u(1_000_000),
        },
    ] {
        let i = intent(action, Funding::BookOnly);
        assert_eq!(
            built(build(&view, &i, &late, &ctx())),
            refused("deadline"),
            "{action:?}"
        );
    }
}

/// A request of every row of BACKEND_API 3.1 but the router's, a LIMIT GTC's both forms and a cancel and a claim among
/// them, with the bounds that each requires, on [`with_a_filled_ask`].
fn every_row_but_the_routers(chain: &Chain) -> Vec<(Intent, ConfirmedBounds)> {
    let token = chain.state.book().token(TokenId(2)).unwrap().address;
    let amount = u(5_000_000);
    let order = OrderRef::Pool {
        version: VersionNo(1),
        pos: Pos(7),
    };
    let none = ConfirmedBounds::default();
    let at = |tick| ConfirmedBounds {
        limit_tick: Some(Tick(tick)),
        ..none
    };
    let gtc = buy_quantity(1_000_000, OrderType::Limit, Some(TimeInForce::Gtc));
    let crossing = ConfirmedBounds {
        version: Some(VersionNo(1)),
        ..at(ASK)
    };
    let ask = LadderOrder {
        is_bid: false,
        tick: Tick(ASK + 10),
        amount: u(1_000_000),
    };
    let ladder = Action::Ladder {
        slot: Slot(7),
        orders: [Some(ask), None, None, None],
        mask: None,
    };
    let amend = Action::Amend {
        order,
        new_tick: Tick(ASK + 1),
        new_quantity: u(1_000_000),
    };
    let max_in = ConfirmedBounds {
        max_in: Some(amount),
        ..none
    };
    let maker = buy_quantity(1_000_000, OrderType::LimitMaker, None);
    let wallet = |action, bounds| (intent(action, Funding::Wallet), bounds);
    vec![
        (
            intent(
                buy_quantity(1_111_000, OrderType::Market, None),
                Funding::BookThenWallet,
            ),
            take_bounds(),
        ),
        wallet(gtc, at(ASK - 1)),
        wallet(gtc, crossing),
        wallet(maker, at(ASK - 1)),
        wallet(amend, max_in),
        wallet(Action::Cancel { order }, none),
        wallet(Action::Claim { order }, none),
        wallet(ladder, none),
        wallet(Action::Deposit { token, amount }, none),
        wallet(Action::Withdraw { token, amount }, none),
    ]
}

/// Spec: BACKEND_API 3.6 (`nativeIn` and `nativeOut`, like `recipient` and `maxFlips`, on the router rows only;
/// `release` a cancel's and a claim's); TRANSACTIONS 1 (what a request does not read is refused by its name, never
/// built or signed as if it were not given), 5 (check 7)
#[test]
fn what_only_another_request_reads_is_neither_built_nor_signed() {
    let chain = with_a_filled_ask();
    let view = Overlay::new(&chain.state);
    for (i, bounds) in every_row_but_the_routers(&chain) {
        let plain = build(&view, &i, &bounds, &ctx()).unwrap_or_else(|e| panic!("{i:?}: {e}"));
        let signed = |i: &Intent| {
            let side = Some(false);
            checked(verify_with(&chain, i, &bounds, &plain, side, None))
        };
        assert_eq!(signed(&i), Ok(()), "{i:?}");
        let mut given = vec![
            (
                Intent {
                    native_in: true,
                    ..i
                },
                "nativeIn",
            ),
            (
                Intent {
                    native_out: true,
                    ..i
                },
                "nativeOut",
            ),
        ];
        if !matches!(i.action, Action::Cancel { .. } | Action::Claim { .. }) {
            let to = |release| Intent {
                release: Some(release),
                ..i
            };
            given.extend([Release::Book, Release::Wallet].map(|r| (to(r), "release")));
        }
        for (named, parameter) in given {
            let illegal = Illegal { parameter };
            assert_eq!(
                (built(build(&view, &named, &bounds, &ctx())), signed(&named)),
                (
                    Err(BuildError::Illegal(illegal)),
                    Err(Refusal::Illegal(illegal))
                ),
                "{named:?}"
            );
        }
    }
}
