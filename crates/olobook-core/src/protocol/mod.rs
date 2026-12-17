//! The protocol layer (v1-indexing-service docs/ARCHITECTURE.md, "The Rust workspace in v1-sdk"): the book's
//! identities, strict log decoding (EVENTS.md 1.5, 3), its packed words and the price grid (OLO_INDEXING 1.2); the
//! calls a transaction makes, their params words, take lists and op streams, read strictly and written (OLO_INDEXING 3;
//! OLO_ROUTER Interface; IBROKER), the intent a build starts from (TRANSACTIONS 1), and what the chain enforces of a call
//! against the bounds the user confirmed, which the builder and the checks before signing share (TRANSACTIONS 1, 2, 5).
//! It depends on nothing else in this crate.

pub mod abi;
pub mod amount;
pub mod batch_word;
pub mod broker_ops;
pub mod calls;
pub mod config_word;
pub(crate) mod enforce;
pub mod error;
pub mod events;
pub mod fills;
pub mod grid;
pub mod ids;
pub mod intent;
pub mod maker_word;
pub mod market_op;
pub mod ops_stream;
mod packed;
pub mod params;
pub mod permit;
pub mod position_word;
pub mod router_words;
pub mod take_list;
pub mod take_sum;
pub mod topics;
pub mod verify;

pub use error::{ArithmeticError, DecodeError, FieldFault, UnitsError};
pub use ids::{MarketId, Ordinal, Pos, Slot, Tick, TokenId, VersionNo};
