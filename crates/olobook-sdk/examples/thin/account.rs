//! Thin mode, an address's account (BACKEND_API 4.3, 5.1, 5.3): `account`, its balances per token (the wallet's, the
//! book's, what it can claim and what its orders lock), `openOrders`, and `brokers`, its Broker clones.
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

use alloy_primitives::{Address, U256};
use endpoints::Error;
use olobook_sdk::backend::BackendSource;
use olobook_sdk::backend::types::{Anchored, OrderPage};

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

/// An amount, or `-` where there is none.
fn shown(amount: Option<U256>) -> String {
    amount.map_or_else(|| "-".to_owned(), |a| a.to_string())
}

/// Shows the address's balances, its open orders (the first 100) and its Broker clones.
pub(crate) async fn run(api: &BackendSource, address: Address) -> Result<(), Error> {
    let account = api.account(address, None).await?;
    println!("{address} at block {}", account.view.block);
    for b in &account.value.balances {
        println!(
            "  {:<8} wallet {:>26}  book {:>26}  claimable {:>22}  locked {:>22}",
            b.symbol.as_deref().unwrap_or("-"),
            shown(b.wallet.map(|w: Anchored| w.amount)),
            shown(b.book),
            shown(b.claimable),
            shown(b.locked)
        );
    }
    let open = api.open_orders(address, OrderPage::default(), None).await?;
    println!(
        "{} open orders as of block {}",
        open.orders.len(),
        open.as_of_block
    );
    for o in &open.orders {
        println!(
            "  market {} {:?} {} base wei at {} (tick {}), {} filled, {:?}",
            o.market_id,
            o.side,
            shown(o.orig_qty),
            o.price.as_deref().unwrap_or("-"),
            o.tick,
            o.executed_qty,
            o.status
        );
    }
    let brokers = api.brokers(address, None).await?.value;
    println!(
        "{} Broker clones as of block {}",
        brokers.brokers.len(),
        brokers.as_of_block
    );
    for b in &brokers.brokers {
        println!(
            "  {} {}, {} delegates, flip strategy {}",
            b.clone,
            if b.paused { "paused" } else { "active" },
            b.delegates.len(),
            b.strategy
                .map_or_else(|| "none".to_owned(), |s| s.address.to_string())
        );
    }
    Ok(())
}
