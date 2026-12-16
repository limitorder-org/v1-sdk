//! Thick mode, the markets and one market's book, computed from the followed state (BACKEND_API 2, `GET depth`;
//! ALGORITHMS.md 1.3), and its latest fills, read from the service's history (IS API 5.2). Klines are the backend's
//! (BACKEND_API 2): the indexing service serves fills, which a thick client turns into candles itself.
//!
//! ```text
//! cargo run -p olobook-sdk --example thick_book
//! ```
//!
//! Environment: `OLO_INDEXER` (default `http://127.0.0.1:8080`), `OLO_API_KEY` (the service's key, if it requires
//! one), `OLO_CHAIN` (default 1), `OLO_BOOK` (default the chain's deployment), `OLO_MARKET` (a market id; default the
//! first market with bids).

#![expect(clippy::print_stdout, reason = "an example prints what it reads")]

#[path = "../endpoints/mod.rs"]
mod endpoints;
#[path = "../following/mod.rs"]
mod following;

use std::sync::Arc;

use alloy_primitives::Address;
use endpoints::Error;
use olobook_core::protocol::grid::price;
use olobook_core::protocol::ids::{MarketId, Tick, TokenId};
use olobook_core::state::DeploymentState;
use olobook_sdk::indexer::IndexerClient;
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
    let market = endpoints::var("OLO_MARKET")
        .map(|m| m.parse().map(MarketId))
        .transpose()?;
    run(client, chain, book, market).await
}

/// A token's symbol, or its id.
fn symbol(state: &DeploymentState, token: TokenId) -> String {
    let symbol = state.book().token(token).and_then(|t| t.symbol.clone());
    symbol.unwrap_or_else(|| format!("token {token}"))
}

/// A tick's price, `mantissa × 10^(decade − 43)` quote wei per base wei (OLO_INDEXING 1.2).
fn show(tick: Tick) -> String {
    let p = price(tick);
    format!("{}e{} quote/base wei", p.mantissa, i64::from(p.decade) - 43)
}

/// Lists the markets, shows a market's five best levels a side and its five latest fills.
pub(crate) async fn run(
    client: IndexerClient,
    chain: u64,
    book: Option<Address>,
    market: Option<MarketId>,
) -> Result<(), Error> {
    let (source, _) = following::connect(client, chain, book).await?;
    let markets: Vec<(MarketId, String, u32)> = source.read(|s| {
        s.book()
            .markets()
            .map(|(id, m)| {
                (
                    *id,
                    format!("{}-{}", symbol(s, m.base_id), symbol(s, m.quote_id)),
                    m.spacing,
                )
            })
            .collect()
    })?;
    for (id, name, spacing) in &markets {
        println!("  #{id:<3} {name:<14} maker tick spacing {spacing}");
    }
    let mut chosen = None;
    for (id, name, _) in &markets {
        let depth = OrderBook::subscribe(Arc::clone(&source), vec![*id], 5).current()?;
        if market.map_or(!depth.depth.bids.is_empty(), |m| m == *id) {
            chosen = Some((*id, name.clone(), depth));
            break;
        }
    }
    let (id, name, update) = chosen.ok_or("no such market")?;
    println!("market #{id} {name} at block {}", update.view.block);
    for (tick, base) in update.depth.asks.iter().rev() {
        println!("  ask {} (tick {tick}) base wei {base}", show(*tick));
    }
    for (tick, base) in &update.depth.bids {
        println!("  bid {} (tick {tick}) base wei {base}", show(*tick));
    }
    let query = [("market", id.to_string()), ("limit", "5".to_owned())];
    let (meta, fills) = source.api().read("fills", &query, None).await?;
    println!(
        "latest fills, as of the service's block {}",
        meta.synced_block
    );
    for f in fills["fills"].as_array().into_iter().flatten() {
        println!(
            "  block {} a {} filled: {} base wei at tick {}",
            f["block"],
            f["side"].as_str().unwrap_or("-"),
            f["base"].as_str().unwrap_or("-"),
            f["tick"]
        );
    }
    following::stop(source).await;
    Ok(())
}
