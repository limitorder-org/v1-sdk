//! A market's order book as the followed state changes (BACKEND_API 2, `GET depth`: resting orders of every version at
//! their ticks before fees, best first): after every applied block, rollback or reload the depth is the engine's on the
//! state, and an update is sent only when it changed. Thick mode only: in thin mode the backend's `@depth` stream sends
//! the levels each block changed (BACKEND_API 6), which this SDK does not follow; its thin client reads `GET depth`
//! (`BackendSource::depth`).

use std::sync::Arc;

use olobook_core::engine::book::{Depth, depth};
use olobook_core::engine::overlay::Overlay;
use olobook_core::protocol::ids::MarketId;
use tokio::sync::broadcast::{self, error::RecvError};

use crate::error::{IndexerError, SdkError};
use crate::indexer::{IndexerSource, SourceEvent, View};

/// A depth and the view it was read at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DepthUpdate {
    /// Where the followed state stood.
    pub view: View,
    /// The depth.
    pub depth: Depth,
}

/// A subscription to a market's (or a pair's merged) depth.
pub struct OrderBook {
    source: Arc<IndexerSource>,
    events: broadcast::Receiver<SourceEvent>,
    markets: Vec<MarketId>,
    limit: usize,
    last: Option<Depth>,
}

impl OrderBook {
    /// A subscription to `markets`' depth, `limit` levels a side.
    pub fn subscribe(source: Arc<IndexerSource>, markets: Vec<MarketId>, limit: usize) -> Self {
        let events = source.subscribe();
        Self {
            source,
            events,
            markets,
            limit,
            last: None,
        }
    }

    /// The depth now.
    pub fn current(&self) -> Result<DepthUpdate, SdkError> {
        let (view, depth) = self.source.read(|state| {
            let c = state.book().cursor();
            (
                (c.block, c.hash, c.time),
                depth(&Overlay::new(state), &self.markets, false, self.limit),
            )
        })?;
        let generation = self.source.view()?.generation;
        Ok(DepthUpdate {
            view: View {
                generation,
                block: view.0,
                hash: view.1,
                time: view.2,
            },
            depth: depth.map_err(|e| SdkError::Engine(e.into()))?,
        })
    }

    /// The next depth that differs from the last one sent (the first call sends the current depth).
    pub async fn next(&mut self) -> Result<DepthUpdate, SdkError> {
        loop {
            if self.last.is_some() {
                match self.events.recv().await {
                    // The state read is unchanged until a reload swaps the new one in.
                    Ok(SourceEvent::Finalized { .. } | SourceEvent::Reloading { .. }) => continue,
                    Ok(
                        SourceEvent::Block { .. }
                        | SourceEvent::Rollback { .. }
                        | SourceEvent::Reloaded { .. },
                    )
                    | Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => return Err(SdkError::Indexer(IndexerError::Closed)),
                }
            }
            let update = self.current()?;
            if self.last.as_ref() != Some(&update.depth) {
                self.last = Some(update.depth.clone());
                return Ok(update);
            }
        }
    }
}
