//! What holds of every take build, on books of any shape (`engine::fixtures::books`), whatever gas costs: the bounds a
//! quote suggests pass its build at the same view, and no build breaks a bound the user confirmed (TRANSACTIONS 1; 3,
//! "When gas moves"; BACKEND_API 3.4). A build is run as the chain would run it: its calldata checked as before a
//! signature (TRANSACTIONS 5), then replayed by the router (OLO_ROUTER) or walked as the book walks it (OLO_INDEXING
//! 3).

use proptest::prelude::*;

use super::bounds::facts;
use super::*;
use crate::engine::fixtures::books::{Book, books_with_collisions, past_an_order};
use crate::engine::gas::GasPrice;
use crate::engine::quote::{quote, suggested_bounds};
use crate::engine::router::{RouterContext, replay};
use crate::engine::walk;
use crate::protocol::calls::encode_call;
use crate::protocol::intent::Exact;
use crate::protocol::params::Tag;
use crate::protocol::verify::{TxKind, UnsignedTx, verify_response};

/// A request to a book: what it fixes and how much, in 1/10,000 of the side's depth, and how it is paid.
#[derive(Clone, Copy, Debug)]
struct Ask {
    side: Side,
    exact: Exact,
    share: u64,
    /// Or what a few of the best orders hold, and a little more: less than a unit of many.
    past: Option<(usize, u64)>,
    fok: bool,
    wallet: bool,
    max_flips: Option<u8>,
}

fn asks() -> impl Strategy<Value = Ask> {
    let share = prop_oneof![1u64..100, 100u64..9_000, 9_000u64..11_000];
    let max_flips = prop_oneof![Just(None), (0u8..4).prop_map(Some)];
    let bools = (any::<bool>(), any::<bool>(), any::<bool>());
    let amount = (share, past_an_order());
    (bools, amount, prop::bool::weighted(0.8), max_flips).prop_map(
        |((buy, out, fok), (share, past), wallet, max_flips)| Ask {
            side: if buy { Side::Buy } else { Side::Sell },
            exact: if out { Exact::Out } else { Exact::In },
            share,
            past,
            fok,
            wallet,
            max_flips: max_flips.filter(|_| wallet),
        },
    )
}

impl Ask {
    fn intent(&self, book: &Book) -> Intent {
        let base = match self.past {
            Some((first, more)) => book.best(self.side == Side::Buy, first) + more,
            None => book.depth(self.side == Side::Buy) / 10_000 * self.share + self.share,
        };
        // About the worked market's price, 2.345 quote a base.
        let quote = base / 1_000 * 2_345 + self.share;
        let amount = match (self.side, self.exact) {
            (Side::Buy, Exact::Out) | (Side::Sell, Exact::In) => Amount::Quantity(u(base)),
            (Side::Buy, Exact::In) | (Side::Sell, Exact::Out) => Amount::QuoteOrderQty(u(quote)),
        };
        let tif = if self.fok || self.exact == Exact::Out {
            TimeInForce::Fok
        } else {
            TimeInForce::Ioc
        };
        let action = Action::Order {
            side: self.side,
            order_type: OrderType::Market,
            time_in_force: Some(tif),
            amount,
        };
        let funding = if self.wallet {
            Funding::Wallet
        } else {
            Funding::BookOnly
        };
        Intent {
            max_flips: self.max_flips,
            ..intent(action, funding)
        }
    }
}

/// Quote wei a gas, from none known to a price at which an order's gas is worth 6,200 whole quote tokens.
fn gas_prices() -> impl Strategy<Value = Option<GasPrice>> {
    let powers = (0u32..12).prop_map(|e| GasPrice::new(u(10u64.pow(e)), u(100_000)));
    prop_oneof![1 => Just(None), 8 => powers]
}

fn context(gas: Option<GasPrice>) -> BuildContext {
    BuildContext {
        // The market's quote token.
        gas: gas.map(|price| (TokenId(2), price)).into_iter().collect(),
        ..ctx()
    }
}

/// The request `intent` quotes, as `GET quote` asks it for `alice()`.
fn request_of(i: &Intent, gas: Option<GasPrice>) -> TakeRequest {
    let Action::Order { side, amount, .. } = i.action else {
        panic!("an order")
    };
    let mut req = TakeRequest::new(i.market, Fixed::of(side, amount), None);
    let row = i.row().unwrap();
    req.fok = matches!(
        row,
        Row::RouterSwap { fok: true, .. } | Row::BookTake { fok: true, .. }
    );
    req.exclude.insert(alice());
    req.gas = gas;
    if matches!(row, Row::RouterSwap { .. }) {
        req.max_flips = i.max_flips.unwrap_or(MAX_FLIPS);
    }
    req
}

/// Runs a build on the view as the chain would and holds it to the bounds: the checks before signing accept it, it does
/// what it was estimated to, and nothing it does is past a bound.
fn hold(
    chain: &Chain,
    i: &Intent,
    bounds: &ConfirmedBounds,
    b: &Build,
) -> Result<(), TestCaseError> {
    let main = UnsignedTx {
        kind: TxKind::Main,
        chain_id: i.chain_id,
        from: i.from,
        to: b.to,
        value: b.value,
        data: encode_call(&b.main).unwrap(),
    };
    let mut facts = facts(chain, i, None, None);
    let key = (i.market, bounds.version.unwrap());
    let v = chain.state.book().version(key).unwrap();
    facts.older = Some(Tag {
        maker_bps: v.maker_bps,
        fee_ppm: v.fee_ppm,
        version: v.version,
    });
    let signed = verify_response(i, bounds, &facts, &[main]);
    prop_assert!(signed.is_ok(), "{signed:?}");

    let estimated = b.estimated.as_ref().unwrap();
    let mut view = Overlay::new(&chain.state);
    let taken = match &b.main {
        Call::Router(call) => {
            let router = RouterContext {
                router: ROUTER,
                book: book(),
                weth: None,
                weth_address: None,
                sender: i.from,
                value: U256::ZERO,
                now: chain.state.book().cursor().time,
            };
            let out = replay(&mut view, call, &router);
            prop_assert!(out.is_ok(), "{out:?}");
            let out = out.unwrap();
            prop_assert!(out.charged <= bounds.max_in.unwrap());
            prop_assert!(out.received >= bounds.min_out.unwrap());
            prop_assert!(out.refunds.is_empty());
            out.takes[0].clone()
        }
        Call::Book(BookCall::Op(MarketOp::Take { k, list, p })) => {
            prop_assert!(estimated.flips.is_empty() && estimated.gas.is_none());
            walk::take(&mut view, *k, p, list).unwrap()
        }
        other @ (Call::Book(_) | Call::Broker(_) | Call::Strategy(_) | Call::Approve { .. }) => {
            panic!("not a take: {other:?}")
        }
    };
    let is_buy = matches!(
        i.action,
        Action::Order {
            side: Side::Buy,
            ..
        }
    );
    let ran = EstimatedTake::of(&view, (i.market, is_buy), &taken, None).unwrap();
    // What the call does on the view, beside the flips and the gas its plan counts.
    let expected = EstimatedTake {
        flips: estimated.flips.clone(),
        gas: estimated.gas,
        ..ran
    };
    prop_assert_eq!(&expected, estimated);
    let limit = bounds.limit_tick.unwrap();
    for fill in &taken.fills {
        let buy = fill.tick >= Tick(ASK);
        let within = if buy {
            fill.tick <= limit
        } else {
            fill.tick >= limit
        };
        prop_assert!(within, "{fill:?}");
    }
    Ok(())
}

/// Spec: BACKEND_API 3.4 (`slippageBps` up to 10,000: `minOut` "0", `limitTick` a sale's lowest maker tick and about
/// twice a buy's average price), 3.5, 3.6 (`enforced`); TRANSACTIONS 1 (a confirmed bound of 0 is given, not missing),
/// 5 (the checks before signing)
#[test]
fn a_slippage_of_everything_passes_the_build_and_the_checks() {
    let chain = worked();
    let view = Overlay::new(&chain.state);
    let twice = crate::protocol::grid::tick_at(469_134, -5).unwrap();
    for (side, amount, limit) in [
        (Side::Buy, Amount::QuoteOrderQty(u(1_111_000)), twice),
        (Side::Sell, Amount::Quantity(u(1_111_000)), Tick(3_600_000)),
    ] {
        for tif in [TimeInForce::Ioc, TimeInForce::Fok] {
            for funding in [Funding::Wallet, Funding::BookOnly] {
                let action = Action::Order {
                    side,
                    order_type: OrderType::Market,
                    time_in_force: Some(tif),
                    amount,
                };
                let i = intent(action, funding);
                let req = request_of(&i, None);
                let quoted = quote(&view, &req).unwrap();
                let wallet = funding == Funding::Wallet;
                let bounds = suggested_bounds(&view, &req, &quoted, 10_000, wallet).unwrap();
                assert_eq!(bounds.limit_tick, Some(limit));
                assert_eq!(bounds.min_out, wallet.then_some(U256::ZERO));
                let built = build(&view, &i, &bounds, &ctx()).unwrap();
                if wallet {
                    assert_eq!(built.enforced.min_out, Some(U256::ZERO));
                }
                hold(&chain, &i, &bounds, &built).unwrap();
                // Without it the wallet's build is refused, naming it.
                let missing = ConfirmedBounds {
                    min_out: None,
                    ..bounds
                };
                let without = build(&view, &i, &missing, &ctx());
                assert_eq!(without.is_err(), wallet, "{without:?}");
            }
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(400))]

    /// Spec: BACKEND_API 3.4 ("Each is wide enough for the take quoted and for the one that price alone picks, so that
    /// the build of the same request at the same view passes them whatever gas costs by then"); TRANSACTIONS 3 ("When
    /// gas moves": saving gas never fails a bound), 5 (the checks before signing)
    #[test]
    fn a_quotes_bounds_pass_its_build_whatever_gas_costs(
        book in books_with_collisions(),
        ask in asks(),
        (quoted_at, built_at) in (gas_prices(), gas_prices()),
        slippage in prop::sample::select(vec![0u32, 1, 30, 50, 500, 10_000]),
    ) {
        let chain = book.chain();
        let view = Overlay::new(&chain.state);
        let i = ask.intent(&book);
        let req = request_of(&i, quoted_at);
        let Ok(quoted) = quote(&view, &req) else {
            return Ok(());
        };
        let bounds = suggested_bounds(&view, &req, &quoted, slippage, ask.wallet).unwrap();
        let built = build(&view, &i, &bounds, &context(built_at));
        prop_assert!(built.is_ok(), "{built:?}\n{bounds:?}\n{quoted:?}");
        hold(&chain, &i, &bounds, &built.unwrap())?;
    }

    /// Spec: TRANSACTIONS 1 (a hard constraint is met only by a bound the chain enforces, or the build is refused, even
    /// when the difference is one unit), 3 ("When gas moves": a bound is refused only when the best prices do not meet
    /// it)
    #[test]
    fn no_build_breaks_a_bound(
        book in books_with_collisions(),
        ask in asks(),
        built_at in gas_prices(),
        tighter in prop::array::uniform4(0u64..40),
    ) {
        let chain = book.chain();
        let view = Overlay::new(&chain.state);
        let i = Intent { funding: Funding::Wallet, ..ask.intent(&book) };
        let req = request_of(&i, None);
        let Ok(quoted) = quote(&view, &req) else {
            return Ok(());
        };
        let loose = suggested_bounds(&view, &req, &quoted, 50, true).unwrap();
        let [limit, max_in, min_out, rounding] = tighter;
        let buy = ask.side == Side::Buy;
        let less = |v: U256, by: u64| v - v * u(by) / u(10_000);
        let round = |v: Option<U256>| v.map(|v| v - v.min(u(rounding)));
        let bounds = ConfirmedBounds {
            limit_tick: loose.limit_tick.map(|t| {
                let by = u32::try_from(limit * limit).unwrap();
                Tick(if buy { t.0 - by } else { t.0 + by })
            }),
            max_in: loose.max_in.map(|v| less(v, max_in)),
            min_out: loose.min_out.map(|v| v + v * u(min_out) / u(10_000)),
            max_extra_out: round(loose.max_extra_out),
            max_unspent: round(loose.max_unspent),
            max_unsold: round(loose.max_unsold),
            ..loose
        };
        let priced = build(&view, &i, &bounds, &context(built_at));
        if let Ok(b) = &priced {
            hold(&chain, &i, &bounds, b)?;
        }
        // Whatever gas costs, a build is made when the take by price alone meets the bounds.
        let within = TakeRequest { limit_tick: bounds.limit_tick, ..req };
        if let Ok(free) = build(&view, &i, &bounds, &context(None))
            && let Ok(by_price) = quote_by_price(&view, &within, bounds.version.unwrap())
            && free.estimated == by_price.estimated(&view, i.market, i.funding == Funding::Wallet).ok()
        {
            prop_assert!(priced.is_ok(), "{priced:?}");
        }
    }
}
