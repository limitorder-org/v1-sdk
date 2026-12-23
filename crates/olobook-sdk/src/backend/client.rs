//! A typed client of the backend's API (BACKEND_API 1-5): `/v1/info` (1.1), reads under `/v1/{chain}`, the market data
//! of 1.3 and 2 (`market.rs`) and a wallet's account, orders, trades, history, Flip to Make pairs, Broker clones and
//! rebates of 4.3-4.5, 5.1, 5.3 and 5.4 (`account.rs`) among them, `minBlock` (1.4), errors in Binance's form (1.5),
//! quotes (3.4), and builds (3.6) whose bodies come from the user's intent and confirmed bounds (`request.rs`) and
//! whose transactions are read as the unsigned transactions the checks before signing take (TRANSACTIONS 5). A swap by
//! two tokens' addresses (3.7) is for callers that are no OloBook SDK: this one neither asks for it nor signs it. Every
//! build body carries `sdkVersion` (1.1); every request
//! names the SDK as its `User-Agent` unless the caller sets another; an answer's status is read before its body, so an
//! answer that is not the API's is its status and the start of its body, not a JSON error. Every request has a time
//! limit, its connect one of its own, and a request past its limit fails as a timeout ([`Timeouts`]).

use olobook_core::protocol::intent::{ConfirmedBounds, Intent};
use serde_json::Value;
use std::time::Duration;
use url::Url;

use super::types::{BackendInfo, BackendQuote, BuildResponse, QuoteQuery};
use crate::error::BackendError;

mod account;
mod discovery;
mod market;
mod request;

pub use discovery::DiscoveredContracts;
pub use request::build_request;

/// This SDK's version, as builds name it (BACKEND_API 1.1).
pub const SDK_VERSION: &str = env!("CARGO_PKG_VERSION");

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

    /// `GET quote` (BACKEND_API 3.4): a preview, never sent to a build.
    pub async fn quote(
        &self,
        query: &QuoteQuery,
        min_block: Option<u64>,
    ) -> Result<BackendQuote, BackendError> {
        let query = request::quote_query(query);
        Ok(BackendQuote::read(
            &self.get("quote", &query, min_block).await?,
        )?)
    }

    /// The build of an intent under its confirmed bounds (BACKEND_API 3.6), from a view at or above `min_block` when
    /// given (1.4: any request may carry `minBlock`, a build's in its query): a view below it answers `409 not_synced`,
    /// its `details.syncedBlock` the view's block. One without a bound its request requires is refused with
    /// [`BackendError::missing`] naming every one it lacks.
    pub async fn build(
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
