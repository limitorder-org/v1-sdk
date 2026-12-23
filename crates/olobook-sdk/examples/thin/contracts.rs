//! Thin mode, a chain's contracts as the backend lists them (BACKEND_API 1.1, `/v1/info`), checked on your node and
//! printed as the environment `thin_order` reads, for you to compare with the developer docs (Supported networks,
//! <https://docs.limitorder.org/resources/supported-networks>) and then set in your own configuration.
//!
//! ```text
//! RPC_URL=https://… cargo run -p olobook-sdk --example thin_contracts
//! ```
//!
//! The checks before signing hold every build to the contracts your configuration names, never to the backend's
//! answer (TRANSACTIONS 5), so this is discovery, run once: write what it prints into your configuration after you have
//! compared it. Your node checks what it can: the chain, the book's code, that the router and the Broker factory serve
//! the book, and that the router's WETH is the book's token of the id listed. A backend that lies can still list a
//! router of its own that names the real book, which is why you compare.
//!
//! Environment: `RPC_URL` (required: the chain's JSON-RPC), `OLO_API` (default `https://api.limitorder.org`),
//! `OLO_CHAIN` (1, 56, 4663 or 8453; default 1).

#![expect(clippy::print_stdout, reason = "an example prints what it finds")]

#[path = "../endpoints/mod.rs"]
mod endpoints;

use endpoints::Error;
use olobook_sdk::backend::BackendSource;
use olobook_sdk::rpc::Rpc;

/// Where the developer docs list each chain's contracts.
const SUPPORTED_NETWORKS: &str = "https://docs.limitorder.org/resources/supported-networks";

#[tokio::main]
async fn main() -> Result<(), Error> {
    let chain = endpoints::chain()?;
    let api = BackendSource::new(
        endpoints::url("OLO_API", "https://api.limitorder.org")?,
        chain.to_string(),
    )?;
    let node = endpoints::var("RPC_URL").ok_or("set RPC_URL: the contracts are checked on it")?;
    let rpc = Rpc::new(url::Url::parse(&node)?)?;
    println!("{}", run(&api, &rpc).await?);
    Ok(())
}

/// The chain's contracts, found and checked, as the lines of `thin_order`'s environment.
pub(crate) async fn run(api: &BackendSource, rpc: &Rpc) -> Result<String, Error> {
    let found = api.discover_contracts(rpc).await?;
    let mut lines = vec![
        format!(
            "# chain {}: the backend's list, checked on your node; compare it with {SUPPORTED_NETWORKS}",
            found.chain_id
        ),
        format!("OLO_BOOK={:#x}", found.book),
    ];
    if let Some(router) = found.router {
        lines.push(format!("OLO_ROUTER={router:#x}"));
    }
    if let Some(factory) = found.broker_factory {
        lines.push(format!("OLO_BROKER_FACTORY={factory:#x}"));
    }
    if let Some(factory) = found.flip_factory {
        lines.push(format!("OLO_FLIP_FACTORY={factory:#x}"));
    }
    if let Some((_, id)) = found.weth {
        lines.push(format!("OLO_WETH_ID={id}"));
    }
    Ok(lines.join("\n"))
}
