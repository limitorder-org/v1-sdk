//! Markets and their versions (STATE.md 2, `Market` and `Version`; OLO_INDEXING 1.1).
//!
//! `Market` and `Version` here are STATE.md 2's types without the collections they hold: a market's `versions` and
//! `window`, a version's `warm_ranges`, `positions` and `slots` are entities of their own (STATE.md 6.2), which
//! `BookState` keys by market and version. The encoding of the whole state nests them as STATE.md 2 declares.

use alloy_primitives::{Address, B256, U256};

use crate::protocol::ids::{MarketId, Ordinal, TokenId, VersionNo};

/// A listed market (STATE.md 2), without its `versions` and `window`: the memory entity of kind 4 (STATE.md 6.2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Market {
    /// Its id.
    pub market_id: MarketId,
    /// K: the market's key, its config word without the tag (OLO_INDEXING 1.1).
    pub key: U256,
    /// The base token's id.
    pub base_id: TokenId,
    /// The quote token's id.
    pub quote_id: TokenId,
    /// The maker tick spacing: 1, 10, 100 or 1000.
    pub spacing: u32,
    /// The least a resting order is worth at its tick, quote wei.
    pub min_quote: U256,
    /// K's bit 170.
    pub proprietary: bool,
    /// From `ProprietaryMarketListed` (EVENTS.md 4.2).
    pub proprietary_lister: Option<Address>,
    /// From `ProprietaryMarketListed`.
    pub proprietary_policy: Option<Address>,
    /// The version new orders rest in.
    pub current_version: VersionNo,
    /// The listing fee paid, native wei.
    pub listing_fee_paid: U256,
    /// Its `MarketListed`'s position (sub_index 0).
    pub listed: Ordinal,
    /// Its `MarketListed`'s transaction.
    pub listed_tx: B256,
    /// Its `MarketListed`'s block time, unix seconds.
    pub listed_time: u64,
}

/// One version of a market (STATE.md 2), without its `warm_ranges`, `positions` and `slots`: the memory entity of
/// kind 5 (STATE.md 6.2). Its fee and share are its orders' for life (OLO_INDEXING 1.1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    /// Its number.
    pub version: VersionNo,
    /// The taker fee, ppm of the quote amount.
    pub fee_ppm: u32,
    /// The makers' part of the fee, bps.
    pub maker_bps: u32,
    /// What made it.
    pub cause: VersionCause,
    /// The position of the log that made it.
    pub made: Ordinal,
    /// That log's transaction.
    pub made_tx: B256,
    /// That log's block time, unix seconds.
    pub made_time: u64,
}

/// A range of positions of a version marked used by a `PoolWarmed` (STATE.md 2; EVENTS.md 4.5): `from + n ≤ 2^32`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WarmRange {
    /// The first position.
    pub from: u32,
    /// How many positions, at most 2^32.
    pub n: u64,
    /// The position of the `PoolWarmed` that stored it.
    pub made: Ordinal,
}

/// What made a version (STATE.md 2; SCHEMA.md 1.3 `market_versions.cause`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VersionCause {
    /// Version 1: the listing.
    Listing,
    /// A fee change.
    Fee,
    /// A maker share change.
    Share,
}
