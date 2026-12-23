//! Thick mode, following live (IS API 4.3; STATE.md 9.1): every block the service streams is applied to the followed
//! state by the core's reducer and its hash checked against the service's; a rollback is undone with the journal. A
//! subscriber sees each block with what it produced, and a market's depth whenever it changes.
//!
//! ```text
//! cargo run -p olobook-sdk --example thick_stream
//! ```
//!
//! Environment: `OLO_INDEXER` (default `http://127.0.0.1:8080`), `OLO_API_KEY` (the service's key, if it requires
//! one), `OLO_CHAIN` (default 1), `OLO_BOOK` (default the chain's deployment), `OLO_MARKET` (a market id; default 1),
//! `OLO_SECONDS` (how long to follow; default 60).

#![expect(clippy::print_stdout, reason = "an example prints what it reads")]

#[path = "../endpoints/mod.rs"]
mod endpoints;
#[path = "../following/mod.rs"]
mod following;

use std::sync::Arc;
use std::time::Duration;

use alloy_primitives::Address;
use endpoints::Error;
use olobook_core::protocol::ids::MarketId;
use olobook_sdk::indexer::{IndexerClient, SourceEvent};
use olobook_sdk::trade::OrderBook;

#[tokio::main]
async fn main() -> Result<(), Error> {
    let chain = endpoints::chain()?;
    let client = IndexerClient::new(
        endpoints::url("OLO_INDEXER", "http://127.0.0.1:8080")?,
        chain.to_string(),
        endpoints::var("OLO_API_KEY"),
    )?;
    let book = endpoints::var("OLO_BOOK").map(|b| b.parse()).transpose()?;
    let market = MarketId(
        endpoints::var("OLO_MARKET")
            .unwrap_or_else(|| "1".to_owned())
            .parse()?,
    );
    let seconds: u64 = endpoints::var("OLO_SECONDS")
        .unwrap_or_else(|| "60".to_owned())
        .parse()?;
    run(client, (chain, book), market, Duration::from_secs(seconds)).await
}

/// Prints the state's changes and the market's depth changes for `listen`.
pub(crate) async fn run(
    client: IndexerClient,
    (chain, book): (u64, Option<Address>),
    market: MarketId,
    listen: Duration,
) -> Result<(), Error> {
    let (source, _) = following::connect(client, chain, book).await?;
    let mut events = source.subscribe();
    let mut depth = OrderBook::subscribe(Arc::clone(&source), vec![market], 5);
    let first = depth.next().await?;
    println!(
        "market #{market} at block {}: {} bid and {} ask levels",
        first.view.block,
        first.depth.bids.len(),
        first.depth.asks.len()
    );
    let end = tokio::time::Instant::now() + listen;
    loop {
        tokio::select! {
            () = tokio::time::sleep_until(end) => break,
            event = events.recv() => match event? {
                SourceEvent::Block { number, hash, output } => println!(
                    "block {number} {hash}: {} takes, {} fills, {} book transfers",
                    output.rows.takes.len(),
                    output.rows.fills.len(),
                    output.transfers.len()
                ),
                SourceEvent::Rollback { to_block, .. } => println!("rolled back to block {to_block}"),
                SourceEvent::Finalized { block } => println!("finalized up to block {block}"),
                SourceEvent::Reloading { block, reason, .. } => println!("reloading, block {block} still read: {reason}"),
                SourceEvent::Reloaded { generation, block } => {
                    println!("reloaded: generation {generation} at block {block}; drop what was derived before");
                }
                // An event a later version adds.
                _ => {}
            },
            update = depth.next() => {
                let update = update?;
                println!(
                    "market #{market} at block {}: {} bid and {} ask levels",
                    update.view.block,
                    update.depth.bids.len(),
                    update.depth.asks.len()
                );
            }
        }
    }
    drop(depth);
    following::stop(source).await;
    Ok(())
}
