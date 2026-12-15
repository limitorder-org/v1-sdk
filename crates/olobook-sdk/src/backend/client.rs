//! A typed client of the backend's API (BACKEND_API 1-5): reads under `/v1/{chain}`, `minBlock` (1.4), errors in
//! Binance's form (1.5), quotes (3.4), and builds (3.6) whose bodies come from the user's intent and confirmed bounds
//! and whose transactions are read as the unsigned transactions the checks before signing take (TRANSACTIONS 5). Every
//! build body carries `sdkVersion` (1.1); every request names the SDK as its `User-Agent` unless the caller sets
//! another; an answer's status is read before its body, so an answer that is not the API's is its status and the start
//! of its body, not a JSON error.

use alloy_primitives::{Address, U256};
use olobook_core::protocol::intent::{
    Action, Amount, ApprovalMode, ConfirmedBounds, Funding, Intent, OrderRef, OrderType, Release,
    Row, Side, TimeInForce,
};
use olobook_core::protocol::verify::{TxKind, UnsignedTx};
use serde_json::{Value, json};
use url::Url;

use crate::error::BackendError;
use crate::wire::{self, WireError};

/// This SDK's version, as builds name it (BACKEND_API 1.1).
pub const SDK_VERSION: &str = env!("CARGO_PKG_VERSION");

/// A response's view (BACKEND_API 1.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BackendView {
    /// The indexing service's generation.
    pub generation: u64,
    /// The block.
    pub block: u64,
    /// Its hash.
    pub hash: alloy_primitives::B256,
}

impl BackendView {
    fn read(v: &Value) -> Result<Self, WireError> {
        Ok(Self {
            generation: wire::number(v, "generation")?,
            block: wire::number(v, "block")?,
            hash: wire::hash(v, "hash")?,
        })
    }
}

/// A build's answer (BACKEND_API 3.6).
#[derive(Clone, Debug, PartialEq)]
pub struct BuildResponse {
    /// Its view.
    pub view: BackendView,
    /// The transactions, `[approve_reset?, approve?]` for each token the main pulls from the wallet, base first, then
    /// the main (BACKEND_API 3.6), or none for a preview.
    pub transactions: Option<Vec<UnsignedTx>>,
    /// What the build says the chain enforces (TRANSACTIONS 1): shown, never trusted.
    pub enforced: Value,
    /// What it estimates.
    pub estimated: Value,
    /// The simulation, or null while an approval is outstanding.
    pub simulation: Value,
}

/// The backend at `base`, one chain's path (`56`, or `{chainId}:{book}`).
#[derive(Clone, Debug)]
pub struct BackendSource {
    http: reqwest::Client,
    base: Url,
    chain: String,
}

fn tx_kind(s: &str) -> Result<TxKind, WireError> {
    match s {
        "approve_reset" => Ok(TxKind::ApproveReset),
        "approve" => Ok(TxKind::Approve),
        "main" => Ok(TxKind::Main),
        _ => Err(WireError {
            field: "kind".into(),
            problem: "not a transaction kind",
        }),
    }
}

fn unsigned(v: &Value) -> Result<UnsignedTx, WireError> {
    let data = alloy_primitives::hex::decode(wire::text(v, "data")?).map_err(|_| WireError {
        field: "data".into(),
        problem: "not hex",
    })?;
    Ok(UnsignedTx {
        kind: tx_kind(wire::text(v, "kind")?)?,
        chain_id: wire::number(v, "chainId")?,
        from: wire::address(v, "from")?,
        to: wire::address(v, "to")?,
        value: wire::amount(v, "value")?,
        data,
    })
}

impl BuildResponse {
    /// A build's body.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        let txs = wire::field(v, "transactions")?;
        let transactions = if txs.is_null() {
            None
        } else {
            Some(
                wire::list(v, "transactions")?
                    .iter()
                    .map(unsigned)
                    .collect::<Result<_, _>>()?,
            )
        };
        Ok(Self {
            view: BackendView::read(wire::field(v, "view")?)?,
            transactions,
            enforced: wire::field(v, "enforced")?.clone(),
            estimated: wire::field(v, "estimated")?.clone(),
            simulation: wire::field(v, "simulation")?.clone(),
        })
    }
}

fn side(s: Side) -> &'static str {
    match s {
        Side::Buy => "BUY",
        Side::Sell => "SELL",
    }
}

fn funding(f: Funding) -> &'static str {
    match f {
        Funding::Wallet => "wallet",
        Funding::BookOnly => "book_only",
        Funding::BookThenWallet => "book_then_wallet",
    }
}

fn opt_amount(v: Option<U256>) -> Value {
    v.map_or(Value::Null, |a| json!(wire::write_amount(a)))
}

/// The common fields of a build body: `from`, market, `funding`, `via`, `sdkVersion`.
fn base_body(intent: &Intent) -> serde_json::Map<String, Value> {
    let mut m = serde_json::Map::new();
    m.insert("from".into(), json!(wire::write_address(intent.from)));
    m.insert("marketId".into(), json!(intent.market.0));
    m.insert("funding".into(), json!(funding(intent.funding)));
    m.insert(
        "via".into(),
        intent
            .via
            .map_or(Value::Null, |a| json!(wire::write_address(a))),
    );
    m.insert("sdkVersion".into(), json!(SDK_VERSION));
    m
}

fn order_ref(m: &mut serde_json::Map<String, Value>, order: OrderRef) {
    match order {
        OrderRef::Pool { version, pos } => {
            m.insert("kind".into(), json!("pool"));
            m.insert("version".into(), json!(version.0));
            m.insert("position".into(), json!(pos.0));
        }
        OrderRef::Batch {
            version,
            slot,
            index,
        } => {
            m.insert("kind".into(), json!("batch"));
            m.insert("version".into(), json!(version.0));
            m.insert("slot".into(), json!(slot.0));
            m.insert("index".into(), json!(index));
        }
    }
}

/// An order's fields (BACKEND_API 3.6, "POST order/build").
fn order_body(
    m: &mut serde_json::Map<String, Value>,
    intent: &Intent,
    bounds: &ConfirmedBounds,
    (s, order_type, time_in_force, amount): (Side, OrderType, Option<TimeInForce>, Amount),
) {
    let kind = match order_type {
        OrderType::Market => "MARKET",
        OrderType::Limit => "LIMIT",
        OrderType::LimitMaker => "LIMIT_MAKER",
    };
    m.insert("side".into(), json!(side(s)));
    m.insert("type".into(), json!(kind));
    let tif = time_in_force.map(|t| match t {
        TimeInForce::Gtc => "GTC",
        TimeInForce::Ioc => "IOC",
        TimeInForce::Fok => "FOK",
    });
    m.insert("timeInForce".into(), tif.map_or(Value::Null, |t| json!(t)));
    let (name, value) = match amount {
        Amount::Quantity(x) => ("quantity", x),
        Amount::QuoteOrderQty(q) => ("quoteOrderQty", q),
    };
    m.insert(name.into(), json!(wire::write_amount(value)));
    m.insert(
        "limitTick".into(),
        bounds.limit_tick.map_or(Value::Null, |t| json!(t.0)),
    );
    m.insert(
        "version".into(),
        bounds.version.map_or(Value::Null, |v| json!(v.0)),
    );
    m.insert("maxIn".into(), opt_amount(bounds.max_in));
    m.insert("minOut".into(), opt_amount(bounds.min_out));
    m.insert("maxExtraOut".into(), opt_amount(bounds.max_extra_out));
    m.insert("maxUnspent".into(), opt_amount(bounds.max_unspent));
    m.insert("maxUnsold".into(), opt_amount(bounds.max_unsold));
    m.insert(
        "deadline".into(),
        bounds.deadline.map_or(Value::Null, |d| json!(d)),
    );
    let approval = match intent.approval {
        ApprovalMode::Exact => "exact",
        ApprovalMode::Unlimited => "unlimited",
    };
    m.insert("approval".into(), json!(approval));
    // A router swap's native ETH in and WETH unwrapped out (TRANSACTIONS 2; 5, checks 3 and 7), false unless asked:
    // only on the router rows, a wallet's take (BACKEND_API 3.6); no other body has them.
    let routed = matches!(intent.row(), Ok(Row::RouterSwap { .. }));
    if routed {
        m.insert("nativeIn".into(), json!(intent.native_in));
        m.insert("unwrapOut".into(), json!(intent.unwrap_out));
    }
}

/// A deposit's or a withdrawal's endpoint and body (BACKEND_API 3.6): `from`, `token`, `amount`, `via`, a deposit's
/// `approval`, and `sdkVersion`; no market, no funding.
fn account_request(
    intent: &Intent,
    endpoint: &'static str,
    (token, amount): (Address, U256),
) -> (&'static str, Value) {
    let mut m = serde_json::Map::new();
    m.insert("from".into(), json!(wire::write_address(intent.from)));
    m.insert("token".into(), json!(wire::write_address(token)));
    m.insert("amount".into(), json!(wire::write_amount(amount)));
    m.insert(
        "via".into(),
        intent
            .via
            .map_or(Value::Null, |a| json!(wire::write_address(a))),
    );
    if matches!(intent.action, Action::Deposit { .. }) {
        let approval = match intent.approval {
            ApprovalMode::Exact => "exact",
            ApprovalMode::Unlimited => "unlimited",
        };
        m.insert("approval".into(), json!(approval));
    }
    m.insert("sdkVersion".into(), json!(SDK_VERSION));
    (endpoint, Value::Object(m))
}

/// The endpoint and body of a build for an intent under the bounds the user confirmed (BACKEND_API 3.6).
pub fn build_request(intent: &Intent, bounds: &ConfirmedBounds) -> (&'static str, Value) {
    let mut m = base_body(intent);
    let endpoint = match intent.action {
        Action::Deposit { token, amount } => {
            return account_request(intent, "account/deposit/build", (token, amount));
        }
        Action::Withdraw { token, amount } => {
            return account_request(intent, "account/withdraw/build", (token, amount));
        }
        Action::Order {
            side: s,
            order_type,
            time_in_force,
            amount,
        } => {
            order_body(
                &mut m,
                intent,
                bounds,
                (s, order_type, time_in_force, amount),
            );
            "order/build"
        }
        Action::Amend {
            order,
            new_tick,
            new_quantity,
        } => {
            order_ref(&mut m, order);
            m.insert("tick".into(), json!(new_tick.0));
            m.insert("quantity".into(), json!(wire::write_amount(new_quantity)));
            m.insert("maxIn".into(), opt_amount(bounds.max_in));
            "order/amend/build"
        }
        Action::Cancel { order } | Action::Claim { order } => {
            order_ref(&mut m, order);
            let release = match (intent.via, intent.release.unwrap_or(Release::Book)) {
                (None, Release::Book) => "book",
                (None, Release::Wallet) => "wallet",
                (Some(_), Release::Book) => "Internal",
                (Some(_), Release::Wallet) => "OwnerWallet",
            };
            m.insert("release".into(), json!(release));
            if matches!(intent.action, Action::Cancel { .. }) {
                "order/cancel/build"
            } else {
                "order/claim/build"
            }
        }
        Action::Ladder { slot, orders, mask } => {
            m.insert("slot".into(), json!(slot.0));
            let subs: Vec<Value> = orders
                .iter()
                .map(|o| {
                    o.map_or(Value::Null, |o| {
                        json!({ "side": if o.is_bid { "BUY" } else { "SELL" }, "tick": o.tick.0, "quantity": wire::write_amount(o.amount) })
                    })
                })
                .collect();
            m.insert("orders".into(), json!(subs));
            m.insert("mask".into(), mask.map_or(Value::Null, |k| json!(k)));
            "ladder/build"
        }
    };
    (endpoint, Value::Object(m))
}

/// An HTTP client whose requests name `agent` as their `User-Agent`.
fn http(agent: &str) -> Result<reqwest::Client, BackendError> {
    let agent = crate::http::agent(agent)
        .ok_or_else(|| BackendError::Http("a user agent that is no header value".into()))?;
    reqwest::Client::builder()
        .user_agent(agent)
        .build()
        .map_err(|e| BackendError::Http(e.to_string()))
}

impl BackendSource {
    /// A client of `base` for the chain at `chain`, its requests naming [`crate::http::USER_AGENT`].
    pub fn new(base: Url, chain: impl Into<String>) -> Result<Self, BackendError> {
        crate::indexer::client::tls_provider();
        Ok(Self {
            http: http(crate::http::USER_AGENT)?,
            base,
            chain: chain.into(),
        })
    }

    /// This client with its requests naming `agent` as their `User-Agent` instead.
    pub fn with_user_agent(&self, agent: &str) -> Result<Self, BackendError> {
        Ok(Self {
            http: http(agent)?,
            ..self.clone()
        })
    }

    fn url(&self, rest: &str, query: &[(&str, String)]) -> Result<Url, BackendError> {
        let mut url = self
            .base
            .join(&format!("/v1/{}/{rest}", self.chain))
            .map_err(|e| BackendError::Http(e.to_string()))?;
        if !query.is_empty() {
            let mut pairs = url.query_pairs_mut();
            for (name, value) in query {
                pairs.append_pair(name, value);
            }
        }
        Ok(url)
    }

    /// A response's body: a success's JSON; otherwise its status with the API's error when the body is one (BACKEND_API
    /// 1.5, `{ code, msg, details }`), else with the start of the body, whatever answered (a proxy's page, say).
    async fn answer(response: reqwest::Response) -> Result<Value, BackendError> {
        let status = response.status().as_u16();
        let bytes = response
            .bytes()
            .await
            .map_err(|e| BackendError::Http(e.to_string()))?;
        if (200..300).contains(&status) {
            return serde_json::from_slice(&bytes).map_err(|e| BackendError::Json(e.to_string()));
        }
        let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        let Some(code) = body.get("code").and_then(Value::as_i64) else {
            return Err(BackendError::Status {
                status,
                body: crate::http::snippet(&bytes),
            });
        };
        let message = body
            .get("msg")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        Err(BackendError::Api {
            status,
            code,
            message,
        })
    }

    /// `GET /v1/{chain}/{rest}`, `minBlock` passed when given (BACKEND_API 1.4).
    pub async fn get(
        &self,
        rest: &str,
        query: &[(&str, String)],
        min_block: Option<u64>,
    ) -> Result<Value, BackendError> {
        let mut q = query.to_vec();
        if let Some(b) = min_block {
            q.push(("minBlock", b.to_string()));
        }
        let response = self
            .http
            .get(self.url(rest, &q)?)
            .send()
            .await
            .map_err(|e| BackendError::Http(e.to_string()))?;
        Self::answer(response).await
    }

    async fn post(&self, rest: &str, body: &Value) -> Result<Value, BackendError> {
        let bytes = serde_json::to_vec(body).map_err(|e| BackendError::Json(e.to_string()))?;
        let response = self
            .http
            .post(self.url(rest, &[])?)
            .header("content-type", "application/json")
            .body(bytes)
            .send()
            .await
            .map_err(|e| BackendError::Http(e.to_string()))?;
        Self::answer(response).await
    }

    /// `GET exchangeInfo` (BACKEND_API 1.3).
    pub async fn exchange_info(&self) -> Result<Value, BackendError> {
        self.get("exchangeInfo", &[], None).await
    }

    /// `GET depth` of a market (BACKEND_API 2).
    pub async fn depth(
        &self,
        market: u32,
        limit: u32,
        merged: bool,
        min_block: Option<u64>,
    ) -> Result<Value, BackendError> {
        let q = [
            ("marketId", market.to_string()),
            ("limit", limit.to_string()),
            ("merged", merged.to_string()),
        ];
        self.get("depth", &q, min_block).await
    }

    /// `GET quote` (BACKEND_API 3.4): a preview, never sent to a build.
    pub async fn quote(&self, query: &[(&str, String)]) -> Result<Value, BackendError> {
        self.get("quote", query, None).await
    }

    /// The build of an intent under its confirmed bounds (BACKEND_API 3.6).
    pub async fn build(
        &self,
        intent: &Intent,
        bounds: &ConfirmedBounds,
    ) -> Result<BuildResponse, BackendError> {
        let (endpoint, body) = build_request(intent, bounds);
        Ok(BuildResponse::read(&self.post(endpoint, &body).await?)?)
    }

    /// `GET account` (BACKEND_API 5.1).
    pub async fn account(
        &self,
        address: Address,
        min_block: Option<u64>,
    ) -> Result<Value, BackendError> {
        self.get(
            "account",
            &[("address", wire::write_address(address))],
            min_block,
        )
        .await
    }

    /// `GET openOrders` (BACKEND_API 4.3).
    pub async fn open_orders(
        &self,
        address: Address,
        min_block: Option<u64>,
    ) -> Result<Value, BackendError> {
        self.get(
            "openOrders",
            &[("address", wire::write_address(address))],
            min_block,
        )
        .await
    }
}

#[cfg(test)]
mod tests;
