//! A deployment's sources (EVENTS.md 1.1, 2; CONFIG.md 3.4): the book and the periphery contracts whose logs the
//! state applies. They name the deployment; they are not state (STATE.md 9.1).

use alloy_primitives::Address;

/// The configured addresses of one deployment (EVENTS.md 1.1). A source left out is not indexed (EVENTS.md 2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeploymentConfig {
    /// The chain's id.
    pub chain_id: u64,
    /// The book.
    pub book: Address,
    /// The Router source.
    pub router: Option<Address>,
    /// The Broker source's factory.
    pub broker_factory: Option<Address>,
    /// The Hosting source's strategy factory (it requires the Broker source).
    pub flip_factory: Option<Address>,
}

impl DeploymentConfig {
    /// A deployment of the book alone.
    pub fn book_only(chain_id: u64, book: Address) -> Self {
        Self {
            chain_id,
            book,
            router: None,
            broker_factory: None,
            flip_factory: None,
        }
    }
}
