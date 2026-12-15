//! Thick mode, an order built by the engine on the followed state and checked by the SDK (TRANSACTIONS 1-5): a small
//! LIMIT_MAKER bid at half the best bid's price (`../orders/mod.rs`). The approval it needs comes from the allowance
//! the SDK reads on its own node, and the same checks as in thin mode run before anything could be signed.
//!
//! ```text
//! cargo run -p olobook-sdk --example thick_order                                 # build and check only
//! PRIVATE_KEY=… cargo run -p olobook-sdk --example thick_order -- --send
//! ```
//!
//! Nothing is signed or sent without `--send`. With it, the order is placed on the chain (mainnet: real funds, its
//! approval first if the wallet needs one) and cancelled once the followed state holds it, back to the wallet.
//!
//! Environment: `OLO_INDEXER` (default `http://127.0.0.1:8080`), `OLO_API_KEY` (the service's key, if it requires
//! one), `OLO_CHAIN` (default 1), `OLO_BOOK` (default the chain's deployment), `OLO_MARKET` (a market id; default the
//! first market with bids), `RPC_URL` (the chain's JSON-RPC; default `http://127.0.0.1:8545`), `PRIVATE_KEY` (with
//! `--send` only).

#![expect(clippy::print_stdout, reason = "an example prints what it does")]

#[path = "../endpoints/mod.rs"]
mod endpoints;
#[path = "../following/mod.rs"]
mod following;
#[path = "../orders/mod.rs"]
mod orders;

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use alloy_primitives::{Address, U256, address};
use endpoints::Error;
use olobook_core::engine::build::BuildContext;
use olobook_core::protocol::ids::{MarketId, Tick};
use olobook_core::protocol::intent::{ConfirmedBounds, Side};
use olobook_sdk::facts::ChainConfig;
use olobook_sdk::indexer::{IndexerClient, IndexerSource};
use olobook_sdk::rpc::Rpc;
use olobook_sdk::signer::{LocalSigner, Signer};
use olobook_sdk::trade::{Client, Mode, OrderBook};

/// Tokens that refuse to change a non-zero allowance, whose approve the client precedes with an approve of 0
/// (TRANSACTIONS 4, "Reset first"): Ethereum's USDT. A thick client names them itself.
const APPROVE_RESET: [Address; 1] = [address!("dac17f958d2ee523a2206206994597c13d831ec7")];

#[tokio::main]
async fn main() -> Result<(), Error> {
    let chain = endpoints::chain()?;
    let client = IndexerClient::new(
        endpoints::url("OLO_INDEXER", "http://127.0.0.1:8080")?,
        chain.to_string(),
        endpoints::var("OLO_API_KEY"),
    )?;
    let rpc = Rpc::new(endpoints::url("RPC_URL", "http://127.0.0.1:8545")?)?;
    let book = endpoints::var("OLO_BOOK").map(|b| b.parse()).transpose()?;
    let market = endpoints::var("OLO_MARKET")
        .map(|m| m.parse().map(MarketId))
        .transpose()?;
    run((client, rpc), chain, (book, market), orders::sender()?).await
}

/// The market (`market`, or the first with bids): its id, maker tick spacing, minQuote and best bid.
fn listing(
    source: &Arc<IndexerSource>,
    market: Option<MarketId>,
) -> Result<(MarketId, u32, U256, Tick), Error> {
    let markets: Vec<_> = source.read(|s| {
        s.book()
            .markets()
            .map(|(id, m)| (*id, m.spacing, m.min_quote))
            .collect()
    })?;
    for (id, spacing, min_quote) in markets {
        if market.is_some_and(|m| m != id) {
            continue;
        }
        let depth = OrderBook::subscribe(Arc::clone(source), vec![id], 1).current()?;
        if let Some((best, _)) = depth.depth.bids.first() {
            return Ok((id, spacing, min_quote, *best));
        }
    }
    Err("no market with a bid".into())
}

/// Builds the order on the followed state, checks it, and with a signer places and cancels it.
pub(crate) async fn run(
    (client, rpc): (IndexerClient, Rpc),
    chain: u64,
    (book, market): (Option<Address>, Option<MarketId>),
    signer: Option<LocalSigner>,
) -> Result<(), Error> {
    let (source, deployment) = following::connect(client, chain, book).await?;
    let (id, spacing, min_quote, best) = listing(&source, market)?;
    let tick = orders::far_below(best, spacing);
    let quantity = orders::size(min_quote, tick)?;
    let router = deployment.router.ok_or("the deployment has no router")?;
    let ctx = BuildContext {
        book: deployment.book,
        router,
        weth: None,
        fee_on_transfer: BTreeSet::new(),
        // The engine's position draws take their seed from the caller (OLO_INDEXING 6).
        seed: u64::from(SystemTime::now().duration_since(UNIX_EPOCH)?.subsec_nanos()),
    };
    let config = ChainConfig {
        chain_id: chain,
        book: deployment.book,
        router,
        broker_factory: deployment.broker_factory,
        weth: None,
    };
    let mode = Mode::Thick {
        source: Arc::clone(&source),
        ctx,
        approve_reset: APPROVE_RESET.into(),
    };
    let client = Client::new(mode, rpc, config);
    let from = signer
        .as_ref()
        .map_or(orders::BUILD_ONLY_FROM, Signer::address);
    let intent = client.maker().order(from, id, Side::Buy, quantity, true);
    // The bound the user confirms: the order rests at this tick, never another.
    let bounds = ConfirmedBounds {
        limit_tick: Some(tick),
        ..ConfirmedBounds::default()
    };
    println!(
        "market #{id}: LIMIT_MAKER bid of {quantity} base wei at tick {tick} (best bid {best}) from {from}"
    );
    let txs = client.prepare(&intent, &bounds).await?;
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
    let sent = match signer {
        Some(signer) => orders::place_and_cancel(&client, &signer, intent, bounds).await,
        None => {
            println!("built and checked; nothing signed (add --send to place and cancel it)");
            Ok(())
        }
    };
    drop(client);
    following::stop(source).await;
    sent
}
