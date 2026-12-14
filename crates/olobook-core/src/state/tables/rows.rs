//! The rows of the current-state tables (SCHEMA.md 3), as typed records: each table's columns in DDL order without
//! `dep` (STATE.md 6.2), with the encoding of STATE.md 6.2's column table: an address as `Address`, a word or a hash
//! as 32 bytes, `numeric(78,0)` as `U256`, `numeric(20,0)` as `u64`, an integer column as the integer type of the
//! field it holds, `timestamptz` as unix seconds, `jsonb` as its map, a nullable column as an `Option`.
//! `book_settings`, `brokers`, `flip_strategies` and `flip_pairs` have exactly their state types' columns, and use
//! them.

use alloy_primitives::{Address, B256, U256};
use std::collections::BTreeMap;

use crate::protocol::ids::{MarketId, Pos, TokenId, VersionNo};
use crate::state::encoding::fields;
use crate::state::types::{Inflow, VersionCause};

mod orders;

pub use orders::{BatchOrderRow, BatchSlotRow, PoolOrderRow};

/// A row of `pair_defaults` (SCHEMA.md 3.2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PairDefaultRow {
    /// `token0`.
    pub token0: Address,
    /// `token1`.
    pub token1: Address,
    /// `floor_ppm`.
    pub floor_ppm: u32,
    /// `floor_set`.
    pub floor_set: bool,
    /// `maker_bps`.
    pub maker_bps: u32,
    /// `share_set`.
    pub share_set: bool,
}

/// A row of `tokens` (SCHEMA.md 3.3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TokenRow {
    /// `token_id`.
    pub token_id: TokenId,
    /// `address`.
    pub address: Address,
    /// `symbol`.
    pub symbol: Option<String>,
    /// `name`.
    pub name: Option<String>,
    /// `decimals`.
    pub decimals: Option<u8>,
    /// `registered_block`.
    pub registered_block: u64,
    /// `metadata_block`.
    pub metadata_block: u64,
}

/// A row of `markets` (SCHEMA.md 3.4).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarketRow {
    /// `market_id`.
    pub market_id: MarketId,
    /// `key`.
    pub key: U256,
    /// `base_id`.
    pub base_id: TokenId,
    /// `quote_id`.
    pub quote_id: TokenId,
    /// `spacing`.
    pub spacing: u32,
    /// `min_quote`.
    pub min_quote: U256,
    /// `proprietary`.
    pub proprietary: bool,
    /// `proprietary_lister`.
    pub proprietary_lister: Option<Address>,
    /// `proprietary_policy`.
    pub proprietary_policy: Option<Address>,
    /// `current_version`.
    pub current_version: VersionNo,
    /// `listing_fee_paid`.
    pub listing_fee_paid: U256,
    /// `listed_block`.
    pub listed_block: u64,
    /// `listed_log_index`.
    pub listed_log_index: u32,
    /// `listed_tx`.
    pub listed_tx: B256,
    /// `listed_time`.
    pub listed_time: u64,
}

/// A row of `market_versions` (SCHEMA.md 3.4).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VersionRow {
    /// `market_id`.
    pub market_id: MarketId,
    /// `version`.
    pub version: VersionNo,
    /// `fee_ppm`.
    pub fee_ppm: u32,
    /// `maker_bps`.
    pub maker_bps: u32,
    /// `cause`.
    pub cause: VersionCause,
    /// `block_number`.
    pub block_number: u64,
    /// `log_index`.
    pub log_index: u32,
    /// `tx_hash`.
    pub tx_hash: B256,
    /// `block_time`.
    pub block_time: u64,
}

/// A row of `warm_ranges` (SCHEMA.md 3.4).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WarmRangeRow {
    /// `market_id`.
    pub market_id: MarketId,
    /// `version`.
    pub version: VersionNo,
    /// `from_pos`.
    pub from_pos: u32,
    /// `n`.
    pub n: u64,
    /// `block_number`.
    pub block_number: u64,
    /// `log_index`.
    pub log_index: u32,
}

/// A row of `book_accounts` (SCHEMA.md 3.7).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountRow {
    /// `owner`.
    pub owner: Address,
    /// `token_id`.
    pub token_id: TokenId,
    /// `balance`.
    pub balance: Option<U256>,
    /// `read_block`.
    pub read_block: Option<u64>,
    /// `touched_block`.
    pub touched_block: u64,
}

/// A row of `fee_pots` (SCHEMA.md 3.8).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FeePotRow {
    /// `token_id`.
    pub token_id: TokenId,
    /// `amount`.
    pub amount: U256,
}

/// A row of `broker_delegates` (SCHEMA.md 3.9).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DelegateRow {
    /// `clone`.
    pub clone: Address,
    /// `who`.
    pub who: Address,
    /// `generation`.
    pub generation: u64,
    /// `expiry`.
    pub expiry: u64,
    /// `actions`.
    pub actions: u16,
    /// `all_markets`.
    pub all_markets: bool,
    /// `retired`.
    pub retired: bool,
    /// `market_permissions`.
    pub market_permissions: BTreeMap<MarketId, bool>,
    /// `inflow`.
    pub inflow: BTreeMap<Address, Inflow>,
}

/// A row of `wallet_hourly` (SCHEMA.md 4.5).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HourlyRow {
    /// `owner`.
    pub owner: Address,
    /// `market_id`.
    pub market_id: MarketId,
    /// `hour`.
    pub hour: u64,
    /// `value`.
    pub value: U256,
}

/// A row of `hosting_totals` (SCHEMA.md 3.9).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostingRow {
    /// `clone`.
    pub clone: Address,
    /// `token_id`.
    pub token_id: TokenId,
    /// `deposited`.
    pub deposited: U256,
    /// `withdrawn`.
    pub withdrawn: U256,
    /// `deposited_value`.
    pub deposited_value: Option<U256>,
    /// `withdrawn_value`.
    pub withdrawn_value: Option<U256>,
}

/// A row of `flip_leg_bindings` (SCHEMA.md 3.9): the pair whose leg the strategy last rested in a position.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BindingRow {
    /// `strategy`.
    pub strategy: Address,
    /// `market_id`.
    pub market_id: MarketId,
    /// `version`.
    pub version: VersionNo,
    /// `pos`.
    pub pos: Pos,
    /// `pair_id`.
    pub pair_id: u32,
}

fields!(PairDefaultRow {
    token0,
    token1,
    floor_ppm,
    floor_set,
    maker_bps,
    share_set
});
fields!(TokenRow {
    token_id,
    address,
    symbol,
    name,
    decimals,
    registered_block,
    metadata_block
});
fields!(MarketRow {
    market_id,
    key,
    base_id,
    quote_id,
    spacing,
    min_quote,
    proprietary,
    proprietary_lister,
    proprietary_policy,
    current_version,
    listing_fee_paid,
    listed_block,
    listed_log_index,
    listed_tx,
    listed_time
});
fields!(VersionRow {
    market_id,
    version,
    fee_ppm,
    maker_bps,
    cause,
    block_number,
    log_index,
    tx_hash,
    block_time
});
fields!(WarmRangeRow {
    market_id,
    version,
    from_pos,
    n,
    block_number,
    log_index
});
fields!(AccountRow {
    owner,
    token_id,
    balance,
    read_block,
    touched_block
});
fields!(FeePotRow { token_id, amount });
fields!(DelegateRow {
    clone,
    who,
    generation,
    expiry,
    actions,
    all_markets,
    retired,
    market_permissions,
    inflow
});
fields!(HourlyRow {
    owner,
    market_id,
    hour,
    value
});
fields!(HostingRow {
    clone,
    token_id,
    deposited,
    withdrawn,
    deposited_value,
    withdrawn_value
});
fields!(BindingRow {
    strategy,
    market_id,
    version,
    pos,
    pair_id
});
