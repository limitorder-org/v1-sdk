//! Thin mode, an order built by the backend and checked by the SDK (BACKEND_API 3.5, 3.6; TRANSACTIONS 5): a small
//! LIMIT_MAKER bid at half the best bid's price (`../orders/mod.rs`). The backend's build is never trusted: the SDK
//! checks its transactions against the bounds the user confirmed, on facts it reads from its own node.
//!
//! ```text
//! export OLO_BOOK=0x… OLO_ROUTER=0x… RPC_URL=https://…
//! cargo run -p olobook-sdk --example thin_order                       # build and check only
//! PRIVATE_KEY=… cargo run -p olobook-sdk --example thin_order -- --send
//! ```
//!
//! The checks hold every transaction to the chain's contracts as the SDK's own configuration names them, never to
//! what a build names, so the example takes them from its environment: the book and the router of the chain, as the
//! developer docs list them (Supported networks, <https://docs.limitorder.org/resources/supported-networks>).
//! `thin_contracts` prints the backend's list of them, checked on your node, in this environment's names, to compare
//! with the docs before you set them.
//!
//! Nothing is signed or sent without `--send`. With it, the order is placed on the chain (mainnet: real funds, its
//! approval first if the wallet needs one) and cancelled right after, back to the wallet.
//!
//! Environment: `OLO_BOOK` and `OLO_ROUTER` (required: the chain's book and router), `OLO_BROKER_FACTORY` (its Broker
//! factory, optional), `OLO_FLIP_FACTORY` (its FlipStrategyFactory, optional here: an amend through a Broker clone
//! needs it), `OLO_WETH_ID` (the book's id of the router's WETH, optional), `RPC_URL` (required: the chain's JSON-RPC,
//! which the checks read), `OLO_API` (default `https://api.limitorder.org`), `OLO_CHAIN` (1, 56, 4663 or 8453; default
//! 1), `OLO_MARKET` (a market id; default the first default market), `PRIVATE_KEY` (with `--send` only).

#![expect(clippy::print_stdout, reason = "an example prints what it does")]

#[path = "../endpoints/mod.rs"]
mod endpoints;
#[path = "../orders/mod.rs"]
mod orders;

use alloy_primitives::{Address, U256};
use endpoints::Error;
use olobook_core::protocol::ids::{MarketId, Tick, TokenId};
use olobook_core::protocol::intent::{ConfirmedBounds, Side};
use olobook_sdk::backend::BackendSource;
use olobook_sdk::backend::types::{DepthQuery, MarketPage};
use olobook_sdk::facts::ChainConfig;
use olobook_sdk::rpc::Rpc;
use olobook_sdk::signer::Signer;
use olobook_sdk::trade::{Client, Mode};
use std::collections::BTreeSet;

/// Where the developer docs list each chain's contracts.
const SUPPORTED_NETWORKS: &str = "https://docs.limitorder.org/resources/supported-networks";

#[tokio::main]
async fn main() -> Result<(), Error> {
    let chain = endpoints::chain()?;
    let api = BackendSource::new(
        endpoints::url("OLO_API", "https://api.limitorder.org")?,
        chain.to_string(),
    )?;
    let node = endpoints::var("RPC_URL").ok_or("set RPC_URL: the checks read the chain")?;
    let rpc = Rpc::new(url::Url::parse(&node)?)?;
    let market = endpoints::var("OLO_MARKET")
        .map(|m| m.parse())
        .transpose()?;
    let config = contracts(chain, endpoints::var)?;
    run(api, rpc, config, market, orders::sender()?).await
}

/// The SDK's configuration of `chain` (TRANSACTIONS 5): its book, router, Broker factory and FlipStrategyFactory from
/// `OLO_BOOK`, `OLO_ROUTER`, `OLO_BROKER_FACTORY` and `OLO_FLIP_FACTORY` as `var` reads them, the first two required, and
/// WETH's id from `OLO_WETH_ID`.
pub(crate) fn contracts(
    chain: u64,
    var: impl Fn(&str) -> Option<String>,
) -> Result<ChainConfig, Error> {
    let address = |name: &str| -> Result<Option<Address>, Error> {
        Ok(var(name).map(|a| a.parse()).transpose()?)
    };
    let missing = |name: &str| {
        format!(
            "set {name} to chain {chain}'s contract, as the developer docs list it ({SUPPORTED_NETWORKS}); thin_contracts prints the backend's list, checked on your node"
        )
    };
    Ok(ChainConfig {
        chain_id: chain,
        book: address("OLO_BOOK")?.ok_or_else(|| missing("OLO_BOOK"))?,
        router: address("OLO_ROUTER")?.ok_or_else(|| missing("OLO_ROUTER"))?,
        broker_factory: address("OLO_BROKER_FACTORY")?,
        flip_factory: address("OLO_FLIP_FACTORY")?,
        weth: var("OLO_WETH_ID")
            .map(|id| id.parse().map(TokenId))
            .transpose()?,
        // A LIMIT_MAKER has no minOut to refuse on a fee-on-transfer token.
        fee_on_transfer: BTreeSet::new(),
    })
}

/// The market (`market`, or the first default one): its id, maker tick spacing and minQuote.
async fn listing(api: &BackendSource, market: Option<u32>) -> Result<(u32, u32, U256), Error> {
    let info = api
        .exchange_info(false, MarketPage::default(), None)
        .await?;
    let m = info
        .value
        .markets
        .into_iter()
        .find(|m| market.map_or(m.default, |id| m.market_id == MarketId(id)))
        .ok_or("no such market on the first page")?;
    println!("market #{} {}", m.market_id, m.symbol);
    Ok((m.market_id.0, m.tick_spacing, m.min_quote))
}

/// The best bid's tick, or the best ask's when there is no bid.
async fn best(api: &BackendSource, market: u32) -> Result<Tick, Error> {
    let five = DepthQuery {
        limit: Some(5),
        ..DepthQuery::default()
    };
    let depth = api.depth(MarketId(market), five, None).await?.value;
    let first = depth.bids.first().or_else(|| depth.asks.first());
    Ok(first.ok_or("the book is empty")?.tick)
}

/// Builds the order, checks it, and with a signer places and cancels it.
pub(crate) async fn run<S: Signer>(
    api: BackendSource,
    rpc: Rpc,
    config: ChainConfig,
    market: Option<u32>,
    signer: Option<S>,
) -> Result<(), Error> {
    let (id, spacing, min_quote) = listing(&api, market).await?;
    let tick = orders::far_below(best(&api, id).await?, spacing);
    let quantity = orders::size(min_quote, tick)?;
    let client = Client::new(Mode::Thin { backend: api }, rpc, config);
    let from = signer
        .as_ref()
        .map_or(orders::BUILD_ONLY_FROM, Signer::address);
    let intent = client
        .maker()
        .order(from, MarketId(id), Side::Buy, quantity, true);
    // The bound the user confirms: the order rests at this tick, never another.
    let bounds = ConfirmedBounds {
        limit_tick: Some(tick),
        ..ConfirmedBounds::default()
    };
    println!("LIMIT_MAKER bid of {quantity} base wei at tick {tick} from {from}");
    let txs = client.prepare(&intent, &bounds, None).await?; // POST order/build
    for tx in &txs {
        println!(
            "  {:?} to {} value {}, {} bytes of data",
            tx.kind,
            tx.to,
            tx.value,
            tx.data.len()
        );
    }
    orders::check(&client, &intent, &bounds, &txs).await?;
    match signer {
        Some(signer) => orders::place_and_cancel(&client, &signer, intent, bounds).await,
        None => {
            println!("built and checked; nothing signed (add --send to place and cancel it)");
            Ok(())
        }
    }
}
