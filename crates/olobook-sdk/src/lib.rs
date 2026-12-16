//! olobook-sdk: OloBook's Rust SDK, `olobook-core` with the I/O around it (v1-indexing-service
//! docs/ARCHITECTURE.md, "The SDK's two modes"; TRANSACTIONS 5; BACKEND_API).
//!
//! - [`indexer`]: thick mode, an `IndexerSource` that follows an indexing service with the core's reducer.
//! - [`backend`]: thin mode, a typed client of the backend.
//! - [`facts`], [`confirm`], [`send`]: the checks before signing on the SDK's own facts, the confirmation's state, the
//!   order of checking, simulating, signing and sending (TRANSACTIONS 5).
//! - [`rpc`], [`signer`], [`pending`]: a node's JSON-RPC, EIP-1559 signing, pending transactions and their results.
//! - [`trade`]: thick mode's builds on the followed state, their approvals, and the order book.
//! - [`wire`]: the APIs' JSON conventions; [`http`]: the user agent every request names, a timeout told apart, and how
//!   a failed answer is read.
//!
//! The core's rules are re-exported as [`core`]; the SDK adds no rule of its own.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod backend;
pub mod confirm;
pub mod error;
pub mod facts;
pub mod http;
pub mod indexer;
pub mod pending;
pub mod rpc;
pub mod send;
pub mod signer;
pub mod trade;
pub mod wire;

pub use olobook_core as core;
