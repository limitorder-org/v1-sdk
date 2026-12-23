//! Following an indexing service (ARCHITECTURE.md, "The SDK's two modes": thick mode; IS API 2.1, 4.1-4.3; STATE.md
//! 6, 8, 9.1; SYNC.md 6.1, 7.5): its client, its messages, the stream, and `IndexerSource`, which keeps a
//! `DeploymentState` at the service's latest applied block, checking every block's hash.

pub mod client;
pub mod source;
pub(crate) mod stream;
pub mod types;

pub use client::{IndexerClient, Timeouts};
pub use source::{
    HashCheck, IndexerHead, IndexerOptions, IndexerSource, ReloadReason, SourceEvent, SourceStatus,
    View,
};
pub use types::ServiceStatus;
