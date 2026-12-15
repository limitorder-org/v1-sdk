//! The state layer (v1-indexing-service docs/ARCHITECTURE.md, "The Rust workspace in v1-sdk"; STATE.md):
//! the state's types (STATE.md 2), the reducer that applies the logs to it (EVENTS.md 4 to 8), the undo journal
//! every write goes through (STATE.md 6), the canonical encoding (STATE.md 8.1), the state hashes (STATE.md 9.1) and
//! the reads a verification compares with the chain (STATE.md 9.2).
//! It depends on the protocol layer only.

mod apply;
pub mod chain_reads;
mod check;
mod config;
mod deployment;
pub mod encoding;
pub mod error;
pub(crate) mod formulas;
mod hash;
pub mod rows;
pub mod snapshot;
pub mod tables;
#[cfg(test)]
pub(crate) mod test_support;
pub mod types;
pub mod undo;

pub(crate) use apply::attr;
pub use apply::{BlockInput, BlockOutput, BookTransfer, Flow, Flows};
pub use chain_reads::{ChainRead, ChainReads, chain_reads};
pub use config::DeploymentConfig;
pub use deployment::{
    AdoptError, BalanceRead, BookState, DeploymentState, HourlyKey, Level, LevelKey, OrderKey,
    PairKey, PositionKey, QueueKey, RecordError, SlotKey, TokenMetadata, VersionKey,
};
pub use error::{
    AmendError, ApplyError, CanonicalError, Check, InputFault, LogRef, SnapshotError, UndoError,
};
pub use hash::StateHashes;
