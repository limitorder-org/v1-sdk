//! A typed client of the backend's API (BACKEND_API 1-5): `/v1/info` (1.1), reads under `/v1/{chain}`, the market data
//! of 1.3 and 2 (`market.rs`) and a wallet's account, orders, trades, history, Flip to Make pairs, Broker clones and
//! rebates of 4.3-4.5, 5.1, 5.3 and 5.4 (`account.rs`) among them, `minBlock` (1.4), errors in Binance's form (1.5),
//! quotes (3.4), and builds (3.6) whose bodies come from the user's intent and confirmed bounds and whose transactions
//! are read as the unsigned transactions the checks before signing take (TRANSACTIONS 5); a build's `enforced`,
//! `estimated` and `simulation` are shown, never trusted. Every build body carries `sdkVersion` (1.1); every request
//! names the SDK as its `User-Agent` unless the caller sets another; an answer's status is read before its body, so an
//! answer that is not the API's is its status and the start of its body, not a JSON error. Every request has a time
//! limit, its connect one of its own, and a request past its limit fails as a timeout ([`Timeouts`]).

use alloy_primitives::{Address, U256};
use olobook_core::protocol::intent::{
    Action, Amount, ApprovalMode, ConfirmedBounds, Funding, Intent, OrderRef, OrderType, Release,
    Row, Side, TimeInForce,
};
use olobook_core::protocol::verify::{TxKind, UnsignedTx};
use serde_json::{Value, json};
use std::time::Duration;
use url::Url;

use super::types::{
    BackendInfo, BackendQuote, BackendView, Enforced, Estimated, Simulation, later_field, or_null,
};
use crate::error::BackendError;
use crate::wire::{self, WireError};

mod account;
mod discovery;
mod market;

pub use discovery::DiscoveredContracts;

/// This SDK's version, as builds name it (BACKEND_API 1.1).
pub const SDK_VERSION: &str = env!("CARGO_PKG_VERSION");

/// A build's answer (BACKEND_API 3.6).
#[derive(Clone, Debug, PartialEq)]
pub struct BuildResponse {
    /// Its view.
    pub view: BackendView,
    /// The transactions, `[approve_reset?, approve?]` for each token the main pulls from the wallet, base first, then
    /// the main (BACKEND_API 3.6), or none for a preview.
    pub transactions: Option<Vec<UnsignedTx>>,
    /// What the build says the chain enforces (TRANSACTIONS 1): shown, never trusted; none for a preview.
    pub enforced: Option<Enforced>,
    /// What it estimates; none for a preview.
    pub estimated: Option<Estimated>,
    /// The simulation; none while an approval is outstanding, and for a preview.
    pub simulation: Option<Simulation>,
    /// Why there is no simulation: `needs_approval` while an approval is outstanding; none otherwise.
    pub simulation_skipped: Option<String>,
    /// A preview's bounds that the request requires and the user did not confirm, in TRANSACTIONS 1's order, or a
    /// ladder's `mask`; empty for a build, and from a backend that predates the field.
    pub missing: Vec<String>,
}

/// How long the SDK waits on a backend. BACKEND_API sets no limit of its own on an answer (7 lists none); these are the
/// indexing service client's ([`crate::indexer::Timeouts`]), since a backend's reads read its indexing service (2, 4.3),
/// which ends every request at 30 s (IS API 7).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timeouts {
    /// A connect: 10 s, the indexing service client's.
    pub connect: Duration,
    /// A request, from its connect to the end of its body: 35 s, the indexing service client's, the service's 30 s and
    /// 5 s for the answer to arrive.
    pub request: Duration,
}

impl Default for Timeouts {
    fn default() -> Self {
        let indexer = crate::indexer::Timeouts::default();
        Self {
            connect: indexer.connect,
            request: indexer.request,
        }
    }
}

/// The backend at `base`, one chain's path (`56`, or `{chainId}:{book}`).
#[derive(Clone, Debug)]
pub struct BackendSource {
    http: reqwest::Client,
    base: Url,
    chain: String,
    timeouts: Timeouts,
    /// The `User-Agent` its requests name.
    user_agent: String,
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
            enforced: or_null(wire::field(v, "enforced")?, Enforced::read)?,
            estimated: or_null(wire::field(v, "estimated")?, Estimated::read)?,
            simulation: or_null(wire::field(v, "simulation")?, Simulation::read)?,
            simulation_skipped: wire::text_or_null(v, "simulationSkipped")?,
            missing: later_field(v, "missing", |v, name| {
                wire::list(v, name)?
                    .iter()
                    .map(|bound| {
                        bound.as_str().map(str::to_owned).ok_or(WireError {
                            field: name.into(),
                            problem: "not a list of bound names",
                        })
                    })
                    .collect()
            })?
            .unwrap_or_default(),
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

/// Every bound the user confirmed, on a build body beside `POST order/build`'s (BACKEND_API 3.6: any body may carry
/// `limitTick`, `maxIn`, `minOut`, `maxExtraOut`, `maxUnspent`, `maxUnsold` and `deadline`, which the build holds or
/// refuses; TRANSACTIONS 1: a bound a request does not read is refused, never dropped). Only those given: a body without
/// a bound the user did not give is as an older backend reads it. The confirmed `version` is a take's, and those
/// bodies' `version` the order's.
fn given_bounds(m: &mut serde_json::Map<String, Value>, bounds: &ConfirmedBounds) {
    let amounts = [
        ("maxIn", bounds.max_in),
        ("minOut", bounds.min_out),
        ("maxExtraOut", bounds.max_extra_out),
        ("maxUnspent", bounds.max_unspent),
        ("maxUnsold", bounds.max_unsold),
    ];
    for (name, value) in amounts {
        if let Some(v) = value {
            m.insert(name.into(), json!(wire::write_amount(v)));
        }
    }
    if let Some(t) = bounds.limit_tick {
        m.insert("limitTick".into(), json!(t.0));
    }
    if let Some(d) = bounds.deadline {
        m.insert("deadline".into(), json!(d));
    }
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
        OrderRef::Slot { version, slot } => {
            m.insert("kind".into(), json!("slot"));
            m.insert("version".into(), json!(version.0));
            m.insert("slot".into(), json!(slot.0));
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
    bounds: &ConfirmedBounds,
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
    given_bounds(&mut m, bounds);
    (endpoint, Value::Object(m))
}

/// The endpoint and body of a build for an intent under the bounds the user confirmed (BACKEND_API 3.6).
pub fn build_request(intent: &Intent, bounds: &ConfirmedBounds) -> (&'static str, Value) {
    let mut m = base_body(intent);
    let endpoint = match intent.action {
        Action::Deposit { token, amount } => {
            return account_request(intent, bounds, "account/deposit/build", (token, amount));
        }
        Action::Withdraw { token, amount } => {
            return account_request(intent, bounds, "account/withdraw/build", (token, amount));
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
            given_bounds(&mut m, bounds);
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
            given_bounds(&mut m, bounds);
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
            given_bounds(&mut m, bounds);
            "ladder/build"
        }
    };
    (endpoint, Value::Object(m))
}

/// An HTTP client whose connects wait at most `timeouts.connect`, whose requests end within `timeouts.request`, and
/// whose requests name `agent` as their `User-Agent`.
fn http(timeouts: &Timeouts, agent: &str) -> Result<reqwest::Client, BackendError> {
    let agent = crate::http::agent(agent)
        .ok_or_else(|| BackendError::Http("a user agent that is no header value".into()))?;
    reqwest::Client::builder()
        .connect_timeout(timeouts.connect)
        .timeout(timeouts.request)
        .user_agent(agent)
        .build()
        .map_err(|e| BackendError::Http(e.to_string()))
}

impl BackendSource {
    /// A client of `base` for the chain at `chain`, waiting as [`Timeouts::default`] says, its requests naming
    /// [`crate::http::USER_AGENT`].
    pub fn new(base: Url, chain: impl Into<String>) -> Result<Self, BackendError> {
        crate::indexer::client::tls_provider();
        let timeouts = Timeouts::default();
        let user_agent = crate::http::USER_AGENT.to_owned();
        Ok(Self {
            http: http(&timeouts, &user_agent)?,
            base,
            chain: chain.into(),
            timeouts,
            user_agent,
        })
    }

    /// This client waiting as `timeouts` says.
    pub fn with_timeouts(&self, timeouts: Timeouts) -> Result<Self, BackendError> {
        Ok(Self {
            http: http(&timeouts, &self.user_agent)?,
            timeouts,
            ..self.clone()
        })
    }

    /// This client with its requests naming `agent` as their `User-Agent` instead.
    pub fn with_user_agent(&self, agent: &str) -> Result<Self, BackendError> {
        Ok(Self {
            http: http(&self.timeouts, agent)?,
            user_agent: agent.to_owned(),
            ..self.clone()
        })
    }

    /// How long it waits.
    pub fn timeouts(&self) -> Timeouts {
        self.timeouts
    }

    /// The `User-Agent` its requests and its stream's handshake name.
    pub(crate) fn user_agent(&self) -> &str {
        &self.user_agent
    }

    /// The chain's WebSocket (BACKEND_API 6): `/v1/{chain}/ws` at the backend's address, `ws` for `http` and `wss` for
    /// `https`.
    pub fn ws_url(&self) -> Result<Url, BackendError> {
        let mut url = self.url("ws", &[])?;
        let scheme = match url.scheme() {
            "https" => "wss",
            "http" => "ws",
            _ => {
                return Err(BackendError::Http(
                    "a backend address that is not http or https".into(),
                ));
            }
        };
        url.set_scheme(scheme).map_err(|()| {
            BackendError::Http("a backend address with no WebSocket scheme".into())
        })?;
        Ok(url)
    }

    /// A transport error, a timeout told apart.
    fn transport(&self, e: &reqwest::Error) -> BackendError {
        match crate::http::timed_out(e, self.timeouts.connect, self.timeouts.request) {
            Some((what, after)) => BackendError::Timeout { what, after },
            None => BackendError::Http(e.to_string()),
        }
    }

    /// `/v1/{chain}/{rest}` with `query`.
    fn url(&self, rest: &str, query: &[(&str, String)]) -> Result<Url, BackendError> {
        self.at(&format!("/v1/{}/{rest}", self.chain), query)
    }

    /// `path` on the backend with `query`.
    fn at(&self, path: &str, query: &[(&str, String)]) -> Result<Url, BackendError> {
        let mut url = self
            .base
            .join(path)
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
    async fn answer(&self, response: reqwest::Response) -> Result<Value, BackendError> {
        let status = response.status().as_u16();
        let bytes = response.bytes().await.map_err(|e| self.transport(&e))?;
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
        let details = body.get("details").filter(|d| !d.is_null()).cloned();
        Err(BackendError::Api {
            status,
            code,
            message,
            details,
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
        self.fetch(self.url(rest, &q)?).await
    }

    /// A `GET` of `url`, its answer read.
    async fn fetch(&self, url: Url) -> Result<Value, BackendError> {
        let response = self
            .http
            .get(url)
            .send()
            .await
            .map_err(|e| self.transport(&e))?;
        self.answer(response).await
    }

    /// `GET /v1/info` (BACKEND_API 1.1): the backend's version, and each chain's path, indexing service generation and
    /// reducer version.
    pub async fn info(&self) -> Result<BackendInfo, BackendError> {
        Ok(BackendInfo::read(
            &self.fetch(self.at("/v1/info", &[])?).await?,
        )?)
    }

    async fn post(
        &self,
        rest: &str,
        query: &[(&str, String)],
        body: &Value,
    ) -> Result<Value, BackendError> {
        let bytes = serde_json::to_vec(body).map_err(|e| BackendError::Json(e.to_string()))?;
        let response = self
            .http
            .post(self.url(rest, query)?)
            .header("content-type", "application/json")
            .body(bytes)
            .send()
            .await
            .map_err(|e| self.transport(&e))?;
        self.answer(response).await
    }

    /// `GET quote` (BACKEND_API 3.4) with `query` (`trade::quote_query` writes a take's): a preview, never sent to a
    /// build.
    pub async fn quote(
        &self,
        query: &[(&str, String)],
        min_block: Option<u64>,
    ) -> Result<BackendQuote, BackendError> {
        Ok(BackendQuote::read(
            &self.get("quote", query, min_block).await?,
        )?)
    }

    /// The build of an intent under its confirmed bounds (BACKEND_API 3.6).
    pub async fn build(
        &self,
        intent: &Intent,
        bounds: &ConfirmedBounds,
    ) -> Result<BuildResponse, BackendError> {
        self.build_at(intent, bounds, None).await
    }

    /// The build of an intent under its confirmed bounds from a view at or above `min_block` when given (BACKEND_API
    /// 1.4: any request may carry `minBlock`, a build's in its query): a view below it answers `409 not_synced`, its
    /// `details.syncedBlock` the view's block.
    pub async fn build_at(
        &self,
        intent: &Intent,
        bounds: &ConfirmedBounds,
        min_block: Option<u64>,
    ) -> Result<BuildResponse, BackendError> {
        let (endpoint, body) = build_request(intent, bounds);
        let query: Vec<(&str, String)> = min_block
            .map(|b| ("minBlock", b.to_string()))
            .into_iter()
            .collect();
        Ok(BuildResponse::read(
            &self.post(endpoint, &query, &body).await?,
        )?)
    }
}

#[cfg(test)]
mod tests;
