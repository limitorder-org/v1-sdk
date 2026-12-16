//! Waiting for the followed state to reach a block (BACKEND_API 1.4, `minBlock`: a client that must not read below a
//! block, the one its transaction landed in (4.1), passes it; IS API 1.4): the thick client's side of `minBlock`, where
//! the state is the client's own and is waited for instead of refused.

use std::time::Duration;
use tokio::sync::broadcast::error::RecvError;

use super::{IndexerSource, View};
use crate::error::IndexerError;

impl IndexerSource {
    /// The view once the followed state's block is at least `block`, or none when `limit` passes first. It wakes on the
    /// source's events (a block applied, a reload swapped in, a receiver that lagged), never by polling. A rollback can
    /// take the view back below `block` after it returns: a read that must be at or above it checks the view
    /// [`IndexerSource::read_view`] gives with the state it reads (BACKEND_API 1.4).
    pub async fn wait_for_block(
        &self,
        block: u64,
        limit: Duration,
    ) -> Result<Option<View>, IndexerError> {
        // Subscribed before the view is read, so no block applied between the two is missed.
        let mut events = self.subscribe();
        let deadline = tokio::time::Instant::now() + limit;
        loop {
            let view = self.view()?;
            if view.block >= block {
                return Ok(Some(view));
            }
            match tokio::time::timeout_at(deadline, events.recv()).await {
                Err(_) => return Ok(None),
                Ok(Ok(_) | Err(RecvError::Lagged(_))) => {}
                Ok(Err(RecvError::Closed)) => return Err(IndexerError::Closed),
            }
        }
    }
}
