//! Thin mode, a market's latest trades and candles (BACKEND_API 2): `trades` and `klines`, which the typed client reads
//! through its `get`.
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
use olobook_sdk::backend::BackendSource;
use serde_json::Value;

#[tokio::main]
async fn main() -> Result<(), Error> {
    let chain = endpoints::chain()?;
    let api = BackendSource::new(
        endpoints::url("OLO_API", "https://api.limitorder.org")?,
        chain.to_string(),
    )?;
    let market: u32 = endpoints::var("OLO_MARKET")
        .unwrap_or_else(|| "1".to_owned())
        .parse()?;
    let interval = endpoints::var("OLO_INTERVAL").unwrap_or_else(|| "1h".to_owned());
    run(&api, market, &interval).await
}

/// A JSON string, or `-`.
fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("-")
}

/// Shows the market's five latest trades and five latest candles of `interval`.
pub(crate) async fn run(api: &BackendSource, market: u32, interval: &str) -> Result<(), Error> {
    let query = [("marketId", market.to_string()), ("limit", "5".to_owned())];
    let trades = api.get("trades", &query, None).await?;
    println!(
        "market #{market}: latest trades as of block {}",
        trades["asOfBlock"]
    );
    for t in trades["trades"].as_array().into_iter().flatten() {
        // The order filled was a bid: the taker sold.
        let side = if t["isBuyerMaker"] == true {
            "sell"
        } else {
            "buy"
        };
        println!(
            "  {} {side:<4} {} base wei at {} (tick {})",
            text(&t["id"]),
            text(&t["base"]),
            text(&t["price"]),
            t["tick"]
        );
    }
    let query = [
        ("marketId", market.to_string()),
        ("interval", interval.to_owned()),
        ("limit", "5".to_owned()),
    ];
    let klines = api.get("klines", &query, None).await?;
    println!("{interval} candles as of block {}", klines["asOfBlock"]);
    for k in klines["klines"].as_array().into_iter().flatten() {
        // [openTime, open, high, low, close, baseVolume, closeTime, quoteVolume, trades]
        println!(
            "  open time {} open {} high {} low {} close {} trades {}",
            k[0],
            text(&k[1]),
            text(&k[2]),
            text(&k[3]),
            text(&k[4]),
            k[8]
        );
    }
    Ok(())
}
