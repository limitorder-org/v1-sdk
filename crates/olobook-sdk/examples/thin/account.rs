//! Thin mode, an address's account (BACKEND_API 4.3, 5.1): `account`, its balances per token (the wallet's, the
//! book's, what it can claim and what its orders lock), and `openOrders`.
//!
//! ```text
//! OLO_ADDRESS=0x… cargo run -p olobook-sdk --example thin_account
//! ```
//!
//! Environment: `OLO_ADDRESS` (required: any address), `OLO_API` (default `https://api.limitorder.org`), `OLO_CHAIN`
//! (1, 4663 or 8453; default 1).

#![expect(clippy::print_stdout, reason = "an example prints what it reads")]

#[path = "../endpoints/mod.rs"]
mod endpoints;

use alloy_primitives::Address;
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
    let address: Address = endpoints::var("OLO_ADDRESS")
        .ok_or("set OLO_ADDRESS")?
        .parse()?;
    run(&api, address).await
}

/// A JSON string, or `-`.
fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("-")
}

/// Shows the address's balances and its open orders (the first 100).
pub(crate) async fn run(api: &BackendSource, address: Address) -> Result<(), Error> {
    let account = api.account(address, None).await?;
    println!("{address} at block {}", account["view"]["block"]);
    for b in account["balances"].as_array().into_iter().flatten() {
        println!(
            "  {:<8} wallet {:>26}  book {:>26}  claimable {:>22}  locked {:>22}",
            text(&b["symbol"]),
            text(&b["wallet"]["amount"]),
            text(&b["book"]),
            text(&b["claimable"]),
            text(&b["locked"])
        );
    }
    let open = api.open_orders(address, None).await?;
    let orders = open["orders"].as_array().map_or(&[][..], Vec::as_slice);
    println!(
        "{} open orders as of block {}",
        orders.len(),
        open["asOfBlock"]
    );
    for o in orders {
        println!(
            "  market {} {:<4} {} base wei at {} (tick {}), {} filled, {}",
            o["marketId"],
            text(&o["side"]),
            text(&o["origQty"]),
            text(&o["price"]),
            o["tick"],
            text(&o["executedQty"]),
            text(&o["status"])
        );
    }
    Ok(())
}
