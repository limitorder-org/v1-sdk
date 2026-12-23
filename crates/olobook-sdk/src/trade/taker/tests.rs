//! What a backend is asked for a take, the intent made of the same request, and the makers a thin quote can leave out
//! (BACKEND_API 3.2-3.4; TRANSACTIONS 3, "Own orders").

use alloy_primitives::{Address, U256};
use olobook_core::protocol::ids::MarketId;

use super::*;

/// Spec: BACKEND_API 3.2 (a buy of base is exact out on `quantity`, a sell for quote exact out on `quoteOrderQty`, a
/// buy for quote exact in on `quoteOrderQty`, a sale of base exact in on `quantity`), 3.4 (`FOK` for an exact output,
/// `IOC` or `FOK` for an exact input; `from`, and `via` a clone of it: the maker whose orders the quote leaves out, as
/// its build does), 3.3 (`maxFlips` is read with `funding` `wallet` alone, and a build is given its quote's), 3.1 (a
/// clone takes no funding from the wallet)
#[test]
fn a_query_and_an_intent_ask_the_same_of_a_request() {
    let x = U256::from(1_500u64);
    let cases = [
        (
            Fixed::BaseOut(x),
            Side::Buy,
            Amount::Quantity(x),
            TimeInForce::Fok,
        ),
        (
            Fixed::QuoteOut(x),
            Side::Sell,
            Amount::QuoteOrderQty(x),
            TimeInForce::Fok,
        ),
        (
            Fixed::QuoteIn(x),
            Side::Buy,
            Amount::QuoteOrderQty(x),
            TimeInForce::Ioc,
        ),
        (
            Fixed::BaseIn(x),
            Side::Sell,
            Amount::Quantity(x),
            TimeInForce::Ioc,
        ),
    ];
    let from = Address::repeat_byte(0xab);
    let clone = Some(Address::repeat_byte(0xcd));
    for (fixed, side, amount, tif) in cases {
        let mut req = TakeRequest::new(MarketId(3), fixed, None);
        for (funding, via, flips, named) in [
            (Funding::Wallet, None, 0, Some(0)),
            (Funding::Wallet, None, 5, Some(5)),
            (Funding::BookThenWallet, clone, 5, None),
            (Funding::BookOnly, None, 0, None),
        ] {
            let maker = QuoteMaker { from, via };
            req.max_flips = flips;
            let asked = query(&req, Some(maker), funding, Some(50));
            let want = QuoteQuery {
                time_in_force: Some(tif),
                funding,
                slippage_bps: Some(50),
                max_flips: named,
                maker: Some(maker),
                ..QuoteQuery::new(MarketId(3), side, amount)
            };
            assert_eq!(asked, want);
            for order_type in [OrderType::Market, OrderType::Limit] {
                let intent = intent_of(1, maker, &req, funding, order_type);
                let order = Action::Order {
                    side,
                    order_type,
                    time_in_force: Some(tif),
                    amount,
                };
                assert_eq!((intent.from, intent.via), (from, via));
                assert_eq!((intent.market, intent.action), (MarketId(3), order));
                assert_eq!((intent.funding, intent.max_flips), (funding, named));
            }
        }
        // An exact input sent whole or not at all.
        req.fok = true;
        assert_eq!(
            query(&req, None, Funding::Wallet, None).time_in_force,
            Some(TimeInForce::Fok)
        );
    }
}

/// Spec: BACKEND_API 3.4 (a quote with `from` leaves out the orders of the request's maker, the wallet or the clone it
/// goes `via`, and no other's); TRANSACTIONS 3 ("Own orders": the wallet's other clones are other makers)
#[test]
fn a_thin_quote_can_leave_out_the_requests_maker_alone() {
    let wallet = Address::repeat_byte(1);
    let clone = Address::repeat_byte(2);
    let other = Address::repeat_byte(3);
    let set = |a: &[Address]| a.iter().copied().collect::<BTreeSet<Address>>();
    let direct = Some(QuoteMaker {
        from: wallet,
        via: None,
    });
    let through = Some(QuoteMaker {
        from: wallet,
        via: Some(clone),
    });
    // Exactly the request's maker: nothing the backend cannot leave out.
    assert!(unsent(&set(&[wallet]), direct).is_empty());
    assert!(unsent(&set(&[clone]), through).is_empty());
    // Through the clone, the wallet is another maker; without a maker, every excluded one is unsent.
    assert_eq!(unsent(&set(&[wallet, clone]), through), set(&[wallet]));
    assert_eq!(unsent(&set(&[clone, other]), direct), set(&[clone, other]));
    assert_eq!(unsent(&set(&[wallet]), None), set(&[wallet]));
}
