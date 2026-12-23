//! A client of the indexing service's API (IS API 1, 2.1, 4.1, 4.2, 5, 6): requests under `/v1/{chain}`, the API key
//! header when configured (1.9), the SDK as their `User-Agent` unless the caller sets another, `minBlock` (1.4), errors
//! by their code (1.5), an answer's status read before its body (one that is not the API's error is its status and the
//! start of its body), the snapshot's headers and its zstd body
//! (4.1), events pages (4.2), and the stream's URL (4.3). History and account reads answer their JSON as the API
//! writes it, with the response's `meta` read (1.3); their numbers are the core's to compute (ALGORITHMS.md 0). Every
//! request has a time limit, its connect one of its own, and a request past its limit fails as a timeout
//! ([`Timeouts`]; the service's own limits are IS API 4.3 and 7).

use alloy_primitives::{B256, U256};
use serde_json::Value;
use std::time::Duration;
use url::Url;

use super::types::{EventsPage, Info, Meta, SnapshotFile};
use crate::error::IndexerError;
use crate::wire;

/// How long the SDK waits on the indexing service. The documents set the service's side only: it ends every request at
/// 30 s (IS API 7) and sends a stream heartbeat every 10 s without another message (4.3); these defaults follow from
/// them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timeouts {
    /// A connect, an HTTP request's or the stream's with its WebSocket handshake: 10 s, the heartbeat interval. A
    /// service that does not take a connection within its own sign of life's interval is down, not slow.
    pub connect: Duration,
    /// An HTTP request but the snapshot, from its connect to the end of its body: 35 s, the service's 30 s and 5 s for
    /// the answer to arrive.
    pub request: Duration,
    /// The snapshot's request, its body included: 60 s. The snapshot is the one large body, the whole book (4.1); a
    /// reload must end within the backend's reload grace (BACKEND_API 1.7), which these defaults take as 120 s, and 60
    /// s leaves the other half for the import and the catch-up.
    pub snapshot: Duration,
    /// The stream silent this long, no message and no heartbeat, is a lost connection: 30 s, three heartbeat
    /// intervals. Keep it well above the service's heartbeat of 10 s (4.3). A message that takes longer than this to
    /// arrive counts as silence, and two silences after the same block load the snapshot.
    pub idle: Duration,
}

impl Default for Timeouts {
    fn default() -> Self {
        Self {
            connect: Duration::from_secs(10),
            request: Duration::from_secs(35),
            snapshot: Duration::from_secs(60),
            idle: Duration::from_secs(30),
        }
    }
}

/// The indexing service at `base` (`http://host:port`), one deployment's path (IS API 1.7: `56`, or `97:0x<book>`).
/// [`IndexerSource::connect`](super::IndexerSource::connect) re-points the client it is given: it finds its
/// deployment in `/v1/info`, which is under no deployment's path, and reads at the path listed there, so the path this
/// client was made with is used only by the requests made with it before that.
#[derive(Clone, Debug)]
pub struct IndexerClient {
    http: reqwest::Client,
    base: Url,
    chain: String,
    api_key: Option<String>,
    timeouts: Timeouts,
    /// The `User-Agent` its requests and its stream's handshake name.
    user_agent: String,
}

/// One crypto provider for every TLS client of the process (rustls with ring), installed once.
pub(crate) fn tls_provider() {
    // Installed already by the application or an earlier client: that one stays.
    rustls::crypto::ring::default_provider()
        .install_default()
        .ok();
}

/// An HTTP client whose connects wait at most `timeouts.connect` and whose requests name `agent` as their
/// `User-Agent`.
fn http(timeouts: &Timeouts, agent: &str) -> Result<reqwest::Client, IndexerError> {
    let agent = crate::http::agent(agent).ok_or(IndexerError::Protocol(
        "a user agent that is no header value",
    ))?;
    reqwest::Client::builder()
        .connect_timeout(timeouts.connect)
        .user_agent(agent)
        .build()
        .map_err(|e| IndexerError::Http(e.to_string()))
}

/// A transport error, a timeout told apart: a connect's, or the request's, whose limit was `limit`.
fn transport(e: &reqwest::Error, timeouts: &Timeouts, limit: Duration) -> IndexerError {
    match crate::http::timed_out(e, timeouts.connect, limit) {
        Some((what, after)) => IndexerError::Timeout { what, after },
        None => IndexerError::Http(e.to_string()),
    }
}

/// A zstd frame decoded whole.
fn decompress(compressed: &[u8]) -> Result<Vec<u8>, IndexerError> {
    let mut decoder = ruzstd::decoding::StreamingDecoder::new(compressed)
        .map_err(|e| IndexerError::Decompress(e.to_string()))?;
    let mut out = Vec::new();
    std::io::Read::read_to_end(&mut decoder, &mut out)
        .map_err(|e| IndexerError::Decompress(e.to_string()))?;
    Ok(out)
}

impl IndexerClient {
    /// A client of `base` for the deployment at `chain`, waiting as [`Timeouts::default`] says, its requests naming
    /// [`crate::http::USER_AGENT`]. A source connected with it reads at the path `/v1/info` lists for its book instead
    /// (see [`IndexerClient`]).
    pub fn new(
        base: Url,
        chain: impl Into<String>,
        api_key: Option<String>,
    ) -> Result<Self, IndexerError> {
        tls_provider();
        let timeouts = Timeouts::default();
        let user_agent = crate::http::USER_AGENT.to_owned();
        Ok(Self {
            http: http(&timeouts, &user_agent)?,
            base,
            chain: chain.into(),
            api_key,
            timeouts,
            user_agent,
        })
    }

    /// This client waiting as `timeouts` says.
    pub fn with_timeouts(&self, timeouts: Timeouts) -> Result<Self, IndexerError> {
        Ok(Self {
            http: http(&timeouts, &self.user_agent)?,
            timeouts,
            ..self.clone()
        })
    }

    /// This client with its requests, and the stream's handshake of a source connected with it, naming `agent` as
    /// their `User-Agent` instead.
    pub fn with_user_agent(&self, agent: &str) -> Result<Self, IndexerError> {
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

    /// This client for the deployment at `chain` (IS API 1.7).
    #[must_use]
    pub fn at(&self, chain: impl Into<String>) -> Self {
        Self {
            chain: chain.into(),
            ..self.clone()
        }
    }

    /// The deployment's path (IS API 1.7).
    pub fn path(&self) -> &str {
        &self.chain
    }

    fn url(&self, path: &str) -> Result<Url, IndexerError> {
        self.base
            .join(path)
            .map_err(|e| IndexerError::Http(e.to_string()))
    }

    /// `GET path`, from its connect to the end of its body within `limit`.
    async fn get(
        &self,
        path: &str,
        query: &[(&str, String)],
        limit: Duration,
    ) -> Result<reqwest::Response, IndexerError> {
        let mut url = self.url(path)?;
        if !query.is_empty() {
            let mut pairs = url.query_pairs_mut();
            for (name, value) in query {
                pairs.append_pair(name, value);
            }
        }
        let mut request = self.http.get(url).timeout(limit);
        if let Some(key) = &self.api_key {
            request = request.header("x-api-key", key);
        }
        let response = request
            .send()
            .await
            .map_err(|e| transport(&e, &self.timeouts, limit))?;
        if response.status().is_success() {
            return Ok(response);
        }
        let status = response.status().as_u16();
        let bytes = response
            .bytes()
            .await
            .map_err(|e| transport(&e, &self.timeouts, limit))?;
        let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        let error = body.get("error").cloned().unwrap_or(Value::Null);
        // Not the API's error (`{ meta, error: { code, message, details } }`): whatever answered, a proxy's page, say.
        let Some(code) = error.get("code").and_then(Value::as_str).map(str::to_owned) else {
            return Err(IndexerError::Status {
                status,
                body: crate::http::snippet(&bytes),
            });
        };
        let message = error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        if status == 410 && code == "reload_snapshot" {
            return Err(IndexerError::ReloadSnapshot);
        }
        Err(IndexerError::Api {
            status,
            code,
            message,
        })
    }

    async fn json(&self, path: &str, query: &[(&str, String)]) -> Result<Value, IndexerError> {
        let limit = self.timeouts.request;
        let bytes = self
            .get(path, query, limit)
            .await?
            .bytes()
            .await
            .map_err(|e| transport(&e, &self.timeouts, limit))?;
        serde_json::from_slice(&bytes).map_err(|e| IndexerError::Json(e.to_string()))
    }

    fn chain_path(&self, rest: &str) -> String {
        format!("/v1/{}/{}", self.chain, rest)
    }

    /// `GET /v1/info` (IS API 2.1).
    pub async fn info(&self) -> Result<Info, IndexerError> {
        Ok(Info::read(&self.json("/v1/info", &[]).await?)?)
    }

    /// `GET /v1/{chain}/snapshot` (IS API 4.1): the headers and the file, decompressed.
    pub async fn snapshot(&self) -> Result<SnapshotFile, IndexerError> {
        let limit = self.timeouts.snapshot;
        let response = self.get(&self.chain_path("snapshot"), &[], limit).await?;
        let header = |name: &str| -> Result<String, IndexerError> {
            response
                .headers()
                .get(name)
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned)
                .ok_or(IndexerError::Protocol("a snapshot header is missing"))
        };
        let number = |name: &str| -> Result<u64, IndexerError> {
            header(name)?
                .parse()
                .map_err(|_| IndexerError::Protocol("a snapshot header is not a number"))
        };
        let word = |name: &str| -> Result<B256, IndexerError> {
            wire::parse_hash(&header(name)?)
                .ok_or(IndexerError::Protocol("a snapshot header is not a hash"))
        };
        let (generation, block, hash) = (
            number("x-olobook-generation")?,
            number("x-olobook-block")?,
            word("x-olobook-block-hash")?,
        );
        let (book_hash, full_hash) = (word("x-olobook-book-hash")?, word("x-olobook-full-hash")?);
        let (format, reducer) = (number("x-olobook-format")?, number("x-olobook-reducer")?);
        let compressed = response
            .bytes()
            .await
            .map_err(|e| transport(&e, &self.timeouts, limit))?;
        // A blocking decode of a bounded body, off the async workers.
        let bytes = tokio::task::spawn_blocking(move || decompress(&compressed))
            .await
            .map_err(|e| IndexerError::Decompress(e.to_string()))??;
        Ok(SnapshotFile {
            generation,
            block,
            hash,
            book_hash: U256::from_be_bytes(book_hash.0),
            full_hash: U256::from_be_bytes(full_hash.0),
            format,
            reducer,
            bytes,
        })
    }

    /// `GET /v1/{chain}/events` (IS API 4.2): the blocks after `after`, its hash `hash`, of `generation`.
    pub async fn events(
        &self,
        after: u64,
        hash: B256,
        generation: u64,
        limit: u32,
    ) -> Result<EventsPage, IndexerError> {
        let query = [
            ("after", after.to_string()),
            ("hash", wire::write_hash(hash)),
            ("generation", generation.to_string()),
            ("limit", limit.to_string()),
        ];
        Ok(EventsPage::read(
            &self.json(&self.chain_path("events"), &query).await?,
        )?)
    }

    /// A read of `/v1/{chain}/{path}` (IS API 2.3, 5, 6): its meta and its body, `minBlock` passed when given.
    pub async fn read(
        &self,
        path: &str,
        query: &[(&str, String)],
        min_block: Option<u64>,
    ) -> Result<(Meta, Value), IndexerError> {
        let mut q: Vec<(&str, String)> = query.to_vec();
        if let Some(b) = min_block {
            q.push(("minBlock", b.to_string()));
        }
        let body = self.json(&self.chain_path(path), &q).await?;
        let meta = Meta::read(wire::field(&body, "meta")?)?;
        Ok((meta, body))
    }

    /// The stream's URL (IS API 4.3), resuming after `(block, hash, generation)` when given.
    pub fn stream_url(&self, resume: Option<(u64, B256, u64)>) -> Result<Url, IndexerError> {
        let mut url = self.url(&self.chain_path("stream"))?;
        let scheme = if url.scheme() == "https" { "wss" } else { "ws" };
        url.set_scheme(scheme)
            .map_err(|()| IndexerError::Protocol("no stream scheme"))?;
        if let Some((block, hash, generation)) = resume {
            url.query_pairs_mut()
                .append_pair("after", &block.to_string())
                .append_pair("hash", &wire::write_hash(hash))
                .append_pair("generation", &generation.to_string());
        }
        Ok(url)
    }

    /// The API key, for the stream's handshake.
    pub(crate) fn api_key(&self) -> Option<&str> {
        self.api_key.as_deref()
    }

    /// The `User-Agent`, for the stream's handshake.
    pub(crate) fn user_agent(&self) -> &str {
        &self.user_agent
    }
}
