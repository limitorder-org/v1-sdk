//! The builder and the checks before signing held to each other on every row of BACKEND_API 3.1, every funding, a
//! wallet's and its clone's (TRANSACTIONS 1, 4, 5): what the builder builds the checks sign, with the same needs, and
//! both refuse a bound one unit past what the calldata enforces.

use super::*;

/// The orders of the round trip and the loose bounds each takes as a router swap: a buy and a sell, exact in and out,
/// IOC and FOK; a LIMIT GTC that crosses (at Bob's ask) and two that rest; a LIMIT_MAKER.
fn orders() -> Vec<(Action, ConfirmedBounds)> {
    let take = |limit: u32| ConfirmedBounds {
        limit_tick: Some(Tick(limit)),
        version: Some(VersionNo(1)),
        ..ConfirmedBounds::default()
    };
    let buy_out = ConfirmedBounds {
        max_in: Some(u(2_700_000)),
        min_out: Some(u(1_111_000)),
        max_extra_out: Some(u(9_000)),
        ..take(ASK)
    };
    let sell_in = ConfirmedBounds {
        max_in: Some(u(1_111_000)),
        min_out: Some(u(2_600_000)),
        max_unsold: Some(u(1_000)),
        ..take(BID)
    };
    let buy_in = ConfirmedBounds {
        max_in: Some(u(1_111_000)),
        min_out: Some(u(400_000)),
        max_unspent: Some(u(1_111_000)),
        ..take(ASK)
    };
    let sell_out = ConfirmedBounds {
        max_in: Some(u(500_000)),
        min_out: Some(u(1_111_000)),
        max_extra_out: Some(u(100_000)),
        ..take(BID)
    };
    let order = |side, amount, tif| Action::Order {
        side,
        order_type: OrderType::Limit,
        time_in_force: Some(tif),
        amount,
    };
    let (q, qq) = (Amount::Quantity, Amount::QuoteOrderQty);
    vec![
        (order(Side::Buy, q(u(1_111_000)), TimeInForce::Fok), buy_out),
        (
            order(Side::Sell, q(u(1_111_000)), TimeInForce::Fok),
            sell_in,
        ),
        (
            order(Side::Sell, q(u(1_111_000)), TimeInForce::Ioc),
            sell_in,
        ),
        (order(Side::Buy, qq(u(1_111_000)), TimeInForce::Ioc), buy_in),
        (order(Side::Buy, qq(u(1_111_000)), TimeInForce::Fok), buy_in),
        (
            order(Side::Sell, qq(u(1_111_000)), TimeInForce::Fok),
            sell_out,
        ),
        (
            order(Side::Buy, q(u(1_000_000)), TimeInForce::Gtc),
            take(ASK),
        ),
        (
            order(Side::Buy, q(u(1_000_000)), TimeInForce::Gtc),
            take(ASK - 1),
        ),
        (
            order(Side::Sell, q(u(1_000_000)), TimeInForce::Gtc),
            take(BID),
        ),
        (
            sell_quantity(1_000_000, OrderType::LimitMaker, None),
            // It never takes, and is refused with a version (TRANSACTIONS 1).
            ConfirmedBounds {
                version: None,
                ..take(BID + 1)
            },
        ),
    ]
}

/// Each order of [`orders`] with every funding, a wallet's and (from the book) its clone's, and the loose bounds its row
/// reads: a LIMIT no rounding and no minOut; a book take's maxIn and minOut, optional, left to the variants.
fn requests() -> Vec<(Intent, ConfirmedBounds)> {
    let mut out = Vec::new();
    for funding in [Funding::Wallet, Funding::BookOnly, Funding::BookThenWallet] {
        for (action, bounds) in orders() {
            let i = intent(action, funding);
            let b = match i.row() {
                Ok(Row::LimitGtc | Row::LimitMaker) => ConfirmedBounds {
                    max_in: None,
                    min_out: None,
                    max_extra_out: None,
                    max_unspent: None,
                    max_unsold: None,
                    ..bounds
                },
                Ok(Row::BookTake { .. }) => ConfirmedBounds {
                    max_in: None,
                    min_out: None,
                    ..bounds
                },
                _ => bounds,
            };
            out.push((i, b));
            if funding != Funding::Wallet {
                let through = Intent {
                    from: owner(),
                    via: Some(clone()),
                    ..i
                };
                out.push((through, b));
            }
        }
    }
    out
}

/// Spec: TRANSACTIONS 1 (the builder holds every bound given to what the calldata enforces), 5 (the checks before
/// signing recompute them from the calldata, check 6, and what it pulls, check 8), 4 (the approvals of what it pulls);
/// BACKEND_API 3.1 (the rows: router and book takes exact in and out, IOC and FOK, a LIMIT GTC that crosses and one
/// that rests, a LIMIT_MAKER; every funding; a wallet's and its clone's). The amounts are pinned by hand in the tests
/// above; this holds the builder and the checks to each other: what the builder signs off the checks sign, with the
/// same needs, and on calldata built under looser bounds the checks take a maxIn of exactly what it spends and a minOut
/// of exactly what it receives, and refuse either one unit tighter.
#[test]
fn what_the_builder_builds_the_checks_sign() {
    let mut chain = worked();
    with_clone(&mut chain);
    let view = Overlay::new(&chain.state);
    let book_state = chain.state.book();
    let address = |id: TokenId| book_state.token(id).unwrap().address;
    for (i, loose) in requests() {
        let b = build(&view, &i, &loose, &ctx()).unwrap_or_else(|e| panic!("{i:?}: {e}"));
        let verified = verify(&chain, &i, &loose, &b).unwrap_or_else(|e| panic!("{i:?}: {e}"));
        let needs: Vec<_> = b
            .needs
            .iter()
            .map(|n| (address(n.token), n.spender, n.amount))
            .collect();
        let signed: Vec<_> = verified
            .needs
            .iter()
            .map(|n| (n.token, n.spender, n.amount))
            .collect();
        assert_eq!(needs, signed, "{i:?}");
        let mut variants = Vec::new();
        if let Some(spent) = b.enforced.max_in {
            variants.push((
                ConfirmedBounds {
                    max_in: Some(spent),
                    ..loose
                },
                None,
            ));
            let tight = spent - u(1);
            variants.push((
                ConfirmedBounds {
                    max_in: Some(tight),
                    ..loose
                },
                Some("maxIn"),
            ));
        }
        if let (Some(least), true) = (
            b.enforced.min_out,
            matches!(i.row(), Ok(Row::BookTake { .. } | Row::RouterSwap { .. })),
        ) {
            variants.push((
                ConfirmedBounds {
                    min_out: Some(least),
                    ..loose
                },
                None,
            ));
            let tight = least + u(1);
            variants.push((
                ConfirmedBounds {
                    min_out: Some(tight),
                    ..loose
                },
                Some("minOut"),
            ));
        }
        for (bounds, refused) in variants {
            let on_loose = checked(verify(&chain, &i, &bounds, &b));
            assert_eq!(on_loose, refused.map_or(Ok(()), bound), "{i:?} {bounds:?}");
            // What the builder builds under them, if anything, the checks sign under them.
            if let Ok(rebuilt) = build(&view, &i, &bounds, &ctx()) {
                assert_eq!(
                    checked(verify(&chain, &i, &bounds, &rebuilt)),
                    Ok(()),
                    "{i:?} {bounds:?}"
                );
            } else {
                assert!(refused.is_some(), "{i:?} {bounds:?}");
            }
        }
    }
}
