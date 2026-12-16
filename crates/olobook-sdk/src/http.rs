//! What the SDK's requests have in common (BACKEND_API 1.1, 1.5; IS API 1.5, 1.9, 4.3, 7): the `User-Agent` every
//! request names, to a backend, an indexing service or a node, HTTP requests and WebSocket handshakes alike; a timeout
//! told apart from the transport's other errors; and how a backend's or an indexing service's answer that is not a
//! success is read: its status first, then the API's error when the body is one, else the start of the body.

use reqwest::header::HeaderValue;
use std::time::Duration;

use crate::error::TimedOut;

/// The `User-Agent` of every request unless the caller replaces it (`BackendSource::with_user_agent`,
/// `IndexerClient::with_user_agent`, `Rpc::with_user_agent`): `olobook-sdk/` and this crate's version.
pub const USER_AGENT: &str = concat!("olobook-sdk/", env!("CARGO_PKG_VERSION"));

/// The most bytes of a body an error keeps.
pub(crate) const SNIPPET: usize = 256;

/// `agent` as a header value, or none when it cannot be one (a control character, say).
pub(crate) fn agent(agent: &str) -> Option<HeaderValue> {
    HeaderValue::from_str(agent).ok()
}

/// The start of a body as text: its first [`SNIPPET`] bytes, a character cut there replaced, whitespace collapsed.
pub(crate) fn snippet(body: &[u8]) -> String {
    let start = body.get(..SNIPPET).unwrap_or(body);
    let text = String::from_utf8_lossy(start);
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What a transport error timed out, with the limit it had: a connect, whose limit is `connect`, or the request, whose
/// limit is `request`; none for an error that is not a timeout.
pub(crate) fn timed_out(
    e: &reqwest::Error,
    connect: Duration,
    request: Duration,
) -> Option<(TimedOut, Duration)> {
    if !e.is_timeout() {
        return None;
    }
    Some(if e.is_connect() {
        (TimedOut::Connect, connect)
    } else {
        (TimedOut::Request, request)
    })
}

#[cfg(test)]
mod tests;
