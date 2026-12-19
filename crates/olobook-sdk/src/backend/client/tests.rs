//! Build request bodies (BACKEND_API 1.1, 3.1, 3.6).

use alloy_primitives::{U256, address};
use olobook_core::protocol::ids::{MarketId, Pos, Slot, Tick, VersionNo};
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
            "sdkVersion": SDK_VERSION,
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

/// Spec: BACKEND_API 3.6 (a claim names a batch slot as `kind` `"slot"` with `version` and `slot`, no index);
/// TRANSACTIONS 3 ("A batch claim names its slot")
#[test]
fn a_batch_claims_body_names_its_slot() {
    let order = OrderRef::Slot {
        version: VersionNo(2),
        slot: Slot(7),
    };
    let mut claim = intent(Action::Claim { order }, Funding::Wallet);
    claim.release = Some(Release::Wallet);
    let (endpoint, body) = build_request(&claim, &ConfirmedBounds::default());
    assert_eq!(endpoint, "order/claim/build");
    assert_eq!(
        (&body["kind"], &body["version"], &body["slot"]),
        (&json!("slot"), &json!(2), &json!(7))
    );
    assert!(body.get("index").is_none(), "{body}");
}

/// Spec: BACKEND_API 3.6 (every body carries every bound of 3.5 the user confirmed, `limitTick`, `maxIn`, `minOut`,
/// `maxExtraOut`, `maxUnspent`, `maxUnsold` and `deadline`, which the build holds or refuses: an amend's, a cancel's and
/// a claim's `version` is the order's), 1.1 (a body without a bound the user did not give is as before); TRANSACTIONS 1
/// (a bound a request does not read is refused, never dropped)
#[test]
fn every_body_names_the_bounds_the_user_confirmed() {
    let order = OrderRef::Pool {
        version: VersionNo(1),
        pos: Pos(9),
    };
    let token = address!("00000000000000000000000000000000000000bb");
    let amount = U256::from(1_000u64);
    let actions = [
        Action::Amend {
            order,
            new_tick: Tick(4_200),
            new_quantity: amount,
        },
        Action::Cancel { order },
        Action::Claim { order },
        Action::Ladder {
            slot: olobook_core::protocol::ids::Slot(3),
            orders: [None; 4],
            mask: None,
        },
        Action::Deposit { token, amount },
        Action::Withdraw { token, amount },
    ];
    let given = ConfirmedBounds {
        limit_tick: Some(Tick(4_100)),
        version: Some(VersionNo(7)),
        max_in: Some(U256::from(5u64)),
        min_out: Some(U256::from(6u64)),
        max_extra_out: Some(U256::from(7u64)),
        max_unspent: Some(U256::from(8u64)),
        max_unsold: Some(U256::from(9u64)),
        deadline: Some(1_100),
    };
    for action in actions {
        let i = intent(action, Funding::Wallet);
        let (_, body) = build_request(&i, &given);
        for (name, value) in [
            ("limitTick", json!(4_100)),
            ("maxIn", json!("5")),
            ("minOut", json!("6")),
            ("maxExtraOut", json!("7")),
            ("maxUnspent", json!("8")),
            ("maxUnsold", json!("9")),
            ("deadline", json!(1_100)),
        ] {
            assert_eq!(body[name], value, "{action:?} {name}");
        }
        // The confirmed version is a take's: these bodies' `version`, where they have one, is the order's.
        assert_ne!(body.get("version"), Some(&json!(7)), "{action:?}");
        let (_, plain) = build_request(&i, &ConfirmedBounds::default());
        for name in [
            "limitTick",
            "minOut",
            "maxExtraOut",
            "maxUnspent",
            "maxUnsold",
            "deadline",
        ] {
            assert_eq!(plain.get(name), None, "{action:?} {name}");
        }
    }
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
            "sdkVersion": SDK_VERSION,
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
            "sdkVersion": SDK_VERSION,
        })
    );
}

/// Spec: BACKEND_API 3.6 (a build answers `view`, `transactions`, `enforced`, `estimated`, `simulation`,
/// `simulationSkipped`, `intent` and `missing`, `[]` for a build; a take without its confirmed bounds is a preview,
/// `missing` every bound it lacks and every other field but `view` and `intent` null; `simulationSkipped` is
/// `needs_approval` while an approval is outstanding), 1.1 (an answer of a backend that predates a field has none)
#[test]
fn a_preview_and_a_build_awaiting_its_approval_read() {
    let view =
        json!({ "generation": 1, "block": 587, "hash": format!("0x{:064x}", 0x24b), "time": 0 });
    let preview = json!({
        "view": view, "transactions": null, "enforced": null, "estimated": null, "simulation": null,
        "simulationSkipped": null, "intent": {}, "missing": ["limitTick", "maxExtraOut", "version"],
    });
    let read = BuildResponse::read(&preview).unwrap();
    assert_eq!(read.missing, ["limitTick", "maxExtraOut", "version"]);
    assert_eq!(
        (
            read.view.block,
            read.transactions,
            read.enforced,
            read.estimated
        ),
        (587, None, None, None)
    );
    assert_eq!((read.simulation, read.simulation_skipped), (None, None));
    let approve = json!({
        "kind": "approve", "chainId": 1, "from": format!("0x{:040x}", 0xaa), "to": format!("0x{:040x}", 0xbb),
        "value": "0", "data": "0x095ea7b3",
    });
    let awaiting = json!({
        "view": view, "transactions": [approve, { "kind": "main", "chainId": 1, "from": format!("0x{:040x}", 0xaa),
        "to": format!("0x{:040x}", 0xcc), "value": "0", "data": "0x" }],
        "enforced": { "limitTick": 4_210, "maxIn": "128", "minOut": null, "deadline": null },
        "estimated": { "fills": [], "base": null, "quote": null, "fee": null, "averagePrice": null, "crosses": false,
                       "expectedVersion": 2, "expectedPosition": 17 },
        "simulation": null, "simulationSkipped": "needs_approval", "intent": {}, "missing": [],
    });
    let read = BuildResponse::read(&awaiting).unwrap();
    let kinds: Vec<TxKind> = read.transactions.unwrap().iter().map(|t| t.kind).collect();
    assert_eq!(kinds, [TxKind::Approve, TxKind::Main]);
    assert_eq!(read.enforced.unwrap().limit_tick, Some(Tick(4_210)));
    assert_eq!(read.estimated.unwrap().crosses, Some(false));
    assert_eq!(read.simulation, None);
    assert_eq!(read.simulation_skipped.as_deref(), Some("needs_approval"));
    assert!(read.missing.is_empty());
    let mut older = awaiting.clone();
    older.as_object_mut().unwrap().remove("missing");
    assert!(BuildResponse::read(&older).unwrap().missing.is_empty());
    let mut not_names = preview.clone();
    not_names["missing"] = json!([1]);
    assert_eq!(
        BuildResponse::read(&not_names).unwrap_err().field,
        "missing"
    );
    let mut without = preview.clone();
    without.as_object_mut().unwrap().remove("simulationSkipped");
    assert_eq!(
        BuildResponse::read(&without).unwrap_err().field,
        "simulationSkipped"
    );
}
