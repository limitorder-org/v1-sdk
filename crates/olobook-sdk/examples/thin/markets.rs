//! Thin mode, the markets a backend serves and one market's book (BACKEND_API 1.3, 2): `exchangeInfo`, then `depth`,
//! each read at the backend's view, the block it answers from.
//!
//! ```text
//! cargo run -p olobook-sdk --example thin_markets
//! ```
//!
//! Environment: `OLO_API` (default `https://api.limitorder.org`), `OLO_CHAIN` (1, 4663 or 8453; default 1),
//! `OLO_MARKET` (a market id; default the first default market).

#![expect(clippy::print_stdout, reason = "an example prints what it reads")]

#[path = "../endpoints/mod.rs"]
mod endpoints;

use endpoints::Error;
use olobook_sdk::backend::BackendSource;
use serde_json::Value;

#[tokio::main]
async fn main() -> Result<(), Error> {
    let chain = endpoints::chain()?;
    let api = BackendSource::new(
        endpoints::url("OLO_API", "https://api.limitorder.org")?,
        chain.to_string(),
    )?;
    run(&api, endpoints::var("OLO_MARKET")).await
}

/// A JSON string, or `-`.
fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("-")
}

/// Lists the markets, then shows a market's five best levels a side.
pub(crate) async fn run(api: &BackendSource, market: Option<String>) -> Result<(), Error> {
    let info = api.exchange_info().await?;
    let markets = info["markets"].as_array().ok_or("no markets")?;
    println!(
        "{} markets at block {}",
        markets.len(),
        info["view"]["block"]
    );
    for m in markets {
        println!(
            "  #{:<3} {:<14} version {:<2} fee {:>6} ppm  minQuote {:>12}{}",
            m["marketId"],
            text(&m["symbol"]),
            m["version"],
            m["feePpm"],
            text(&m["minQuote"]),
            if m["default"] == true {
                "  default"
            } else {
                ""
            }
        );
    }
    let chosen = markets
        .iter()
        .find(|m| match &market {
            Some(id) => m["marketId"].as_u64().map(|n| n.to_string()).as_ref() == Some(id),
            None => m["default"] == true,
        })
        .ok_or("no such market")?;
    let id = u32::try_from(chosen["marketId"].as_u64().ok_or("no market id")?)?;
    let depth = api.depth(id, 5, false, None).await?;
    println!(
        "market #{id} {} at block {}",
        text(&chosen["symbol"]),
        depth["view"]["block"]
    );
    for (side, levels) in [("ask", &depth["asks"]), ("bid", &depth["bids"])] {
        for level in levels.as_array().into_iter().flatten() {
            println!(
                "  {side} {} (tick {}) base wei {}",
                text(&level[0]),
                level[1],
                text(&level[2])
            );
        }
    }
    Ok(())
}
