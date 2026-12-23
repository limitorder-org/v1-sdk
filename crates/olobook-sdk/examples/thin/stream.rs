//! Thin mode, a market's live trades and depth (BACKEND_API 2, 6) through the SDK's `BackendStream`: `GET depth`, then
//! the API's WebSocket, subscribed to `<market>@trade` and `<market>@depth`. A depth change is applied only above the
//! block the depth was read at; after a rollback, or a reconnect (which the stream makes by itself, subscribing again),
//! the depth is read again at or above the last block applied (6, "Closes").
//!
//! ```text
//! cargo run -p olobook-sdk --example thin_stream
//! ```
//!
//! Environment: `OLO_API` (default `https://api.limitorder.org`; its WebSocket is the same address as `wss://`),
//! `OLO_CHAIN` (1, 56, 4663 or 8453; default 1), `OLO_MARKET` (a market id; default 1), `OLO_SECONDS` (how long to
//! listen; default 60).

#![expect(clippy::print_stdout, reason = "an example prints what it reads")]

#[path = "../endpoints/mod.rs"]
mod endpoints;

use std::time::Duration;

use endpoints::Error;
use olobook_core::protocol::ids::MarketId;
use olobook_sdk::backend::BackendSource;
use olobook_sdk::backend::stream::{BackendStream, StreamEvent, StreamOptions, Topic};
use olobook_sdk::backend::types::DepthQuery;

#[tokio::main]
async fn main() -> Result<(), Error> {
    let chain = endpoints::chain()?;
    let api = BackendSource::new(
        endpoints::url("OLO_API", "https://api.limitorder.org")?,
        chain.to_string(),
    )?;
    let market = MarketId(
        endpoints::var("OLO_MARKET")
            .unwrap_or_else(|| "1".to_owned())
            .parse()?,
    );
    let seconds: u64 = endpoints::var("OLO_SECONDS")
        .unwrap_or_else(|| "60".to_owned())
        .parse()?;
    run(&api, market, Duration::from_secs(seconds)).await
}

/// The market's depth read at or above `min_block`: the block it was read at.
async fn read_depth(
    api: &BackendSource,
    market: MarketId,
    min_block: Option<u64>,
) -> Result<u64, Error> {
    let depth = api.depth(market, DepthQuery::default(), min_block).await?;
    println!(
        "market #{market}: depth read at block {}, {} bids and {} asks",
        depth.view.block,
        depth.value.bids.len(),
        depth.value.asks.len()
    );
    Ok(depth.view.block)
}

/// Reads the market's depth, then prints the stream's trades and depth changes for `listen`.
pub(crate) async fn run(
    api: &BackendSource,
    market: MarketId,
    listen: Duration,
) -> Result<(), Error> {
    let mut stream = BackendStream::connect(api, StreamOptions::default()).await?;
    stream
        .subscribe(&[Topic::Trade(market), Topic::Depth(market)])
        .await?;
    // Read after subscribing, so no change above it is missed.
    let mut read_at = read_depth(api, market, None).await?;
    let mut applied = read_at;
    let end = tokio::time::Instant::now() + listen;
    while let Ok(event) = tokio::time::timeout_at(end, stream.next()).await {
        match event? {
            StreamEvent::Trade { view, trade, .. } => {
                let side = if trade.is_buyer_maker { "sell" } else { "buy" };
                println!(
                    "block {}: trade {side} {} base wei at {}",
                    view.block,
                    trade.base,
                    trade.price.as_deref().unwrap_or("-")
                );
            }
            StreamEvent::Depth { view, depth, .. } if view.block > read_at => {
                applied = view.block;
                for level in depth.bids.iter().chain(&depth.asks) {
                    println!(
                        "block {}: level at tick {} now {} base wei",
                        view.block, level.tick, level.base
                    );
                }
                for level in depth.jit_bids.iter().chain(&depth.jit_asks) {
                    println!(
                        "block {}: JIT level at tick {} now {} base wei",
                        view.block, level.tick, level.base
                    );
                }
            }
            StreamEvent::Rollback { to_block, view, .. } => {
                println!("rollback to block {to_block}: read the depth again");
                read_at = read_depth(api, market, Some(view.block)).await?;
                applied = read_at;
            }
            StreamEvent::Reconnected { close, .. } => {
                println!("reconnected after close {close:?}: read the depth again");
                read_at = read_depth(api, market, Some(applied)).await?;
                applied = read_at;
            }
            // A depth message at or below the depth read, and the topics not subscribed to.
            _ => {}
        }
    }
    stream.close().await;
    Ok(())
}
