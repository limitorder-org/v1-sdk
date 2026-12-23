//! Thin mode (ARCHITECTURE.md, "The SDK's two modes"; BACKEND_API 1-6): the backend's typed client, its answers as
//! typed values, and its WebSocket as a typed stream. What a build returns is checked before signing (TRANSACTIONS 5,
//! `crate::send`).

pub mod client;
pub mod stream;
pub mod types;

pub use client::{BackendSource, DiscoveredContracts, SDK_VERSION, Timeouts, build_request};
pub use stream::{BackendStream, StreamEvent, StreamOptions, Topic};
pub use types::{BackendView, BuildResponse, QuoteMaker, QuoteQuery, Viewed};
