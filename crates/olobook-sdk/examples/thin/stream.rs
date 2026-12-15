//! Thin mode, a market's live trades and depth (BACKEND_API 2, 6): `GET depth`, then the API's WebSocket, subscribed
//! to `<market>@trade` and `<market>@depth`. A depth message is applied only above the block the depth was read at,
//! and a rollback means reading the depth again (6, "Closes"). The SDK's thin client has no stream type, so this is a
//! plain WebSocket client.
//!
//! ```text
//! cargo run -p olobook-sdk --example thin_stream
//! ```
//!
//! Environment: `OLO_API` (default `https://api.limitorder.org`), `OLO_WS` (default `OLO_API` as `wss://`),
//! `OLO_CHAIN` (1, 4663 or 8453; default 1), `OLO_MARKET` (a market id; default 1), `OLO_SECONDS` (how long to
//! listen; default 60).

#![expect(clippy::print_stdout, reason = "an example prints what it reads")]

#[path = "../endpoints/mod.rs"]
mod endpoints;

use std::time::Duration;

use endpoints::Error;
use futures_util::{SinkExt, StreamExt};
use olobook_sdk::backend::BackendSource;
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::http::header::USER_AGENT;
use url::Url;

/// How long the WebSocket's connection and handshake may take.
const CONNECT: Duration = Duration::from_secs(10);

#[tokio::main]
async fn main() -> Result<(), Error> {
    let chain = endpoints::chain()?;
    let api_url = endpoints::url("OLO_API", "https://api.limitorder.org")?;
    let ws = match endpoints::var("OLO_WS") {
        Some(ws) => Url::parse(&ws)?,
        None => {
            let mut ws = api_url.clone();
            let scheme = if api_url.scheme() == "https" {
                "wss"
            } else {
                "ws"
            };
            ws.set_scheme(scheme)
                .map_err(|()| "not a WebSocket scheme")?;
            ws
        }
    };
    let api = BackendSource::new(api_url, chain.to_string())?;
    let market: u32 = endpoints::var("OLO_MARKET")
        .unwrap_or_else(|| "1".to_owned())
        .parse()?;
    let seconds: u64 = endpoints::var("OLO_SECONDS")
        .unwrap_or_else(|| "60".to_owned())
        .parse()?;
    run(&api, &ws, chain, market, Duration::from_secs(seconds)).await
}

/// Reads the market's depth, then prints the stream's messages for `listen`, or until the server closes.
pub(crate) async fn run(
    api: &BackendSource,
    ws: &Url,
    chain: u64,
    market: u32,
    listen: Duration,
) -> Result<(), Error> {
    let depth = api.depth(market, 100, false, None).await?;
    let read_at = depth["view"]["block"].as_u64().ok_or("no view")?;
    println!("market #{market}: depth read at block {read_at}");
    let mut url = ws.clone();
    url.set_path(&format!("/v1/{chain}/ws"));
    let mut request = url.as_str().into_client_request()?;
    // Named as the SDK's own requests are: `olobook-sdk/<version>`.
    let agent = HeaderValue::from_static(olobook_sdk::http::USER_AGENT);
    request.headers_mut().insert(USER_AGENT, agent);
    let (mut socket, _) =
        tokio::time::timeout(CONNECT, tokio_tungstenite::connect_async(request)).await??;
    let streams = [format!("{market}@trade"), format!("{market}@depth")];
    let subscribe = json!({ "method": "SUBSCRIBE", "params": streams, "id": 1 });
    socket.send(Message::Text(subscribe.to_string())).await?;
    let end = tokio::time::Instant::now() + listen;
    while let Ok(Some(frame)) = tokio::time::timeout_at(end, socket.next()).await {
        match frame? {
            Message::Text(text) => show(&serde_json::from_str(&text)?, read_at),
            Message::Close(_) => break,
            Message::Binary(_) | Message::Ping(_) | Message::Pong(_) | Message::Frame(_) => {}
        }
    }
    Ok(())
}

/// One message: the subscription's reply, a rollback, a trade, or the depth's changes.
fn show(message: &Value, read_at: u64) {
    if let Some(rollback) = message.get("rollback") {
        println!(
            "rollback to block {}: read the depth again",
            rollback["toBlock"]
        );
        return;
    }
    let Some(stream) = message["stream"].as_str() else {
        println!("reply: {message}");
        return;
    };
    let block = message["view"]["block"].as_u64().unwrap_or(0);
    let data = &message["data"];
    if stream.ends_with("@trade") {
        let side = if data["isBuyerMaker"] == true {
            "sell"
        } else {
            "buy"
        };
        println!(
            "block {block}: trade {side} {} base wei at {}",
            data["base"].as_str().unwrap_or("-"),
            data["price"].as_str().unwrap_or("-")
        );
    } else if block > read_at {
        let count = |side: &str| data[side].as_array().map_or(0, Vec::len);
        println!(
            "block {block}: {} bid and {} ask levels changed",
            count("bids"),
            count("asks")
        );
    }
}
