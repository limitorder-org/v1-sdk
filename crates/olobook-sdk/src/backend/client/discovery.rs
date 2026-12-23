//! Discovering a chain's contracts (BACKEND_API 1.1: `/v1/info` lists each chain's router, Broker factory,
//! FlipStrategyFactory and WETH "for an SDK's own configuration"; TRANSACTIONS 5: the checks before signing hold every
//! build to the addresses the caller configured, never to that answer). What the backend lists is checked on the
//! caller's own node: the chain, the book's code, that the router and the two factories each serve the book (their
//! `book()`), and that the router's WETH is the book's token of the id listed. The checks catch a misconfigured
//! backend, a wrong chain or a stale answer; a dishonest backend can list a router of its own that names the real book,
//! so the caller compares what is found with the published addresses before it writes them into its own configuration,
//! and builds its `ChainConfig` from that configuration. There is deliberately no conversion of a discovery into a
//! `ChainConfig`: pinning is the caller's step.

use alloy_primitives::Address;
use olobook_core::protocol::ids::TokenId;

use super::BackendSource;
use crate::error::SdkError;
use crate::rpc::{BlockRef, Rpc};

/// A chain's contracts as a backend lists them, checked on the caller's node: discovery only, for the caller to compare
/// with the published addresses and write into its own configuration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct DiscoveredContracts {
    /// The chain.
    pub chain_id: u64,
    /// The book.
    pub book: Address,
    /// The router, where the deployment has one.
    pub router: Option<Address>,
    /// The Broker factory, where the deployment has one.
    pub broker_factory: Option<Address>,
    /// The FlipStrategyFactory, where the deployment has one and the API lists it.
    pub flip_factory: Option<Address>,
    /// The router's WETH and the book's id of it, once the book has registered it.
    pub weth: Option<(Address, TokenId)>,
}

impl BackendSource {
    /// This client's chain's contracts as `GET /v1/info` lists them (the entry whose path is this client's), each
    /// checked on `rpc`, the caller's own node. A chain the backend has not loaded yet lists none: ask again.
    pub async fn discover_contracts(&self, rpc: &Rpc) -> Result<DiscoveredContracts, SdkError> {
        let info = self.info().await?;
        let chain = info
            .chains
            .into_iter()
            .find(|c| c.path == self.chain)
            .ok_or(SdkError::MissingFact(
                "the backend lists no chain at this path",
            ))?;
        if chain.generation.is_none() {
            return Err(SdkError::MissingFact(
                "the backend has not loaded the chain yet; ask again",
            ));
        }
        if rpc.chain_id().await? != chain.chain_id {
            return Err(SdkError::MissingFact("the node is on another chain"));
        }
        let at = BlockRef::Latest;
        if rpc.code(chain.book, at).await?.is_empty() {
            return Err(SdkError::MissingFact("the book has no code on the node"));
        }
        if let Some(router) = chain.router
            && rpc.book_of(router, at).await? != chain.book
        {
            return Err(SdkError::MissingFact("the router serves another book"));
        }
        if let Some(factory) = chain.broker_factory
            && rpc.book_of(factory, at).await? != chain.book
        {
            return Err(SdkError::MissingFact(
                "the Broker factory serves another book",
            ));
        }
        if let Some(factory) = chain.flip_factory
            && rpc.book_of(factory, at).await? != chain.book
        {
            return Err(SdkError::MissingFact(
                "the FlipStrategyFactory serves another book",
            ));
        }
        let weth = match (chain.weth, chain.router) {
            (None, _) => None,
            (Some(_), None) => return Err(SdkError::MissingFact("a WETH without a router")),
            (Some(weth), Some(router)) => {
                let routers = rpc.weth_of(router, at).await?;
                let books = rpc.token_addr(chain.book, weth.token_id.0, at).await?;
                if routers != weth.address || books != weth.address {
                    return Err(SdkError::MissingFact(
                        "the WETH listed is not the router's, or not the book's of its id",
                    ));
                }
                Some((weth.address, weth.token_id))
            }
        };
        Ok(DiscoveredContracts {
            chain_id: chain.chain_id,
            book: chain.book,
            router: chain.router,
            broker_factory: chain.broker_factory,
            flip_factory: chain.flip_factory,
            weth,
        })
    }
}
