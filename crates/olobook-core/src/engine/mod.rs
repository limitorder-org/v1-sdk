//! The engine (v1-indexing-service docs/ARCHITECTURE.md, the layers table, "Engine"; TRANSACTIONS 1-4: "these
//! rules are the engine's"): over an indexed book, the take's exact walk (OLO_INDEXING 3), the takes, limit orders,
//! ladders and positions a request is built as (OLO_INDEXING 6; BACKEND_API 3.1-3.4), the router's replay and routes
//! (OLO_ROUTER), and the build rules. It depends on protocol, state and derived.

pub mod book;
pub mod build;
pub mod error;
#[cfg(test)]
pub(crate) mod fixtures;
pub mod flip;
pub mod jit;
pub mod ladder;
pub mod limit;
pub(crate) mod num;
pub mod overlay;
pub mod positions;
pub mod quote;
pub mod route;
pub mod router;
pub mod walk;

pub use error::{EngineError, TakeRefusal};
pub use overlay::{Overlay, SimOrder};
