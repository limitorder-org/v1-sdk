//! The stream's transport (IS API 4.3): a WebSocket of text frames, one JSON message each, over TLS for a `wss` URL
//! (rustls, with the provider the clients install); the API key (1.9) and the client's `User-Agent` on the handshake;
//! the close codes a client acts on: 1012 (shutdown: resume at once, SYNC.md 1, 7.6) and 1013
//! (backlog), reconnect and resume; 1009 (message too big), a break; 4410, reload the snapshot. The connect and
//! handshake have a time limit ([`super::client::Timeouts`]), and a message a size limit ([`MESSAGE_LIMIT`]). What an
//! open stream gives is a [`Frame`], its failures told apart: a message past the limit, one that cannot be read, and a
//! connection that broke.

use futures_util::StreamExt;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::error::{CapacityError, Error};
use tokio_tungstenite::tungstenite::protocol::{Message, WebSocketConfig};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async_with_config};
use url::Url;

use super::types::StreamMessage;
use crate::error::{IndexerError, TimedOut};

/// An open stream.
pub(crate) type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// The largest message a client takes, in bytes: 128 MiB (IS API 4.3). A block's message grows with the block's logs,
/// so with its chain's gas limit, and each is one frame: the frame's limit is the same. Set rather than left to the
/// library's defaults (a frame of 16 MiB, a message of 64 MiB), so that it is the documents' number.
pub(crate) const MESSAGE_LIMIT: usize = 128 << 20;

/// What an open stream gives next.
pub(crate) enum Frame {
    /// A message.
    Message(StreamMessage),
    /// A message that is not what the API says: its text is no JSON, or a field is not as documented.
    Unreadable(IndexerError),
    /// A message past the limit, not read.
    TooBig {
        /// Its size, in bytes, as far as it was announced.
        size: usize,
        /// The limit, [`MESSAGE_LIMIT`].
        limit: usize,
    },
    /// The connection broke: it ended without a close, in the middle of a message or not, or what came is no WebSocket.
    Broken(String),
    /// The server closed the stream, with this code if it gave one.
    Closed(Option<u16>),
}

/// The close code that asks for the snapshot again (IS API 4.3).
pub(crate) const RELOAD_SNAPSHOT: u16 = 4410;

/// The close code of a process that stops (IS API 4.3; SYNC.md 7.6: after it published every committed block), while
/// the instance's other processes serve the same API (SYNC.md 1): a resume after the last applied block loses nothing.
pub(crate) const SERVICE_RESTART: u16 = 1012;

/// The close code for a message too big (RFC 6455, 7.4.1). The service sends none (IS API 4.3); a party between the two
/// with a limit of its own does, for the same block each time.
pub(crate) const MESSAGE_TOO_BIG: u16 = 1009;

/// Opens the stream at `url`, naming `agent` as its `User-Agent`, its connect and handshake within `limit`, its messages
/// up to [`MESSAGE_LIMIT`].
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
    let config = WebSocketConfig {
        max_message_size: Some(MESSAGE_LIMIT),
        max_frame_size: Some(MESSAGE_LIMIT),
        ..WebSocketConfig::default()
    };
    let connect = connect_async_with_config(request, Some(config), false);
    let (socket, _) = tokio::time::timeout(limit, connect)
        .await
        .map_err(|_| IndexerError::Timeout {
            what: TimedOut::Handshake,
            after: limit,
        })?
        .map_err(|e| IndexerError::Http(e.to_string()))?;
    Ok(socket)
}

/// A text frame's message.
fn message(text: &str) -> Result<StreamMessage, IndexerError> {
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|e| IndexerError::Json(e.to_string()))?;
    Ok(StreamMessage::read(&value)?)
}

/// What the stream gives next: a message, the close, or how it failed.
pub(crate) async fn next(socket: &mut Socket) -> Frame {
    loop {
        match socket.next().await {
            Some(Ok(Message::Text(text))) => {
                return message(text.as_str()).map_or_else(Frame::Unreadable, Frame::Message);
            }
            Some(Ok(Message::Close(frame))) => {
                return Frame::Closed(frame.map(|f| u16::from(f.code)));
            }
            Some(Ok(
                Message::Binary(_) | Message::Ping(_) | Message::Pong(_) | Message::Frame(_),
            )) => {}
            Some(Err(Error::Capacity(CapacityError::MessageTooLong { size, max_size }))) => {
                return Frame::TooBig {
                    size,
                    limit: max_size,
                };
            }
            Some(Err(e)) => return Frame::Broken(e.to_string()),
            None => return Frame::Closed(None),
        }
    }
}

#[cfg(test)]
mod tests;
