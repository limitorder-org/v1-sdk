//! What every request of the SDK to a backend or an indexing service has in common (BACKEND_API 1.1, 1.5; IS API 1.5,
//! 1.9, 4.3): the `User-Agent` it names, its HTTP requests and its WebSocket handshakes alike, and how an answer that
//! is not a success is read: its status first, then the API's error when the body is one, else the start of the body.

use reqwest::header::HeaderValue;

/// The `User-Agent` of every request unless the caller replaces it (`BackendSource::with_user_agent`,
/// `IndexerClient::with_user_agent`): `olobook-sdk/` and this crate's version.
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

#[cfg(test)]
mod tests;
