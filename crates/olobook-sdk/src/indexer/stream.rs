//! The stream's transport (IS API 4.3): a WebSocket of text frames, one JSON message each, over TLS for a `wss` URL
//! (rustls, with the provider the clients install); the API key (1.9) and the client's `User-Agent` on the handshake;
//! the close codes a client acts on: 1012 (shutdown: resume at once, SYNC.md 1, 7.6) and 1013
//! (backlog), reconnect and resume; 4410, reload the snapshot. The connect and handshake have a time limit
//! ([`super::client::Timeouts`]).

use futures_util::StreamExt;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::protocol::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};
use url::Url;

use super::types::StreamMessage;
use crate::error::{IndexerError, TimedOut};

/// An open stream.
pub(crate) type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// What the stream gives next.
pub(crate) enum Frame {
    /// A message.
    Message(StreamMessage),
    /// The server closed with this code, or the connection ended.
    Closed(Option<u16>),
}

/// The close code that asks for the snapshot again (IS API 4.3).
pub(crate) const RELOAD_SNAPSHOT: u16 = 4410;

/// The close code of a process that stops (IS API 4.3; SYNC.md 7.6: after it published every committed block), while
/// the instance's other processes serve the same API (SYNC.md 1): a resume after the last applied block loses nothing.
pub(crate) const SERVICE_RESTART: u16 = 1012;

/// Opens the stream at `url`, naming `agent` as its `User-Agent`, its connect and handshake within `limit`.
pub(crate) async fn open(
    url: Url,
    api_key: Option<&str>,
    agent: &str,
    limit: Duration,
) -> Result<Socket, IndexerError> {
    // The clients' provider, installed here too: a process whose rustls has more than one provider compiled in (an AWS
    // SDK's aws-lc-rs beside ring, say) has no default of its own, and a stream may be opened before any client.
    super::client::tls_provider();
    let mut request = url
        .as_str()
        .into_client_request()
        .map_err(|e| IndexerError::Http(e.to_string()))?;
    let agent = agent
        .parse()
        .map_err(|_| IndexerError::Protocol("a user agent that is no header value"))?;
    request.headers_mut().insert("user-agent", agent);
    if let Some(key) = api_key {
        let value = key
            .parse()
            .map_err(|_| IndexerError::Protocol("an API key that is no header value"))?;
        request.headers_mut().insert("x-api-key", value);
    }
    let (socket, _) = tokio::time::timeout(limit, connect_async(request))
        .await
        .map_err(|_| IndexerError::Timeout {
            what: TimedOut::Handshake,
            after: limit,
        })?
        .map_err(|e| IndexerError::Http(e.to_string()))?;
    Ok(socket)
}

/// The next frame: a message, or the close.
pub(crate) async fn next(socket: &mut Socket) -> Result<Frame, IndexerError> {
    loop {
        let Some(item) = socket.next().await else {
            return Ok(Frame::Closed(None));
        };
        match item.map_err(|e| IndexerError::Http(e.to_string()))? {
            Message::Text(text) => {
                let value: serde_json::Value = serde_json::from_str(text.as_str())
                    .map_err(|e| IndexerError::Json(e.to_string()))?;
                return Ok(Frame::Message(StreamMessage::read(&value)?));
            }
            Message::Close(frame) => return Ok(Frame::Closed(frame.map(|f| u16::from(f.code)))),
            Message::Binary(_) | Message::Ping(_) | Message::Pong(_) | Message::Frame(_) => {}
        }
    }
}

#[cfg(test)]
mod tests;
