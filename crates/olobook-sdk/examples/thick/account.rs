//! Thick mode, an address's account computed from the followed state: its balances per token (ALGORITHMS.md 7: what
//! its orders lock, what it can claim, its book balance), its own and its Broker clones', and its live orders.
//!
//! ```text
//! OLO_ADDRESS=0x… cargo run -p olobook-sdk --example thick_account
//! ```
//!
//! Environment: `OLO_ADDRESS` (default the owner of a resting order), `OLO_INDEXER` (default
//! `http://127.0.0.1:8080`), `OLO_API_KEY` (the service's key, if it requires one), `OLO_CHAIN` (default 1),
//! `OLO_BOOK` (default the chain's deployment).

#![expect(clippy::print_stdout, reason = "an example prints what it reads")]

#[path = "../endpoints/mod.rs"]
mod endpoints;
#[path = "../following/mod.rs"]
mod following;

use alloy_primitives::Address;
use endpoints::Error;
use olobook_core::derived::balances::balances;
use olobook_core::state::{DeploymentState, OrderKey};
use olobook_sdk::indexer::IndexerClient;

#[tokio::main]
async fn main() -> Result<(), Error> {
    let chain = endpoints::chain()?;
    let client = IndexerClient::new(
        endpoints::url("OLO_INDEXER", "http://127.0.0.1:8080")?,
        chain.to_string(),
        endpoints::var("OLO_API_KEY"),
    )?;
    let book = endpoints::var("OLO_BOOK").map(|b| b.parse()).transpose()?;
    let owner = endpoints::var("OLO_ADDRESS")
        .map(|a| a.parse())
        .transpose()?;
    run(client, chain, book, owner).await
}

/// One live order: its market, side, tick and open base wei.
fn describe(state: &DeploymentState, key: &OrderKey) -> String {
    match key {
        OrderKey::Pool(at) => state.book().position(*at).map_or_else(
            || format!("market {} pool order gone", key.market()),
            |o| {
                let side = if o.is_bid { "bid" } else { "ask" };
                format!(
                    "market {} {side} at tick {}: {} base wei open",
                    key.market(),
                    o.tick,
                    o.open
                )
            },
        ),
        OrderKey::Batch((market, version, _, slot), index) => {
            format!("market {market} version {version} batch slot {slot} sub-order {index}")
        }
    }
}

/// Shows the owner's balances and live orders (`owner`, or the owner of a resting order).
pub(crate) async fn run(
    client: IndexerClient,
    chain: u64,
    book: Option<Address>,
    owner: Option<Address>,
) -> Result<(), Error> {
    let (source, _) = following::connect(client, chain, book).await?;
    let owner = match owner {
        Some(owner) => owner,
        None => source
            .read(|s| s.book().positions().next().map(|(_, o)| o.owner))?
            .ok_or("no resting order")?,
    };
    let (rows, orders) = source.read(|s| {
        let symbol = |token| {
            let t = s.book().token(token);
            t.and_then(|t| t.symbol.clone())
                .unwrap_or_else(|| format!("token {token}"))
        };
        let rows = balances(s, owner).map(|rows| {
            rows.into_iter()
                .map(|b| (symbol(b.token), b))
                .collect::<Vec<_>>()
        });
        let orders: Vec<String> = s.owned(owner).map(|k| describe(s, k)).collect();
        (rows, orders)
    })?;
    println!("{owner}");
    for (symbol, b) in rows? {
        // The book balance is the chain's, read by the service: none until it has read it.
        let book = b.book.map_or_else(|| "-".to_owned(), |v| v.to_string());
        println!(
            "  {symbol:<8} book {book:>26}  claimable {:>24}  locked {:>26}",
            b.claimable, b.locked
        );
    }
    println!("{} live orders", orders.len());
    for order in orders.iter().take(10) {
        println!("  {order}");
    }
    following::stop(source).await;
    Ok(())
}
