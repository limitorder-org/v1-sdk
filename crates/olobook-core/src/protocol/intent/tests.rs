//! BACKEND_API 3.1's table of legal requests, row by row, and each refused combination.

use alloy_primitives::address;

use super::*;

use Amount::{Quantity, QuoteOrderQty};
use Funding::{BookOnly, BookThenWallet, Wallet};
use OrderType::{Limit, LimitMaker, Market};
use Side::{Buy, Sell};
use TimeInForce::{Fok, Gtc, Ioc};

const X: U256 = U256::from_limbs([1_000_000, 0, 0, 0]);

fn order(
    side: Side,
    kind: OrderType,
    tif: Option<TimeInForce>,
    amount: Amount,
    funding: Funding,
) -> Intent {
    Intent {
        chain_id: 1,
        from: address!("00000000000000000000000000000000000000aa"),
        market: MarketId(1),
        action: Action::Order {
            side,
            order_type: kind,
            time_in_force: tif,
            amount,
        },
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

fn row(
    side: Side,
    kind: OrderType,
    tif: Option<TimeInForce>,
    amount: Amount,
    funding: Funding,
) -> Result<Row, Illegal> {
    order(side, kind, tif, amount, funding).row()
}

fn swap(exact: Exact, fok: bool) -> Result<Row, Illegal> {
    Ok(Row::RouterSwap { exact, fok })
}

fn take(exact: Exact, fok: bool) -> Result<Row, Illegal> {
    Ok(Row::BookTake { exact, fok })
}

/// Spec: BACKEND_API 3.1 (MARKET or LIMIT with IOC or FOK: router swap for funding = wallet, book take otherwise;
/// MARKET without timeInForce is IOC exact in, FOK exact out); 3.2 (exact in: buy quoteOrderQty, sell quantity; exact
/// out: buy quantity, sell quoteOrderQty)
#[test]
fn every_take_row() {
    assert_eq!(
        row(Buy, Market, None, Quantity(X), Wallet),
        swap(Exact::Out, true)
    );
    assert_eq!(
        row(Buy, Market, None, QuoteOrderQty(X), Wallet),
        swap(Exact::In, false)
    );
    assert_eq!(
        row(Sell, Market, None, Quantity(X), BookOnly),
        take(Exact::In, false)
    );
    assert_eq!(
        row(Sell, Market, None, QuoteOrderQty(X), BookOnly),
        take(Exact::Out, true)
    );
    assert_eq!(
        row(Sell, Limit, Some(Fok), QuoteOrderQty(X), BookThenWallet),
        take(Exact::Out, true)
    );
    assert_eq!(
        row(Sell, Limit, Some(Ioc), Quantity(X), Wallet),
        swap(Exact::In, false)
    );
    assert_eq!(
        row(Buy, Limit, Some(Fok), QuoteOrderQty(X), Wallet),
        swap(Exact::In, true)
    );
}

/// Spec: BACKEND_API 3.1 (LIMIT GTC: place or takeThenRest; LIMIT_MAKER, GTC only: place)
#[test]
fn every_resting_row() {
    assert_eq!(
        row(Buy, Limit, Some(Gtc), Quantity(X), Wallet),
        Ok(Row::LimitGtc)
    );
    assert_eq!(
        row(Sell, Limit, Some(Gtc), Quantity(X), BookOnly),
        Ok(Row::LimitGtc)
    );
    assert_eq!(
        row(Buy, LimitMaker, None, Quantity(X), BookOnly),
        Ok(Row::LimitMaker)
    );
    assert_eq!(
        row(Sell, LimitMaker, Some(Gtc), Quantity(X), Wallet),
        Ok(Row::LimitMaker)
    );
}

/// Spec: BACKEND_API 3.1 (refused: MARKET with GTC; LIMIT_MAKER with IOC or FOK; an exact-out take with IOC; LIMIT GTC
/// or LIMIT_MAKER with quoteOrderQty)
#[test]
fn every_refused_order() {
    let tif = Err(Illegal {
        parameter: "timeInForce",
    });
    assert_eq!(row(Buy, Market, Some(Gtc), Quantity(X), Wallet), tif);
    assert_eq!(row(Buy, LimitMaker, Some(Ioc), Quantity(X), Wallet), tif);
    assert_eq!(row(Buy, LimitMaker, Some(Fok), Quantity(X), Wallet), tif);
    assert_eq!(row(Buy, Limit, Some(Ioc), Quantity(X), Wallet), tif);
    assert_eq!(
        row(Sell, Market, Some(Ioc), QuoteOrderQty(X), BookOnly),
        tif
    );
    assert_eq!(row(Buy, Limit, None, Quantity(X), Wallet), tif);
    let quote = Err(Illegal {
        parameter: "quoteOrderQty",
    });
    assert_eq!(row(Buy, Limit, Some(Gtc), QuoteOrderQty(X), Wallet), quote);
    assert_eq!(row(Sell, LimitMaker, None, QuoteOrderQty(X), Wallet), quote);
}

/// Spec: BACKEND_API 3.1 (refused: funding = wallet with a clone, since the clone rejects WALLET); TRANSACTIONS 2
/// (through a Broker clone: book_only is no flag, book_then_wallet is AUTO)
#[test]
fn a_clone_takes_no_wallet_funding() {
    let clone = address!("00000000000000000000000000000000000000cc");
    let through = Intent {
        via: Some(clone),
        ..order(Buy, Limit, Some(Gtc), Quantity(X), Wallet)
    };
    assert_eq!(
        through.row(),
        Err(Illegal {
            parameter: "funding"
        })
    );
    let pool = OrderRef::Pool {
        version: VersionNo(1),
        pos: Pos(3),
    };
    let amend = Intent {
        action: Action::Amend {
            order: pool,
            new_tick: Tick(1),
            new_quantity: X,
        },
        ..through
    };
    assert_eq!(
        amend.row(),
        Err(Illegal {
            parameter: "funding"
        })
    );
    // A cancel through a clone reads no funding.
    let cancel = Intent {
        action: Action::Cancel { order: pool },
        ..through
    };
    assert_eq!(cancel.row(), Ok(Row::Settle));
    let ok = Intent {
        funding: BookThenWallet,
        ..through
    };
    assert_eq!(ok.row(), Ok(Row::LimitGtc));
}
