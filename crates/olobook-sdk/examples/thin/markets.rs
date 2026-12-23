//! Thin mode, the markets a backend serves and one market's day and book (BACKEND_API 1.3, 2): `exchangeInfo`, its
//! markets and the book's listing settings, then the market's 24-hour ticker and its `depth`, its JIT levels apart, each
//! read at the backend's view, the block it answers from.
//!
//! ```text
//! cargo run -p olobook-sdk --example thin_markets
//! ```
//!
//! Environment: `OLO_API` (default `https://api.limitorder.org`), `OLO_CHAIN` (1, 56, 4663 or 8453; default 1),
//! `OLO_MARKET` (a market id; default the first default market).

#![expect(clippy::print_stdout, reason = "an example prints what it reads")]

#[path = "../endpoints/mod.rs"]
mod endpoints;

use endpoints::Error;
use olobook_core::protocol::ids::MarketId;
use olobook_sdk::backend::BackendSource;
use olobook_sdk::backend::types::{DepthQuery, Level, MarketPage};

#[tokio::main]
async fn main() -> Result<(), Error> {
    let chain = endpoints::chain()?;
    let api = BackendSource::new(
        endpoints::url("OLO_API", "https://api.limitorder.org")?,
        chain.to_string(),
    )?;
    let market = endpoints::var("OLO_MARKET")
        .map(|m| m.parse().map(MarketId))
        .transpose()?;
    run(&api, market).await
}

/// A price, or `-` when a token's decimals are unknown.
fn shown(price: Option<&str>) -> &str {
    price.unwrap_or("-")
}

/// Lists the markets, then shows a market's day and its five best levels a side.
pub(crate) async fn run(api: &BackendSource, market: Option<MarketId>) -> Result<(), Error> {
    let info = api
        .exchange_info(false, MarketPage::default(), None)
        .await?;
    let markets = &info.value.markets;
    println!("{} markets at block {}", markets.len(), info.view.block);
    for m in markets {
        println!(
            "  #{:<3} {:<14} version {:<2} fee {:>6} ppm  minQuote {:>12}{}",
            m.market_id,
            m.symbol,
            m.version,
            m.fee_ppm,
            m.min_quote,
            if m.default { "  default" } else { "" }
        );
    }
    if let Some(last) = info.value.next {
        println!("  more markets follow #{last}: read them with `after` set to it");
    }
    if let Some(l) = &info.value.listing {
        println!(
            "a listing pays {} wei; fee floor {} ppm, maker share {} bps",
            l.fee, l.fee_floor_ppm, l.maker_bps
        );
    }
    let chosen = markets
        .iter()
        .find(|m| market.map_or(m.default, |id| m.market_id == id))
        .ok_or("no such market on the first page")?;
    let id = chosen.market_id;
    let day = api.ticker_24hr(id, None).await?.value;
    println!(
        "market #{id} {}: last {}, {} takes in 24 h, {} quote wei",
        chosen.symbol,
        shown(day.last_price.as_deref()),
        day.count,
        day.quote_volume
    );
    // Read at or above the block the markets were read at, so the book is never older (BACKEND_API 1.4).
    let five = DepthQuery {
        limit: Some(5),
        ..DepthQuery::default()
    };
    let depth = api.depth(id, five, Some(info.view.block)).await?;
    println!("its book at block {}", depth.view.block);
    show("ask", &depth.value.asks);
    show("bid", &depth.value.bids);
    // The JIT levels are in no book: only a take from the wallet that carries the flip fills them (BACKEND_API 2, 3.3).
    show("JIT ask", &depth.value.jit_asks);
    show("JIT bid", &depth.value.jit_bids);
    Ok(())
}

/// Prints a side's levels, a book's or JIT levels.
fn show<O>(side: &str, levels: &[Level<O>]) {
    for level in levels {
        println!(
            "  {side} {} (tick {}) base wei {}",
            shown(level.price.as_deref()),
            level.tick,
            level.base
        );
    }
}
