//! Build request bodies (BACKEND_API 1.1, 3.1, 3.6).

use alloy_primitives::{U256, address};
use olobook_core::protocol::ids::{MarketId, Pos, Tick, VersionNo};
use olobook_core::protocol::intent::{Funding, Release};
use serde_json::json;

use super::*;

fn intent(action: Action, funding: Funding) -> Intent {
    Intent {
        chain_id: 1,
        from: address!("00000000000000000000000000000000000000aa"),
        market: MarketId(4),
        action,
        funding,
        via: None,
        release: None,
        approval: ApprovalMode::Exact,
        native_in: false,
        unwrap_out: false,
    }
}

/// Spec: BACKEND_API 3.6 (`POST order/build`: `from`, market, `side`, `type`, `timeInForce`, the amount, `limitTick`,
/// `version`, `maxIn`, `minOut`, `maxExtraOut`, `maxUnspent` or `maxUnsold`, `funding`, `deadline`, `via`, `approval`;
/// `nativeIn` and `unwrapOut`, false by default); BACKEND_API 1.1 (every build body carries `sdkVersion`, the SDK's
/// version); BACKEND_API 1.2 (amounts as decimal strings)
#[test]
fn an_order_body_names_every_confirmed_bound() {
    let action = Action::Order {
        side: Side::Sell,
        order_type: OrderType::Market,
        time_in_force: Some(TimeInForce::Ioc),
        amount: Amount::Quantity(U256::from(5_000u64)),
    };
    let bounds = ConfirmedBounds {
        limit_tick: Some(Tick(4_200)),
        version: Some(VersionNo(2)),
        max_in: Some(U256::from(5_000u64)),
        min_out: Some(U256::from(7u64)),
        max_unsold: Some(U256::from(3u64)),
        deadline: Some(1_700_000_000),
        ..ConfirmedBounds::default()
    };
    let (endpoint, body) = build_request(&intent(action, Funding::Wallet), &bounds);
    assert_eq!(endpoint, "order/build");
    assert_eq!(
        body,
        json!({
            "from": "0x00000000000000000000000000000000000000aa",
            "marketId": 4,
            "side": "SELL",
            "type": "MARKET",
            "timeInForce": "IOC",
            "quantity": "5000",
            "limitTick": 4200,
            "version": 2,
            "maxIn": "5000",
            "minOut": "7",
            "maxExtraOut": null,
            "maxUnspent": null,
            "maxUnsold": "3",
            "funding": "wallet",
            "deadline": 1_700_000_000u64,
            "via": null,
            "approval": "exact",
            "nativeIn": false,
            "unwrapOut": false,
            "sdkVersion": "0.2.0",
        })
    );
}

/// Spec: BACKEND_API 3.6 (`POST order/cancel/build`: `from`, the order, `release`, `book` or `wallet` for a wallet,
/// `Internal` or `OwnerWallet` for a clone)
#[test]
fn a_cancel_body_names_its_release() {
    let order = OrderRef::Pool {
        version: VersionNo(1),
        pos: Pos(9),
    };
    let mut cancel = intent(Action::Cancel { order }, Funding::Wallet);
    cancel.release = Some(Release::Wallet);
    let (endpoint, body) = build_request(&cancel, &ConfirmedBounds::default());
    assert_eq!(endpoint, "order/cancel/build");
    assert_eq!(body["release"], json!("wallet"));
    cancel.via = Some(address!("00000000000000000000000000000000000000cc"));
    cancel.release = Some(Release::Book);
    let (_, body) = build_request(&cancel, &ConfirmedBounds::default());
    assert_eq!(body["release"], json!("Internal"));
    cancel.release = Some(Release::Wallet);
    let (_, body) = build_request(&cancel, &ConfirmedBounds::default());
    assert_eq!(body["release"], json!("OwnerWallet"));
}

/// Spec: TRANSACTIONS 2 (native ETH in: msg.value = amountIn; WETH out unwrapped on request), 5 (checks 3 and 7: the
/// value and the unwrap bit as the user asked); BACKEND_API 3.6 (`nativeIn`, `unwrapOut` on a router swap's build)
#[test]
fn a_router_swaps_body_names_native_in_and_unwrap_out() {
    let action = Action::Order {
        side: Side::Buy,
        order_type: OrderType::Market,
        time_in_force: None,
        amount: Amount::Quantity(U256::from(5_000u64)),
    };
    let swap = Intent {
        native_in: true,
        unwrap_out: true,
        ..intent(action, Funding::Wallet)
    };
    let (endpoint, body) = build_request(&swap, &ConfirmedBounds::default());
    assert_eq!(endpoint, "order/build");
    assert_eq!(
        (body["nativeIn"].clone(), body["unwrapOut"].clone()),
        (json!(true), json!(true))
    );
    let only_native = Intent {
        unwrap_out: false,
        ..swap
    };
    let (_, body) = build_request(&only_native, &ConfirmedBounds::default());
    assert_eq!(
        (body["nativeIn"].clone(), body["unwrapOut"].clone()),
        (json!(true), json!(false))
    );
}

/// Spec: BACKEND_API 3.6 (`nativeIn` and `unwrapOut` only on the router rows, a wallet's take: no other build body
/// carries them); BACKEND_API 3.1 (the rows: a take with book_only or book_then_wallet funding is
/// the book's take, a LIMIT GTC the book's place or takeThenRest)
#[test]
fn only_a_router_swaps_body_names_native_in_and_unwrap_out() {
    // A sell of `quantity` is exact in (IOC or FOK); a buy of it exact out (FOK only, BACKEND_API 3.1).
    let take = |side, time_in_force| Action::Order {
        side,
        order_type: OrderType::Limit,
        time_in_force: Some(time_in_force),
        amount: Amount::Quantity(U256::from(5_000u64)),
    };
    let bounds = ConfirmedBounds::default();
    let names = |intent: &Intent| {
        let (_, body) = build_request(intent, &bounds);
        (
            body.get("nativeIn").is_some(),
            body.get("unwrapOut").is_some(),
        )
    };
    let sell = |tif| take(Side::Sell, tif);
    let buy = |tif| take(Side::Buy, tif);
    let routed = (true, true);
    let none = (false, false);
    assert_eq!(
        names(&intent(sell(TimeInForce::Ioc), Funding::Wallet)),
        routed
    );
    assert_eq!(
        names(&intent(buy(TimeInForce::Fok), Funding::Wallet)),
        routed
    );
    assert_eq!(
        names(&intent(sell(TimeInForce::Ioc), Funding::BookOnly)),
        none
    );
    assert_eq!(
        names(&intent(buy(TimeInForce::Fok), Funding::BookThenWallet)),
        none
    );
    assert_eq!(names(&intent(buy(TimeInForce::Gtc), Funding::Wallet)), none);
    let order = OrderRef::Pool {
        version: VersionNo(1),
        pos: Pos(9),
    };
    assert_eq!(
        names(&intent(Action::Cancel { order }, Funding::Wallet)),
        (false, false)
    );
}

/// Spec: BACKEND_API 3.6 (`POST account/deposit/build`: `from`, `token`, `amount`, `via`,
/// `approval`; `POST account/withdraw/build`: `from`, `token`, `amount`, `via`; neither a market; `sdkVersion` as every
/// build), 1.2 (amounts as decimal strings, addresses lowercase)
#[test]
fn a_deposits_and_a_withdrawals_bodies() {
    let token = address!("00000000000000000000000000000000000000bb");
    let clone = address!("00000000000000000000000000000000000000cc");
    let amount = U256::from(1_000u64);
    let deposit = Intent {
        via: Some(clone),
        approval: ApprovalMode::Unlimited,
        ..intent(Action::Deposit { token, amount }, Funding::Wallet)
    };
    let (endpoint, body) = build_request(&deposit, &ConfirmedBounds::default());
    assert_eq!(endpoint, "account/deposit/build");
    assert_eq!(
        body,
        json!({
            "from": "0x00000000000000000000000000000000000000aa",
            "token": "0x00000000000000000000000000000000000000bb",
            "amount": "1000",
            "via": "0x00000000000000000000000000000000000000cc",
            "approval": "unlimited",
            "sdkVersion": "0.2.0",
        })
    );
    let withdraw = intent(Action::Withdraw { token, amount }, Funding::Wallet);
    let (endpoint, body) = build_request(&withdraw, &ConfirmedBounds::default());
    assert_eq!(endpoint, "account/withdraw/build");
    assert_eq!(
        body,
        json!({
            "from": "0x00000000000000000000000000000000000000aa",
            "token": "0x00000000000000000000000000000000000000bb",
            "amount": "1000",
            "via": null,
            "sdkVersion": "0.2.0",
        })
    );
}
