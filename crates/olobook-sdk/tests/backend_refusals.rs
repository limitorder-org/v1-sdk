//! What the mock backend refuses (`support/mock_backend_requests.rs`), held to BACKEND_API 1.3, 1.5, 2, 3.1, 3.3, 3.4,
//! 3.6, 4.3 and 5.1 and to TRANSACTIONS 1's table of bounds: a client that passes the tests that ask the mock sends no
//! request that the API refuses for its form, its row or its bounds.

#![cfg(test)]

#[path = "support/mock_backend_requests.rs"]
mod requests;

use axum::http::Uri;
use serde_json::{Value, json};

/// A wallet.
const ME: &str = "0x0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c";

/// Spec: BACKEND_API 1.5 (an unknown or repeated parameter, or one not in 1.2's form, is `400 -1100`, `details.param`),
/// 4.3 (an order by its `orderId` alone, by `version` and `pos`, or by all of `version`, `slot`, `index` and `maker`:
/// `orderId` or `pos` with another's field refused by its own name, a field left out by its): the mock refuses the
/// parameters the API does not take, so a client that passes these tests sends none of them
#[test]
fn the_mock_refuses_the_parameters_the_api_does_not_take() {
    let id = "0x0001001f49c40000000000000000000000000000000000000000000000000001";
    let reads = [
        ("order", "marketId=1&orderId=1".to_owned(), Some("orderId")),
        (
            "order",
            format!("marketId=1&orderId={id}&pos=1"),
            Some("orderId"),
        ),
        (
            "order",
            "marketId=1&position=1&version=1".to_owned(),
            Some("position"),
        ),
        (
            "order",
            format!("address={ME}&marketId=1&orderId={id}"),
            None,
        ),
        ("order", "marketId=1&version=1&pos=1".to_owned(), None),
        ("order", "marketId=1&pos=1".to_owned(), Some("version")),
        (
            "order",
            "marketId=1&version=1&pos=1&slot=2".to_owned(),
            Some("pos"),
        ),
        (
            "order",
            format!("marketId=1&version=1&slot=2&index=0&maker={ME}"),
            None,
        ),
        (
            "order",
            "marketId=1&version=1&slot=2&index=0".to_owned(),
            Some("maker"),
        ),
        ("order", "marketId=1".to_owned(), Some("orderId")),
        (
            "quote",
            "marketId=1&symbol=WETH-USDC".to_owned(),
            Some("symbol"),
        ),
        ("quote", "marketId=1&later=true".to_owned(), Some("later")),
        (
            "depth",
            "marketId=1&marketId=1".to_owned(),
            Some("marketId"),
        ),
    ];
    for (path, query, param) in reads {
        let uri: Uri = format!("/v1/1/{path}?{query}").parse().unwrap();
        let refused = requests::refused_parameter(path, &uri);
        assert_eq!(refused.as_deref(), param, "{query}");
    }
}

/// Spec: BACKEND_API 1.3 (`exchangeInfo`'s `limit`, 1 to 1,000, and `after`, a market's id), 2 (the tickers' too, which
/// page the list without a market alone: either one beside a market is refused by its name; a page of `trades` goes on
/// after a cursor), 5.1 (`tokens`: 1 to 100 token addresses, separated by commas), 5.3 (`brokers`' `limit`, 1 to 1,000,
/// and `after`, a clone's address), 1.5 (a malformed or out-of-range parameter is `400 -1100`, `details.param`)
#[test]
fn the_mock_refuses_a_page_or_tokens_the_api_does_not_take() {
    let refused = |path: &str, query: &str| {
        let uri: Uri = format!("/v1/1/{path}?{query}").parse().unwrap();
        requests::refused_parameter(path, &uri)
    };
    for list in ["exchangeInfo", "ticker/24hr", "ticker/price"] {
        for (query, param) in [
            ("includeProprietary=false&after=7&limit=1000", None),
            ("limit=1", None),
            ("limit=0", Some("limit")),
            ("limit=1001", Some("limit")),
            ("after=cursor-3", Some("after")),
            ("before=7", Some("before")),
        ] {
            assert_eq!(refused(list, query).as_deref(), param, "{list} {query}");
        }
    }
    for ticker in ["ticker/24hr", "ticker/price"] {
        for (query, param) in [
            ("marketId=1", None),
            ("marketId=1&after=7", Some("after")),
            ("limit=5&marketId=1", Some("limit")),
            ("symbol=WETH-USDC&limit=5", Some("limit")),
        ] {
            assert_eq!(refused(ticker, query).as_deref(), param, "{ticker} {query}");
        }
    }
    assert_eq!(refused("trades", "marketId=1&after=cursor-3"), None);
    for (page, param) in [
        (format!("after={ME}&limit=1000"), None),
        ("limit=1".to_owned(), None),
        ("limit=0".to_owned(), Some("limit")),
        ("limit=1001".to_owned(), Some("limit")),
        ("after=7".to_owned(), Some("after")),
        (format!("after={}", &ME[..41]), Some("after")),
        (format!("before={ME}"), Some("before")),
    ] {
        let query = format!("address={ME}&{page}");
        assert_eq!(refused("brokers", &query).as_deref(), param, "{page}");
    }
    let account = |tokens: &str| refused("account", &format!("address={ME}&tokens={tokens}"));
    let named = |n: usize| vec![ME; n].join("%2C");
    let wrong = Some("tokens".to_owned());
    assert_eq!(account(ME), None);
    assert_eq!(account(&format!("{ME},{ME}")), None);
    assert_eq!(account(&named(100)), None);
    assert_eq!(account(&named(101)), wrong);
    assert_eq!(account(""), wrong);
    assert_eq!(account(&format!("{ME}%2C")), wrong);
    assert_eq!(account(&format!("{ME}%2CWETH")), wrong);
}

/// Spec: BACKEND_API 1.2 (an address is `0x` and its 40 hex digits, a request's in lower case or with a valid checksum,
/// EIP-55's; an `orderId` in lower case alone), 1.5 (a value in any other form is `400 -1100`, `details.param`)
#[test]
fn the_mock_takes_a_requests_address_in_lower_case_or_with_its_checksum() {
    let refused = |path: &str, query: &str| {
        let uri: Uri = format!("/v1/1/{path}?{query}").parse().unwrap();
        requests::refused_parameter(path, &uri)
    };
    // EIP-55's first example, and the same address in capitals and with its first letter in the other case.
    let summed = "0x5aAeb6053F3E94C9b9A09f33669435E7Ef1BeAed";
    let query = format!("address={summed}&tokens={summed}%2C{ME}");
    assert_eq!(refused("account", &query), None);
    let clones = format!("address={ME}&after={summed}");
    assert_eq!(refused("brokers", &clones), None);
    let build = "account/withdraw/build";
    let body = |token: &str| json!({ "from": summed, "token": token, "amount": "1" });
    assert_eq!(requests::refused_field(build, &body(summed)), None);
    let capitals = format!("0x{}", summed[2..].to_ascii_uppercase());
    for other in [&capitals, &summed.replacen('a', "A", 1), &summed[..41]] {
        let address = format!("address={other}");
        assert_eq!(refused("account", &address).as_deref(), Some("address"));
        let tokens = format!("address={ME}&tokens={ME}%2C{other}");
        assert_eq!(refused("account", &tokens).as_deref(), Some("tokens"));
        let clones = format!("address={ME}&after={other}");
        assert_eq!(refused("brokers", &clones).as_deref(), Some("after"));
        let refused = requests::refused_field(build, &body(other));
        assert_eq!(refused.as_deref(), Some("token"));
    }
    let id = |f: &str| format!("marketId=1&orderId=0x{}{f}", "0".repeat(63));
    assert_eq!(refused("order", &id("f")), None);
    assert_eq!(refused("order", &id("F")).as_deref(), Some("orderId"));
}

/// Spec: BACKEND_API 1.5 (an unknown body field, or one not in 1.2's form, is `400 -1100`, `details.param`), 3.6 (a
/// cancel's and a claim's body has no `funding`; an order's `kind`, `version` and its kind's fields; `release` `book`
/// or `wallet`): as the parameters, for a build's body
#[test]
fn the_mock_refuses_the_fields_the_api_does_not_take() {
    let pool = json!({ "kind": "pool", "version": 1, "pos": 1 });
    let cancel = |extra: Value| {
        let mut body = json!({ "from": ME, "marketId": 1, "order": pool });
        let fields = extra.as_object().unwrap().clone();
        body.as_object_mut().unwrap().extend(fields);
        body
    };
    let builds = [
        (
            "order/cancel/build",
            cancel(json!({ "funding": "wallet" })),
            "funding",
        ),
        (
            "order/claim/build",
            cancel(json!({ "funding": "wallet" })),
            "funding",
        ),
        (
            "order/cancel/build",
            cancel(json!({ "release": "internal" })),
            "release",
        ),
        (
            "order/cancel/build",
            cancel(json!({ "order": null })),
            "order",
        ),
        (
            "order/cancel/build",
            cancel(json!({ "order": { "kind": "pool", "version": 1, "position": 1 } })),
            "order.position",
        ),
        (
            "order/cancel/build",
            cancel(json!({ "order": { "kind": "pool", "version": 1 } })),
            "order.pos",
        ),
        (
            "order/build",
            json!({ "from": ME, "marketId": 1, "unwrapOut": true }),
            "unwrapOut",
        ),
        (
            "order/build",
            json!({ "from": ME, "marketId": 1, "maxIn": 5 }),
            "maxIn",
        ),
        (
            "order/build",
            json!({ "from": ME, "marketId": 1, "type": "LIMIT_MAKER", "version": 1 }),
            "version",
        ),
        ("swap/build", json!({ "from": ME }), "path"),
    ];
    for (path, body, param) in builds {
        let refused = requests::refused_field(path, &body);
        assert_eq!(refused.as_deref(), Some(param), "{path} {body}");
    }
    let whole = cancel(json!({ "release": "wallet", "sdkVersion": "0.8.0" }));
    assert_eq!(requests::refused_field("order/cancel/build", &whole), None);
}

/// Spec: BACKEND_API 3.1 (the rows, "Refused combinations", "Exact out is `FOK`", `recipient` on the router rows alone),
/// 1.5 and 3.3 (`maxFlips` on a request that reads none, or above 64), 3.4 (`via` only with `from`), 3.6 (`nativeIn` and
/// `nativeOut` on the router rows alone; `version` refused on a LIMIT_MAKER): the mock refuses what a request's row does
/// not read, by its name, and none of it on a router row
#[test]
fn the_mock_refuses_by_row_what_a_request_does_not_read() {
    let order = |fields: Value| {
        let mut body = json!({ "from": ME, "marketId": 1, "side": "BUY", "quantity": "1000" });
        let fields = fields.as_object().unwrap().clone();
        body.as_object_mut().unwrap().extend(fields);
        body
    };
    let refused = |body: &Value| requests::refused_field("order/build", body);
    let router = [
        json!({ "type": "MARKET" }),
        json!({ "type": "LIMIT", "timeInForce": "FOK", "funding": "wallet" }),
    ];
    let others = [
        json!({ "type": "LIMIT", "timeInForce": "GTC" }),
        json!({ "type": "LIMIT_MAKER" }),
        json!({ "type": "MARKET", "funding": "book_only" }),
        json!({ "type": "LIMIT", "timeInForce": "FOK", "funding": "book_then_wallet", "via": ME }),
    ];
    let own = [
        ("recipient", json!(ME)),
        ("maxFlips", json!(64)),
        ("nativeIn", json!(true)),
        ("nativeOut", json!(true)),
    ];
    for (name, value) in own {
        let with = |row: &Value| {
            let mut body = order(row.clone());
            body[name] = value.clone();
            body
        };
        for row in &router {
            assert_eq!(refused(&with(row)), None, "{row} {name}");
        }
        for row in &others {
            assert_eq!(refused(&order(row.clone())), None, "{row}");
            assert_eq!(refused(&with(row)).as_deref(), Some(name), "{row}");
        }
    }
    for (fields, param) in [
        (json!({ "type": "MARKET", "maxFlips": 65 }), "maxFlips"),
        (json!({ "type": "MARKET", "via": ME }), "funding"),
        (json!({ "type": "LIMIT" }), "timeInForce"),
        (
            json!({ "type": "MARKET", "timeInForce": "GTC" }),
            "timeInForce",
        ),
        (
            json!({ "type": "MARKET", "timeInForce": "IOC" }),
            "timeInForce",
        ),
        (
            json!({ "type": "LIMIT_MAKER", "timeInForce": "FOK" }),
            "timeInForce",
        ),
        (json!({ "type": "LIMIT_MAKER", "version": 1 }), "version"),
    ] {
        assert_eq!(refused(&order(fields)).as_deref(), Some(param), "{param}");
    }
    for (query, param) in [
        ("maxFlips=64", None),
        ("maxFlips=65", Some("maxFlips")),
        ("maxFlips=0&funding=book_only", Some("maxFlips")),
        ("timeInForce=IOC", Some("timeInForce")),
        (
            "via=0x0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c&funding=book_only",
            Some("via"),
        ),
    ] {
        let uri = format!("/v1/1/quote?marketId=1&side=BUY&quantity=1000&{query}");
        let refused = requests::refused_parameter("quote", &uri.parse().unwrap());
        assert_eq!(refused.as_deref(), param, "{query}");
    }
}

/// An endpoint, a body, the bounds its request requires, in order, and some of those it does not read.
type BoundCase = (
    &'static str,
    Value,
    &'static [&'static str],
    &'static [&'static str],
);

/// The bounds a take from the wallet requires when its output is fixed (TRANSACTIONS 1; BACKEND_API 3.5).
const ROUTER: &[&str] = &["limitTick", "maxIn", "minOut", "maxExtraOut", "version"];

/// An order that rests, a buy of base.
fn rest(kind: &str) -> Value {
    json!({ "type": kind, "timeInForce": "GTC", "side": "BUY", "quantity": "1000" })
}

/// Each request of TRANSACTIONS 1's table but a swap's, which the SDK asks no backend for.
fn bound_cases() -> Vec<BoundCase> {
    let order = "order/build";
    let take = |side: &str, amount: &str, funding: &str| json!({ "type": "MARKET", "side": side, amount: "1000", "funding": funding });
    vec![
        (
            order,
            take("BUY", "quantity", "wallet"),
            ROUTER,
            &["maxUnspent", "maxUnsold"],
        ),
        (
            order,
            take("SELL", "quoteOrderQty", "wallet"),
            ROUTER,
            &["maxUnspent", "maxUnsold"],
        ),
        (
            order,
            take("BUY", "quoteOrderQty", "book_only"),
            &["limitTick", "maxUnspent", "version"],
            &["maxExtraOut", "maxUnsold", "deadline"],
        ),
        (
            order,
            take("SELL", "quantity", "book_then_wallet"),
            &["limitTick", "maxUnsold", "version"],
            &["maxExtraOut", "maxUnspent", "deadline"],
        ),
        (
            order,
            rest("LIMIT"),
            &["limitTick"],
            &["minOut", "maxExtraOut", "deadline"],
        ),
        (
            order,
            rest("LIMIT_MAKER"),
            &["limitTick"],
            &["minOut", "maxExtraOut", "deadline"],
        ),
        (
            "order/amend/build",
            json!({}),
            &["maxIn"],
            &["limitTick", "minOut", "deadline"],
        ),
        (
            "order/cancel/build",
            json!({}),
            &[],
            &["limitTick", "maxIn", "deadline"],
        ),
        (
            "order/claim/build",
            json!({}),
            &[],
            &["limitTick", "maxIn", "deadline"],
        ),
        (
            "ladder/build",
            json!({}),
            &[],
            &["limitTick", "maxIn", "deadline"],
        ),
        (
            "account/deposit/build",
            json!({}),
            &[],
            &["limitTick", "minOut", "deadline"],
        ),
        (
            "account/withdraw/build",
            json!({}),
            &[],
            &["limitTick", "maxIn", "deadline"],
        ),
    ]
}

/// Spec: TRANSACTIONS 1 ("The bounds each request reads"; the rounding BACKEND_API 3.5 names for the request; an
/// order's `price` is its limit): the mock names every bound a request requires and lacks, in the table's order, and
/// the one it is given and does not read
#[test]
fn the_mock_holds_a_build_to_the_bounds_its_request_reads() {
    for (path, body, required, unread) in bound_cases() {
        assert_eq!(
            requests::missing_bounds(path, &body),
            required,
            "{path} {body}"
        );
        assert_eq!(requests::unread_bound(path, &body), None);
        let with = |bound: &str| {
            let mut given = body.clone();
            given[bound] = json!("1");
            given
        };
        for bound in unread {
            let given = with(bound);
            assert_eq!(
                requests::unread_bound(path, &given),
                Some(*bound),
                "{path} {given}"
            );
        }
        for bound in required {
            let given = with(bound);
            assert_eq!(requests::unread_bound(path, &given), None, "{path} {given}");
            assert!(!requests::missing_bounds(path, &given).contains(bound));
        }
    }
    let mut priced = rest("LIMIT");
    priced["price"] = json!("2500");
    assert!(requests::missing_bounds("order/build", &priced).is_empty());
}
