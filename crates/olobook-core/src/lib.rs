//! olobook-core: OloBook's protocol and state layers, pure computation shared by the indexing service, the SDKs
//! and the backend (v1-indexing-service docs/ARCHITECTURE.md, "The Rust workspace in v1-sdk").
//!
//! - [`protocol`]: strict log decoding (EVENTS.md 1.5, 3), the packed words, the price grid (OLO_INDEXING 1.2).
//! - [`state`]: the reducer (EVENTS.md 4 to 8), the undo journal (STATE.md 6), the canonical encoding
//!   (STATE.md 8.1) and the state hashes (STATE.md 9.1).
//! - [`derived`]: every number of ALGORITHMS.md.
//! - [`engine`]: the take's exact walk, the takes, orders, ladders and routes a request is built as, and the build
//!   rules (TRANSACTIONS 1-4).
//!
//! Layers depend one way: `protocol` on nothing else in this crate, `state` on `protocol` only, `derived` on both,
//! `engine` on all three (CONTRIBUTING.md R1).
//! Nothing here touches a network, a database, a clock, the environment or randomness (R2).

#![forbid(unsafe_code)]
#![deny(
    missing_docs,
    clippy::float_arithmetic,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::cast_lossless,
    clippy::indexing_slicing,
    clippy::wildcard_enum_match_arm
)]
// Amounts use checked arithmetic (R18). Test code is held to it through the library build it tests.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

pub mod derived;
pub mod engine;
pub mod protocol;
pub mod state;

/// The reducer's version (STATE.md 8.4, SYNC.md 7.7): it changes with any change to what the reducer makes of the
/// same logs (state, rows, hashes, the event stream or the snapshot encoding), which makes a release a rebuild.
pub const REDUCER_VERSION: u32 = 4;
