//! Routes (OLO_ROUTER, "Routes", "How an SDK builds a swap"; BACKEND_API 3.3: routing is left to thick SDKs): the
//! engine's search on the followed state, the router's context taken from the SDK's configuration and the followed
//! state's time. v1 signs no `swapRoute` (TRANSACTIONS 3: a route's hops add checks of their own, left out of v1), so a
//! plan of more than one take is a preview; a plan of one take is a router `swap`.

use std::sync::Arc;

use alloy_primitives::{Address, U256};
use olobook_core::engine::overlay::Overlay;
use olobook_core::engine::route::{RoutePlan, RouteRequest, search};
use olobook_core::engine::router::RouterContext;

use super::{Client, Mode};
use crate::error::SdkError;
use crate::indexer::IndexerSource;

/// A router of a thick client.
pub struct Router<'a> {
    client: &'a Client,
    source: &'a Arc<IndexerSource>,
}

impl<'a> Router<'a> {
    pub(super) fn new(client: &'a Client) -> Result<Self, SdkError> {
        match client.mode() {
            Mode::Thick { source, .. } => Ok(Self { client, source }),
            Mode::Thin { .. } => Err(SdkError::MissingFact(
                "routes need the followed state (thick mode, BACKEND_API 3.3)",
            )),
        }
    }

    /// The routes of `req` for `sender`, best first: the sender's own orders left out with `req.exclude`'s
    /// (TRANSACTIONS 3, "Own orders": a router swap's maker is the wallet that sends it).
    pub fn search(&self, req: &RouteRequest, sender: Address) -> Result<Vec<RoutePlan>, SdkError> {
        let config = self.client.config();
        let mut req = req.clone();
        req.exclude.insert(sender);
        let plans = self.source.read(|state| {
            let weth_address = config
                .weth
                .and_then(|id| state.book().token(id).map(|t| t.address));
            let ctx = RouterContext {
                router: config.router,
                book: config.book,
                weth: config.weth,
                weth_address,
                sender,
                value: U256::ZERO,
                now: state.book().cursor().time,
            };
            search(&Overlay::new(state), &req, &ctx)
        })??;
        Ok(plans)
    }
}
