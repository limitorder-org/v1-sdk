//! What a quote and a build ask (BACKEND_API 1.1, 1.2, 3.1, 3.4, 3.6), and a refused build's error (1.5).

use alloy_primitives::{Address, U256, address};
use olobook_core::protocol::ids::{MarketId, Pos, Slot, Tick, VersionNo};
use olobook_core::protocol::intent::{
    Action, Amount, ApprovalMode, ConfirmedBounds, Funding, Intent, LadderOrder, OrderRef,
    OrderType, Release, Side, TimeInForce,
};
use serde_json::{Value, json};

use super::request::quote_query;
use super::*;
use crate::backend::types::{QuoteMaker, QuoteQuery};

const FROM: &str = "0x00000000000000000000000000000000000000aa";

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
        native_out: false,
        recipient: None,
        max_flips: None,
    }
}

fn unbounded(intent: &Intent) -> (&'static str, Value) {
    build_request(intent, &ConfirmedBounds::default())
}

/// Spec: BACKEND_API 3.4 (`GET quote`'s parameters: the market, `side`, `quantity` or `quoteOrderQty`, `timeInForce`,
/// `funding`, `slippageBps`, `maxFlips`, `from` and `via`, `via` only with `from`; each but the market, the side and
/// the amount has a default), 1.2 (amounts as decimal strings, addresses lowercase)
#[test]
fn a_quote_names_the_request_as_the_api_does() {
    let quantity = Amount::Quantity(U256::from(1_500u64));
    let mut query = QuoteQuery::new(MarketId(3), Side::Buy, quantity);
    let mut plain: Vec<(&str, String)> = vec![
        ("marketId", "3".into()),
        ("side", "BUY".into()),
        ("quantity", "1500".into()),
        ("funding", "wallet".into()),
    ];
    assert_eq!(quote_query(&query), plain);
    let (from, via) = (Address::repeat_byte(0xab), Address::repeat_byte(0xcd));
    query.time_in_force = Some(TimeInForce::Fok);
    query.slippage_bps = Some(0);
    query.max_flips = Some(0);
    query.maker = Some(QuoteMaker { from, via: None });
    plain.extend([
        ("timeInForce", "FOK".into()),
        ("slippageBps", "0".into()),
        ("maxFlips", "0".into()),
        ("from", format!("0x{}", "ab".repeat(20))),
    ]);
    assert_eq!(quote_query(&query), plain);
    query.maker = Some(QuoteMaker {
        from,
        via: Some(via),
    });
    plain.push(("via", format!("0x{}", "cd".repeat(20))));
    assert_eq!(quote_query(&query), plain);
    let mut sale = QuoteQuery::new(
        MarketId(3),
        Side::Sell,
        Amount::QuoteOrderQty(U256::from(7u8)),
    );
    sale.funding = Funding::BookThenWallet;
    let sale = quote_query(&sale);
    assert!(sale.contains(&("side", "SELL".into())), "{sale:?}");
    assert!(sale.contains(&("quoteOrderQty", "7".into())), "{sale:?}");
    assert!(
        sale.contains(&("funding", "book_then_wallet".into())),
        "{sale:?}"
    );
}

/// Spec: BACKEND_API 3.6 (`POST order/build`: `from`, the market, `side`, `type`, `timeInForce`, the amount,
/// `limitTick`, `version`, `maxIn`, `minOut`, `maxExtraOut`, `maxUnspent` or `maxUnsold`, `funding`, `deadline`, `via`,
/// `approval`, and on the router rows `recipient`, `maxFlips`, `nativeIn` and `nativeOut`), 1.1 (every build body
/// carries `sdkVersion`, the SDK's version), 1.2 (amounts as decimal strings)
#[test]
fn an_order_body_names_every_confirmed_bound_and_what_the_user_named() {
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
    let plain = intent(action, Funding::Wallet);
    let (endpoint, body) = build_request(&plain, &bounds);
    assert_eq!(endpoint, "order/build");
    let mut want = json!({
        "from": FROM, "marketId": 4, "side": "SELL", "type": "MARKET", "timeInForce": "IOC", "quantity": "5000",
        "limitTick": 4200, "version": 2, "maxIn": "5000", "minOut": "7", "maxUnsold": "3", "funding": "wallet",
        "deadline": 1_700_000_000u64, "approval": "exact", "sdkVersion": SDK_VERSION,
    });
    assert_eq!(body, want);
    let named = Intent {
        recipient: Some(Address::repeat_byte(0xef)),
        max_flips: Some(0),
        native_in: true,
        native_out: true,
        approval: ApprovalMode::Unlimited,
        ..plain
    };
    want["recipient"] = json!(format!("0x{}", "ef".repeat(20)));
    want["maxFlips"] = json!(0);
    want["nativeIn"] = json!(true);
    want["nativeOut"] = json!(true);
    want["approval"] = json!("unlimited");
    assert_eq!(build_request(&named, &bounds).1, want);
}

/// Spec: BACKEND_API 3.6's example (a cancel of a sub-order, paid to the wallet: `from`, `marketId`, `order` with its
/// `kind`, `version`, `slot` and `index`, `release`), 1.1 (`sdkVersion`)
#[test]
fn a_cancels_body_is_the_documents_example() {
    let mut cancel = intent(
        Action::Cancel {
            order: OrderRef::Batch {
                version: VersionNo(1),
                slot: Slot(4),
                index: 2,
            },
        },
        Funding::Wallet,
    );
    cancel.from = address!("1111111111111111111111111111111111111111");
    cancel.market = MarketId(9);
    cancel.release = Some(Release::Wallet);
    let (endpoint, body) = unbounded(&cancel);
    assert_eq!(endpoint, "order/cancel/build");
    let mut want = json!({
        "from": "0x1111111111111111111111111111111111111111",
        "marketId": 9,
        "order": { "kind": "batch", "version": 1, "slot": 4, "index": 2 },
        "release": "wallet"
    });
    want["sdkVersion"] = json!(SDK_VERSION);
    assert_eq!(body, want);
    // The same two words through a clone, whose account `book` is.
    cancel.via = Some(address!("00000000000000000000000000000000000000cc"));
    want["via"] = json!("0x00000000000000000000000000000000000000cc");
    for (release, word) in [(Release::Wallet, "wallet"), (Release::Book, "book")] {
        cancel.release = Some(release);
        want["release"] = json!(word);
        assert_eq!(unbounded(&cancel).1, want);
    }
}

/// Spec: BACKEND_API 1.2 ("An order's name": a pool order's `version` and `pos`; a slot's `version` and `slot`), 3.6
/// (an amend's new `tick` and `quantity`, `funding`; a claim has no `funding`); TRANSACTIONS 3 ("A batch claim names
/// its slot")
#[test]
fn an_amend_and_a_claim_name_their_order() {
    let pool = OrderRef::Pool {
        version: VersionNo(1),
        pos: Pos(9),
    };
    let amend = Action::Amend {
        order: pool,
        new_tick: Tick(4_200),
        new_quantity: U256::from(77u8),
    };
    let (endpoint, body) = unbounded(&intent(amend, Funding::BookOnly));
    assert_eq!(endpoint, "order/amend/build");
    assert_eq!(
        body,
        json!({
            "from": FROM, "marketId": 4, "order": { "kind": "pool", "version": 1, "pos": 9 }, "tick": 4200,
            "quantity": "77", "funding": "book_only", "sdkVersion": SDK_VERSION,
        })
    );
    let slot = OrderRef::Slot {
        version: VersionNo(2),
        slot: Slot(7),
    };
    let (endpoint, body) = unbounded(&intent(Action::Claim { order: slot }, Funding::Wallet));
    assert_eq!(endpoint, "order/claim/build");
    assert_eq!(
        body,
        json!({ "from": FROM, "marketId": 4, "order": { "kind": "slot", "version": 2, "slot": 7 },
                "sdkVersion": SDK_VERSION })
    );
}

/// Spec: BACKEND_API 3.6 (`POST ladder/build`: `slot`, `orders`, four entries by index, each `{ side, tick, quantity }`
/// or null, `mask`, `funding`)
#[test]
fn a_ladders_body_names_its_four_indices() {
    let ask = LadderOrder {
        is_bid: false,
        tick: Tick(4_300),
        amount: U256::from(12u8),
    };
    let ladder = Action::Ladder {
        slot: Slot(3),
        orders: [None, Some(ask), None, None],
        mask: Some(2),
    };
    let (endpoint, body) = unbounded(&intent(ladder, Funding::BookThenWallet));
    assert_eq!(endpoint, "ladder/build");
    assert_eq!(
        body,
        json!({
            "from": FROM, "marketId": 4, "slot": 3, "mask": 2, "funding": "book_then_wallet",
            "orders": [null, { "side": "SELL", "tick": 4300, "quantity": "12" }, null, null],
            "sdkVersion": SDK_VERSION,
        })
    );
}

/// Every action but an order's.
fn other_actions() -> [Action; 6] {
    let order = OrderRef::Pool {
        version: VersionNo(1),
        pos: Pos(9),
    };
    let token = address!("00000000000000000000000000000000000000bb");
    let amount = U256::from(1_000u64);
    [
        Action::Amend {
            order,
            new_tick: Tick(4_200),
            new_quantity: amount,
        },
        Action::Cancel { order },
        Action::Claim { order },
        Action::Ladder {
            slot: Slot(3),
            orders: [None; 4],
            mask: None,
        },
        Action::Deposit { token, amount },
        Action::Withdraw { token, amount },
    ]
}

/// Spec: BACKEND_API 3.6 (every body carries every bound of 3.5 the user confirmed, which the build holds or refuses);
/// TRANSACTIONS 1 (a bound, a `recipient` or a `maxFlips` given to a request that does not read it is refused, never
/// dropped, so the SDK sends it), 5 (checks 5 to 7: an intent that names one for a request that reads none is not
/// signed)
#[test]
fn every_body_names_what_the_user_gave_and_nothing_else() {
    let bounds = ConfirmedBounds {
        limit_tick: Some(Tick(4_100)),
        version: Some(VersionNo(7)),
        max_in: Some(U256::from(5u64)),
        min_out: Some(U256::from(6u64)),
        max_extra_out: Some(U256::from(7u64)),
        max_unspent: Some(U256::from(8u64)),
        max_unsold: Some(U256::from(9u64)),
        deadline: Some(1_100),
    };
    let given = [
        ("limitTick", json!(4_100)),
        ("version", json!(7)),
        ("maxIn", json!("5")),
        ("minOut", json!("6")),
        ("maxExtraOut", json!("7")),
        ("maxUnspent", json!("8")),
        ("maxUnsold", json!("9")),
        ("deadline", json!(1_100)),
        ("recipient", json!(FROM)),
        ("maxFlips", json!(3)),
        ("nativeIn", json!(true)),
        ("nativeOut", json!(true)),
    ];
    for action in other_actions() {
        let plain = intent(action, Funding::Wallet);
        let (_, body) = unbounded(&plain);
        for (name, _) in &given {
            assert_eq!(body.get(name), None, "{action:?} {name}");
        }
        let named = Intent {
            recipient: Some(plain.from),
            max_flips: Some(3),
            native_in: true,
            native_out: true,
            ..plain
        };
        let (_, full) = build_request(&named, &bounds);
        for (name, value) in &given {
            assert_eq!(&full[name], value, "{action:?} {name}");
        }
    }
}

/// Spec: BACKEND_API 3.6 (`funding` in the bodies of an order, an amend and a ladder; a cancel, a claim, a deposit and
/// a withdrawal have none, and refuse one, 1.5)
#[test]
fn only_the_bodies_that_read_a_funding_name_it() {
    let funded = other_actions().map(|action| {
        let (endpoint, body) = unbounded(&intent(action, Funding::BookOnly));
        (endpoint, body.get("funding").is_some())
    });
    assert_eq!(
        funded,
        [
            ("order/amend/build", true),
            ("order/cancel/build", false),
            ("order/claim/build", false),
            ("ladder/build", true),
            ("account/deposit/build", false),
            ("account/withdraw/build", false),
        ]
    );
}

/// Spec: BACKEND_API 3.6 (`POST account/deposit/build`: `from`, `token`, `amount`, `via`, `approval`; `POST
/// account/withdraw/build`: `from`, `token`, `amount`, `via`; neither a market; `sdkVersion` as every build), 1.2
/// (amounts as decimal strings, addresses lowercase)
#[test]
fn a_deposits_and_a_withdrawals_bodies() {
    let token = address!("00000000000000000000000000000000000000bb");
    let amount = U256::from(1_000u64);
    let deposit = Intent {
        via: Some(address!("00000000000000000000000000000000000000cc")),
        approval: ApprovalMode::Unlimited,
        ..intent(Action::Deposit { token, amount }, Funding::Wallet)
    };
    let (endpoint, body) = unbounded(&deposit);
    assert_eq!(endpoint, "account/deposit/build");
    assert_eq!(
        body,
        json!({
            "from": FROM, "token": "0x00000000000000000000000000000000000000bb", "amount": "1000",
            "via": "0x00000000000000000000000000000000000000cc", "approval": "unlimited", "sdkVersion": SDK_VERSION,
        })
    );
    let (endpoint, body) = unbounded(&intent(Action::Withdraw { token, amount }, Funding::Wallet));
    assert_eq!(endpoint, "account/withdraw/build");
    assert_eq!(
        body,
        json!({
            "from": FROM, "token": "0x00000000000000000000000000000000000000bb", "amount": "1000",
            "sdkVersion": SDK_VERSION,
        })
    );
}

/// Spec: BACKEND_API 3.6's example ("A bound left out": `400 -1100`, `details.missing` every bound the build lacks, in
/// TRANSACTIONS 1's order), 1.5 (`-1100` is any malformed request; another names its one parameter in `details.param`):
/// any other error names none, one whose list is empty too
#[test]
fn a_build_without_its_bounds_is_an_error_that_names_them() {
    let error = |body: &Value| BackendError::Api {
        status: 400,
        code: body["code"].as_i64().unwrap(),
        message: body["msg"].as_str().unwrap().to_owned(),
        details: Some(body["details"].clone()),
    };
    let lacking = json!({
        "code": -1100,
        "msg": "maxIn, minOut and version are required",
        "details": { "param": "maxIn", "missing": ["maxIn", "minOut", "version"] }
    });
    assert_eq!(
        error(&lacking).missing().unwrap(),
        ["maxIn", "minOut", "version"]
    );
    let other = [
        json!({ "code": -1100, "msg": "", "details": { "param": "maxFlips" } }),
        json!({ "code": -1013, "msg": "", "details": { "missing": ["maxIn"] } }),
        json!({ "code": -1100, "msg": "", "details": { "missing": "maxIn" } }),
        json!({ "code": -1100, "msg": "", "details": { "missing": [1] } }),
        json!({ "code": -1100, "msg": "", "details": { "missing": [] } }),
    ];
    for body in other {
        assert_eq!(error(&body).missing(), None, "{body}");
    }
}
