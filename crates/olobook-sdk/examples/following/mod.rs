//! How a thick example starts (v1-indexing-service docs/ARCHITECTURE.md, "The SDK's two modes"; IS API 2.1, 4.1-4.3):
//! the service's `/v1/info` names its deployments and their contracts; `IndexerSource::connect` checks the service's
//! versions, loads the deployment's snapshot, catches up with its events and follows its stream, every block's hash
//! checked against the service's.

use std::sync::Arc;

use alloy_primitives::Address;
use olobook_sdk::indexer::types::ChainInfo;
use olobook_sdk::indexer::{IndexerClient, IndexerOptions, IndexerSource};

use super::endpoints::Error;

/// The deployment of `book` on `chain` (any of the chain's when `book` is none), followed.
pub(crate) async fn connect(
    client: IndexerClient,
    chain: u64,
    book: Option<Address>,
) -> Result<(Arc<IndexerSource>, ChainInfo), Error> {
    let info = client.info().await?;
    let deployment = info
        .chains
        .into_iter()
        .find(|c| c.chain_id == chain && book.is_none_or(|b| b == c.book))
        .ok_or("the service has no such deployment")?;
    let source =
        IndexerSource::connect(client, IndexerOptions::new(chain, deployment.book)).await?;
    let view = source.view()?;
    println!(
        "following chain {chain} book {} (service protocol {}, reducer {}): generation {}, block {}",
        deployment.book, info.protocol_version, info.reducer_version, view.generation, view.block
    );
    Ok((Arc::new(source), deployment))
}

/// Stops following, once every other holder of the source has let it go.
pub(crate) async fn stop(source: Arc<IndexerSource>) {
    if let Ok(source) = Arc::try_unwrap(source) {
        source.shutdown().await;
    }
}
