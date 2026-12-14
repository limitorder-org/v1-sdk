//! `GET quote`'s parameters (BACKEND_API 3.2, 3.4) and the makers a thin quote can leave out (TRANSACTIONS 3, "Own
//! orders").

use alloy_primitives::{Address, U256};

use super::*;

/// Spec: BACKEND_API 3.4 (parameters: market, `side`, `quantity` or `quoteOrderQty`, `timeInForce`, `funding`,
/// `slippageBps`); BACKEND_API 3.2 (a buy of base is exact out on `quantity`, a sell for quote exact out on
/// `quoteOrderQty`)
#[test]
fn a_quote_names_the_request_as_the_api_does() {
    let q = quote_query(
        MarketId(3),
        Fixed::BaseOut(U256::from(1_500u64)),
        true,
        Funding::BookThenWallet,
        Some(50),
        None,
    );
    let want: Vec<(&str, String)> = vec![
        ("marketId", "3".into()),
        ("side", "BUY".into()),
        ("quantity", "1500".into()),
        ("timeInForce", "FOK".into()),
        ("funding", "book_then_wallet".into()),
        ("slippageBps", "50".into()),
    ];
    assert_eq!(q, want);
    let sell = quote_query(
        MarketId(3),
        Fixed::QuoteOut(U256::from(7u64)),
        false,
        Funding::Wallet,
        None,
        None,
    );
    assert_eq!(
        sell,
        vec![
            ("marketId", "3".to_owned()),
            ("side", "SELL".to_owned()),
            ("quoteOrderQty", "7".to_owned()),
            ("timeInForce", "IOC".to_owned()),
            ("funding", "wallet".to_owned()),
        ]
    );
}

/// Spec: BACKEND_API 3.4 (`from`, and `via` a clone of `from`, only with `from`; addresses lowercase, 1.2);
/// TRANSACTIONS 3 ("Own orders": the request's maker is the wallet, or the clone it goes `via`)
#[test]
fn a_makers_quote_names_its_wallet_and_the_clone_it_goes_via() {
    let (wallet, clone) = (Address::repeat_byte(0xab), Address::repeat_byte(0xcd));
    let sell = Fixed::BaseIn(U256::from(9u64));
    let query = |via| {
        let maker = Some(QuoteMaker { from: wallet, via });
        quote_query(MarketId(2), sell, false, Funding::Wallet, None, maker)
    };
    let mut want: Vec<(&str, String)> = vec![
        ("marketId", "2".into()),
        ("side", "SELL".into()),
        ("quantity", "9".into()),
        ("timeInForce", "IOC".into()),
        ("funding", "wallet".into()),
        ("from", format!("0x{}", "ab".repeat(20))),
    ];
    assert_eq!(query(None), want);
    want.push(("via", format!("0x{}", "cd".repeat(20))));
    assert_eq!(query(Some(clone)), want);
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
