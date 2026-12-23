//! The book's settings, pair defaults, tokens and cursor (STATE.md 2: `BookSettings`, `PairDefaults`, `Token`,
//! `Cursor`; 6.1, "The cursor"; OLO_INDEXING 1.3, 1.7), and a pair's terms as a listing meets them (OLO_INDEXING 1.7;
//! EVENTS.md 4.1; STATE.md 9.2).

use alloy_primitives::{Address, B256, U256};

/// The book's settings (STATE.md 2). Before the book's first log they are its constructor's (EVENTS.md 4.16):
/// the deployer as owner, share 0, listing fee 0.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BookSettings {
    /// The owner.
    pub owner: Address,
    /// The proposed owner; never `Some` of the zero address (STATE.md 8.1).
    pub pending_owner: Option<Address>,
    /// Who collects the fees.
    pub fee_recipient: Address,
    /// The listing fee, native wei.
    pub listing_fee: U256,
    /// The fee floor of a pair without its own, ppm.
    pub global_fee_floor_ppm: u32,
    /// The maker share of a pair without its own, bps.
    pub global_maker_bps: u32,
    /// The listing fees paid since the last `collectFees(address(0))`, native wei.
    pub native_fees: U256,
}

/// A pair's own fee floor and maker share (STATE.md 2; OLO_INDEXING 1.7). A pair with neither set has no entry
/// (STATE.md 8.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PairDefaults {
    /// The pair's floor, ppm; meaningful when `floor_set`.
    pub floor_ppm: u32,
    /// Whether the floor is set.
    pub floor_set: bool,
    /// The pair's share, bps; meaningful when `share_set`.
    pub maker_bps: u32,
    /// Whether the share is set.
    pub share_set: bool,
}

impl PairDefaults {
    /// Whether the pair has a default at all: one with neither part set does not exist (STATE.md 8.1).
    pub fn is_set(&self) -> bool {
        self.floor_set || self.share_set
    }
}

/// A pair's fee floor and maker share as a listing of it meets them (OLO_INDEXING 1.7; EVENTS.md 4.1): each the pair's
/// own when set, 0 included, else the global one; the flags say which. What `pairDefaultsOf` answers for the pair,
/// with the global floor and share beside (STATE.md 9.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PairTerms {
    /// The floor a listing's fee meets, ppm.
    pub floor_ppm: u32,
    /// Whether it is the pair's own.
    pub floor_set: bool,
    /// The share a listing's version takes, bps.
    pub maker_bps: u32,
    /// Whether it is the pair's own.
    pub share_set: bool,
}

impl PairTerms {
    /// The terms of a pair whose own defaults are `own` (none: neither set), under `settings`.
    pub fn of(own: Option<PairDefaults>, settings: &BookSettings) -> Self {
        let floor = own.filter(|own| own.floor_set);
        let share = own.filter(|own| own.share_set);
        Self {
            floor_ppm: floor.map_or(settings.global_fee_floor_ppm, |own| own.floor_ppm),
            floor_set: floor.is_some(),
            maker_bps: share.map_or(settings.global_maker_bps, |own| own.maker_bps),
            share_set: share.is_some(),
        }
    }
}

/// A registered token (STATE.md 2; OLO_INDEXING 1.3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    /// Its address.
    pub address: Address,
    /// Its symbol, read at block `metadata_block` (SYNC.md 5.3); none where it is unreadable or not read yet.
    pub symbol: Option<String>,
    /// Its name, read as the symbol is.
    pub name: Option<String>,
    /// Its decimals, read as the symbol is.
    pub decimals: Option<u8>,
    /// The block of the listing that registered it.
    pub registered_block: u64,
    /// The block the metadata was read at; 0 until it is. Not hashed (STATE.md 9.1).
    pub metadata_block: u64,
}

/// The block the state is at, and the finalized block (STATE.md 2). A block's undo record holds `block`, `hash` and
/// `time` before it; the holder of the state moves the finalized part forward, never back (STATE.md 6.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cursor {
    /// The last applied block.
    pub block: u64,
    /// Its hash.
    pub hash: B256,
    /// Its time, unix seconds.
    pub time: u64,
    /// The finalized block.
    pub finalized_block: u64,
    /// Its hash.
    pub finalized_hash: B256,
}
