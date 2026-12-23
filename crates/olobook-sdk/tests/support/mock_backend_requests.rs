//! What a request to the mock backend may say, as BACKEND_API writes it: an unknown or repeated parameter or body field
//! is refused, a value in any other form (1.2, 1.5: `400 -1100`, `details.param`), an order looked for by more or less
//! than one of its names (4.3), a page's `limit` outside 1 to 1,000 (1.3, 2, 5.3), a page of one market's ticker (2),
//! more than 100 `tokens` (5.1), a request no row of 3.1 allows, and what a request's row does not read or lacks:
//! `recipient`, `maxFlips`, `nativeIn` and `nativeOut` off the router rows, a LIMIT_MAKER's `version` (3.6), a bound
//! that TRANSACTIONS 1's table does not give the request or requires of it. So a client that still speaks an older
//! form, or sends what its request does not read, fails here and not against a backend. The mock refuses nothing else:
//! what a book would refuse is not its to say, and a LIMIT GTC crosses nothing here, so it needs no `version`.

use alloy_primitives::Address;
use axum::http::Uri;
use serde_json::Value;

/// The parameters of each read, beside `minBlock` (1.4): 1.3, 2, 3.4, 4.3-4.5, 5.1, 5.3 and 5.4.
const READS: [(&str, &[&str]); 16] = [
    ("exchangeInfo", &["includeProprietary", "after", "limit"]),
    (
        "depth",
        &[
            "symbol", "marketId", "limit", "merged", "version", "orders", "crossing",
        ],
    ),
    (
        "trades",
        &[
            "symbol",
            "marketId",
            "includeProprietary",
            "before",
            "after",
            "fromBlock",
            "limit",
        ],
    ),
    (
        "klines",
        &[
            "symbol",
            "marketId",
            "interval",
            "startTime",
            "endTime",
            "limit",
        ],
    ),
    (
        "ticker/24hr",
        &["symbol", "marketId", "includeProprietary", "after", "limit"],
    ),
    (
        "ticker/price",
        &["symbol", "marketId", "includeProprietary", "after", "limit"],
    ),
    (
        "quote",
        &[
            "symbol",
            "marketId",
            "side",
            "quantity",
            "quoteOrderQty",
            "timeInForce",
            "funding",
            "slippageBps",
            "maxFlips",
            "from",
            "via",
        ],
    ),
    (
        "order",
        &[
            "address", "symbol", "marketId", "orderId", "version", "pos", "slot", "index", "maker",
        ],
    ),
    (
        "openOrders",
        &["address", "symbol", "marketId", "before", "limit"],
    ),
    (
        "allOrders",
        &["address", "symbol", "marketId", "before", "limit"],
    ),
    (
        "myTrades",
        &["address", "symbol", "marketId", "before", "limit"],
    ),
    (
        "history",
        &[
            "address", "kinds", "symbol", "marketId", "base", "quote", "before", "limit",
        ],
    ),
    ("openOrderList", &["address", "symbol", "marketId"]),
    ("account", &["address", "tokens"]),
    ("brokers", &["address", "after", "limit"]),
    (
        "rebates",
        &[
            "address", "symbol", "marketId", "base", "quote", "before", "limit",
        ],
    ),
];

/// The fields any build's body may carry (3.6): the user, the SDK's version and every confirmed bound.
const ANY_BUILD: [&str; 9] = [
    "from",
    "sdkVersion",
    "limitTick",
    "maxIn",
    "minOut",
    "maxExtraOut",
    "maxUnspent",
    "maxUnsold",
    "deadline",
];

/// Each build's own fields (3.6's table).
const BUILDS: [(&str, &[&str]); 7] = [
    (
        "order/build",
        &[
            "symbol",
            "marketId",
            "side",
            "type",
            "timeInForce",
            "quantity",
            "quoteOrderQty",
            "price",
            "version",
            "funding",
            "via",
            "approval",
            "recipient",
            "maxFlips",
            "nativeIn",
            "nativeOut",
        ],
    ),
    (
        "order/amend/build",
        &[
            "symbol", "marketId", "order", "orderId", "tick", "price", "quantity", "funding", "via",
        ],
    ),
    (
        "order/cancel/build",
        &["symbol", "marketId", "order", "orderId", "release", "via"],
    ),
    (
        "order/claim/build",
        &["symbol", "marketId", "order", "orderId", "release", "via"],
    ),
    (
        "ladder/build",
        &[
            "symbol", "marketId", "slot", "orders", "mask", "funding", "via",
        ],
    ),
    (
        "account/deposit/build",
        &["token", "amount", "via", "approval"],
    ),
    ("account/withdraw/build", &["token", "amount", "via"]),
];

/// Whether `value`, written as `name`'s, has that field's form (1.2, 3.6): an address in lower case or with a valid
/// checksum (EIP-55), amounts as decimal strings, an `orderId` of 64 lowercase hex digits, and the words of 3.1 and
/// 3.6.
fn is_written(name: &str, value: &str) -> bool {
    let hex = |digits: usize| {
        value
            .strip_prefix("0x")
            .is_some_and(|h| h.len() == digits && h.bytes().all(|b| b.is_ascii_hexdigit()))
    };
    let lower = || value == value.to_ascii_lowercase();
    let number = || !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit());
    match name {
        "from" | "via" | "address" | "maker" | "recipient" | "token" | "base" => {
            hex(40) && (lower() || Address::parse_checksummed(value, None).is_ok())
        }
        "orderId" => hex(64) && lower(),
        "quantity" | "quoteOrderQty" | "amount" | "maxIn" | "minOut" | "maxExtraOut"
        | "maxUnspent" | "maxUnsold" | "marketId" | "version" | "pos" | "slot" | "index"
        | "slippageBps" | "maxFlips" | "minBlock" | "fromBlock" => number(),
        "limit" => value.parse().is_ok_and(|n: u32| (1..=1_000).contains(&n)),
        "tokens" => {
            let named = named_tokens(value);
            named.len() <= 100 && named.iter().all(|t| is_written("token", t))
        }
        "side" => matches!(value, "BUY" | "SELL"),
        "type" => matches!(value, "MARKET" | "LIMIT" | "LIMIT_MAKER"),
        "timeInForce" => matches!(value, "IOC" | "FOK" | "GTC"),
        "funding" => matches!(value, "wallet" | "book_only" | "book_then_wallet"),
        "approval" => matches!(value, "exact" | "unlimited"),
        "release" => matches!(value, "book" | "wallet"),
        "kind" => matches!(value, "pool" | "batch" | "slot"),
        _ => true,
    }
}

/// The addresses that `tokens` names, the commas between them written as a query encodes them or as they are.
pub(crate) fn named_tokens(value: &str) -> Vec<String> {
    let list = value.replace("%2C", ",");
    list.split(',').map(str::to_owned).collect()
}

/// The body fields that are JSON numbers, not strings (1.2).
const NUMBERS: [&str; 10] = [
    "marketId",
    "version",
    "limitTick",
    "tick",
    "deadline",
    "maxFlips",
    "mask",
    "slot",
    "pos",
    "index",
];

/// The first field of `object` that is none of `allowed` or not written as 1.2 and 3.6 have it.
fn refused(object: &Value, allowed: impl Fn(&str) -> bool) -> Option<String> {
    object.as_object()?.iter().find_map(|(name, value)| {
        let written = match value {
            Value::Number(_) => NUMBERS.contains(&name.as_str()),
            Value::String(text) => !NUMBERS.contains(&name.as_str()) && is_written(name, text),
            Value::Bool(_) => matches!(name.as_str(), "nativeIn" | "nativeOut"),
            Value::Object(_) => name == "order",
            Value::Array(_) => name == "orders",
            Value::Null => false,
        };
        (!allowed(name) || !written).then(|| name.clone())
    })
}

/// An `order`'s name (1.2): `kind`, `version` and the fields its kind has, no other; the path of the first wrong one.
fn refused_order(order: &Value) -> Option<String> {
    let named: &[&str] = match order["kind"].as_str() {
        Some("pool") => &["kind", "version", "pos"],
        Some("batch") => &["kind", "version", "slot", "index"],
        Some("slot") => &["kind", "version", "slot"],
        _ => return Some("order.kind".to_owned()),
    };
    let missing = named.iter().find(|f| order.get(**f).is_none());
    refused(order, |f| named.contains(&f))
        .or_else(|| missing.map(|f| (*f).to_owned()))
        .map(|field| format!("order.{field}"))
}

/// The parameter a read of `path` is refused for, if any.
pub(crate) fn refused_parameter(path: &str, uri: &Uri) -> Option<String> {
    let allowed = READS.iter().find(|(p, _)| *p == path)?.1;
    let mut seen: Vec<&str> = Vec::new();
    for pair in uri.query()?.split('&') {
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        let known = name == "minBlock" || allowed.contains(&name);
        // A list of fills goes on after a cursor (2), one of clones after an address (5.3), one of markets after an id
        // (1.3).
        let form = match (name, path) {
            ("after", "brokers") => "address",
            ("after", list) if list != "trades" => "marketId",
            _ => name,
        };
        let written = is_written(form, value);
        if !known || seen.contains(&name) || !written {
            return Some(name.to_owned());
        }
        seen.push(name);
    }
    // A market has one name (1.3).
    if seen.contains(&"symbol") && seen.contains(&"marketId") {
        return Some("symbol".to_owned());
    }
    match path {
        // A page is of every market's tickers, never of one market's (2).
        "ticker/24hr" | "ticker/price" => {
            let one = seen.contains(&"symbol") || seen.contains(&"marketId");
            let page = |name: &&str| matches!(*name, "after" | "limit");
            seen.into_iter().find(|n| one && page(n)).map(str::to_owned)
        }
        "order" => refused_lookup(&seen).map(str::to_owned),
        "quote" => refused_quote(uri.query()?).map(str::to_owned),
        _ => None,
    }
}

/// The parameter `GET quote` is refused for as a request (3.1, 3.3, 3.4): a take, so never `GTC`; `via` only with
/// `from`, and `maxFlips` with the wallet's funding alone.
fn refused_quote(query: &str) -> Option<&'static str> {
    let get = |name: &str| {
        let mut pairs = query.split('&').filter_map(|p| p.split_once('='));
        pairs
            .find(|(n, _)| *n == name)
            .map(|(_, value)| value.to_owned())
    };
    if get("via").is_some() && get("from").is_none() {
        return Some("via");
    }
    match order_row("MARKET", &get) {
        Err(param) => Some(param),
        Ok(row) => refused_flips(row, &get),
    }
}

/// What a build is asked to do, as TRANSACTIONS 1's table tells requests apart.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Row {
    /// MARKET or LIMIT with IOC or FOK from the wallet: the router rows.
    Router,
    /// The same with the book's funding.
    BookTake,
    /// LIMIT GTC.
    Rest,
    /// LIMIT_MAKER.
    MakerOnly,
    Amend,
    /// A cancel or a claim.
    Settle,
    Ladder,
    Deposit,
    Withdraw,
}

/// The row of 3.1 of an order of type `kind`, its other fields as `get` finds them, or the parameter that leaves it
/// none ("Refused combinations", "Exact out is `FOK`").
fn order_row(kind: &str, get: &dyn Fn(&str) -> Option<String>) -> Result<Row, &'static str> {
    let wallet = get("funding").is_none_or(|f| f == "wallet");
    if wallet && get("via").is_some() {
        return Err("funding");
    }
    let by_quote = get("quoteOrderQty").is_some();
    let exact_out = (get("side").as_deref() == Some("BUY")) != by_quote;
    match (kind, get("timeInForce").as_deref()) {
        ("LIMIT", None) | ("MARKET", Some("GTC")) | ("LIMIT_MAKER", Some("IOC" | "FOK")) => {
            Err("timeInForce")
        }
        ("LIMIT", Some("GTC")) | ("LIMIT_MAKER", _) if by_quote => Err("quoteOrderQty"),
        ("LIMIT", Some("GTC")) => Ok(Row::Rest),
        ("LIMIT_MAKER", _) => Ok(Row::MakerOnly),
        (_, Some("IOC")) if exact_out => Err("timeInForce"),
        _ if wallet => Ok(Row::Router),
        _ => Ok(Row::BookTake),
    }
}

/// `maxFlips`, where the request reads none or it is above 64 (1.5, 3.3).
fn refused_flips(row: Row, get: &dyn Fn(&str) -> Option<String>) -> Option<&'static str> {
    let flips: u64 = get("maxFlips")?.parse().unwrap();
    (row != Row::Router || flips > 64).then_some("maxFlips")
}

/// `body`'s field `name` as text, when it is given.
fn field(body: &Value, name: &str) -> Option<String> {
    let text = |v: &Value| v.as_str().map_or_else(|| v.to_string(), str::to_owned);
    body.get(name).map(text)
}

/// The row of the build at `path`, one of [`BUILDS`], or the field that leaves it none (3.1).
fn build_row(path: &str, body: &Value) -> Result<Row, &'static str> {
    let get = |name: &str| field(body, name);
    let row = match path {
        "order/build" => {
            let kind = get("type").ok_or("type")?;
            return order_row(&kind, &get);
        }
        "order/amend/build" => Row::Amend,
        "ladder/build" => Row::Ladder,
        "account/deposit/build" => Row::Deposit,
        "account/withdraw/build" => Row::Withdraw,
        _ => Row::Settle,
    };
    // A clone takes no funding from the wallet, which is the default (3.1).
    let wallet = get("funding").is_none_or(|f| f == "wallet");
    let pays = matches!(row, Row::Amend | Row::Ladder);
    if pays && wallet && get("via").is_some() {
        return Err("funding");
    }
    Ok(row)
}

/// The field a build that is written well is refused for, by its row (3.1, 3.6): one that leaves it no row, one that
/// only the router rows read, a LIMIT_MAKER's `version`.
fn refused_by_row(path: &str, body: &Value) -> Option<&'static str> {
    let row = match build_row(path, body) {
        Err(name) => return Some(name),
        Ok(row) => row,
    };
    let given = |name: &&str| body.get(*name).is_some();
    let router = ["recipient", "nativeIn", "nativeOut"];
    let unread = router
        .into_iter()
        .filter(|_| row != Row::Router)
        .find(given);
    unread
        .or_else(|| refused_flips(row, &|name| field(body, name)))
        .or_else(|| (row == Row::MakerOnly && given(&"version")).then_some("version"))
}

/// The bounds a build requires and those it holds when given, `version` with them, in TRANSACTIONS 1's order.
fn bounds(path: &str, body: &Value) -> (Vec<&'static str>, Vec<&'static str>) {
    // The rounding 3.5 names for the request: exact out, or what of an exact input it leaves.
    let rounding = match (body["side"].as_str(), body.get("quoteOrderQty").is_some()) {
        (Some("BUY"), true) => "maxUnspent",
        (Some("SELL"), false) => "maxUnsold",
        _ => "maxExtraOut",
    };
    match build_row(path, body).unwrap() {
        Row::Router => (
            vec!["limitTick", "maxIn", "minOut", rounding, "version"],
            vec!["deadline"],
        ),
        Row::BookTake => (
            vec!["limitTick", rounding, "version"],
            vec!["maxIn", "minOut"],
        ),
        Row::Rest | Row::MakerOnly => (vec!["limitTick"], vec!["maxIn"]),
        Row::Amend => (vec!["maxIn"], vec![]),
        Row::Deposit => (vec![], vec!["maxIn"]),
        Row::Settle | Row::Ladder | Row::Withdraw => (vec![], vec![]),
    }
}

/// The bound of `body`, a build no field of which is refused, that its request does not read, if any (TRANSACTIONS 1:
/// `unenforceable`, before a bound it lacks).
pub(crate) fn unread_bound(path: &str, body: &Value) -> Option<&'static str> {
    let (required, optional) = bounds(path, body);
    let named = ANY_BUILD
        .into_iter()
        .filter(|f| !matches!(*f, "from" | "sdkVersion"));
    named
        .filter(|f| body.get(*f).is_some())
        .find(|f| !required.contains(f) && !optional.contains(f))
}

/// Every bound the request of `body` requires and lacks, in TRANSACTIONS 1's order (3.6, "A bound left out"); an
/// order's `price` is its limit.
pub(crate) fn missing_bounds(path: &str, body: &Value) -> Vec<&'static str> {
    let given =
        |f: &str| body.get(f).is_some() || (f == "limitTick" && body.get("price").is_some());
    let (required, _) = bounds(path, body);
    required.into_iter().filter(|f| !given(f)).collect()
}

/// The parameter `GET order` is refused for (4.3): an order is named by its `orderId` alone; by `version` and `pos`; or
/// by `version`, `slot`, `index` and `maker`.
fn refused_lookup(seen: &[&str]) -> Option<&'static str> {
    let given = |name: &&&str| seen.contains(*name);
    let sub_order = ["slot", "index", "maker"];
    if seen.contains(&"orderId") {
        let other = ["version", "pos"]
            .iter()
            .chain(&sub_order)
            .any(|f| given(&f));
        return other.then_some("orderId");
    }
    if seen.contains(&"pos") {
        if sub_order.iter().any(|f| given(&f)) {
            return Some("pos");
        }
        return (!seen.contains(&"version")).then_some("version");
    }
    let whole = ["version", "slot", "index", "maker"];
    if !whole.iter().any(|f| given(&f)) {
        return Some("orderId");
    }
    whole.into_iter().find(|f| !given(&f))
}

/// The field a build at `path` is refused for, if any.
pub(crate) fn refused_field(path: &str, body: &Value) -> Option<String> {
    let Some((_, own)) = BUILDS.iter().find(|(p, _)| *p == path) else {
        return Some("path".to_owned());
    };
    let wrong = refused(body, |f| ANY_BUILD.contains(&f) || own.contains(&f));
    wrong.or_else(|| {
        let unnamed = own.contains(&"order") && body.get("orderId").is_none();
        if let Some(wrong) = unnamed.then(|| refused_order(&body["order"])).flatten() {
            return Some(wrong);
        }
        let twice = |a: &str, b: &str| body.get(a).is_some() && body.get(b).is_some();
        if twice("symbol", "marketId") {
            return Some("symbol".to_owned());
        }
        if twice("orderId", "order") {
            return Some("orderId".to_owned());
        }
        refused_by_row(path, body).map(str::to_owned)
    })
}
