//! Thin mode, a market's latest trades and candles (BACKEND_API 2): `trades` and `klines`.
//!
//! ```text
//! cargo run -p olobook-sdk --example thin_trades
//! ```
//!
//! Environment: `OLO_API` (default `https://api.limitorder.org`), `OLO_CHAIN` (1, 4663 or 8453; default 1),
//! `OLO_MARKET` (a market id; default 1), `OLO_INTERVAL` (`1m`, `5m`, `15m`, `1h`, `4h` or `1d`; default `1h`).

#![expect(clippy::print_stdout, reason = "an example prints what it reads")]

#[path = "../endpoints/mod.rs"]
mod endpoints;

use endpoints::Error;
use olobook_core::protocol::ids::MarketId;
use olobook_sdk::backend::BackendSource;
use olobook_sdk::backend::types::{Interval, KlineRange, TradesQuery};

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
    let interval: Interval = endpoints::var("OLO_INTERVAL")
        .unwrap_or_else(|| "1h".to_owned())
        .parse()?;
    run(&api, market, interval).await
}

/// A price, or `-` when a token's decimals are unknown.
fn shown(price: Option<&str>) -> &str {
    price.unwrap_or("-")
}

/// Shows the market's five latest trades and five latest candles of `interval`.
pub(crate) async fn run(
    api: &BackendSource,
    market: MarketId,
    interval: Interval,
) -> Result<(), Error> {
    let newest = TradesQuery {
        market: Some(market),
        limit: Some(5),
        ..TradesQuery::default()
    };
    let trades = api.trades(newest, None).await?;
    println!(
        "market #{market}: latest trades as of block {}",
        trades.as_of_block
    );
    for t in &trades.trades {
        // The order filled was a bid: the taker sold.
        let side = if t.is_buyer_maker { "sell" } else { "buy" };
        let taker = t.taker.map_or_else(|| "-".to_owned(), |a| a.to_string());
        println!(
            "  {} {side:<4} {} base wei at {} (tick {}) by {taker}",
            t.id,
            t.base,
            shown(t.price.as_deref()),
            t.tick
        );
    }
    let latest = KlineRange {
        limit: Some(5),
        ..KlineRange::default()
    };
    let klines = api.klines(market, interval, latest, None).await?;
    let as_of = klines
        .as_of_block
        .map_or_else(|| "none yet".to_owned(), |b| b.to_string());
    println!("{} candles as of block {as_of}", interval.as_str());
    for k in &klines.klines {
        println!(
            "  open time {} open {} high {} low {} close {} trades {}",
            k.open_time,
            shown(k.open.as_deref()),
            shown(k.high.as_deref()),
            shown(k.low.as_deref()),
            shown(k.close.as_deref()),
            k.trades
        );
    }
    Ok(())
}
