//! The rows of `pool_orders` and `batch_orders`, a row per incarnation, and of `batch_slots` (SCHEMA.md 3.5, 3.6), as
//! typed records in the encoding of STATE.md 6.2's column table (as `super`).

use alloy_primitives::{Address, B256, U256};
use num_bigint::BigUint;

use crate::protocol::ids::{MarketId, Pos, Slot, Tick, VersionNo};
use crate::state::encoding::fields;
use crate::state::types::{BatchStatus, PoolStatus};

/// A row of `pool_orders` (SCHEMA.md 3.5).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PoolOrderRow {
    /// `market_id`.
    pub market_id: MarketId,
    /// `version`.
    pub version: VersionNo,
    /// `pos`.
    pub pos: Pos,
    /// `incarnation`.
    pub incarnation: u32,
    /// `maker`.
    pub maker: Address,
    /// `owner`.
    pub owner: Address,
    /// `is_bid`.
    pub is_bid: bool,
    /// `tick`.
    pub tick: Tick,
    /// `q`.
    pub q: u8,
    /// `placed_tick`.
    pub placed_tick: Tick,
    /// `placed_amount`.
    pub placed_amount: U256,
    /// `open`.
    pub open: U256,
    /// `unclaimed`.
    pub unclaimed: U256,
    /// `filled_total`.
    pub filled_total: U256,
    /// `claimed_total`.
    pub claimed_total: U256,
    /// `proceeds_base_total`.
    pub proceeds_base_total: U256,
    /// `proceeds_quote_total`.
    pub proceeds_quote_total: U256,
    /// `refunded_base_total`.
    pub refunded_base_total: U256,
    /// `refunded_quote_total`.
    pub refunded_quote_total: U256,
    /// `maker_part_total`.
    pub maker_part_total: U256,
    /// `status`.
    pub status: PoolStatus,
    /// `modifications`.
    pub modifications: u32,
    /// `queue_block`.
    pub queue_block: Option<u64>,
    /// `queue_log_index`.
    pub queue_log_index: Option<u32>,
    /// `queue_sub_index`.
    pub queue_sub_index: Option<u32>,
    /// `crossing`.
    pub crossing: Option<bool>,
    /// `svt_best_tick`.
    pub svt_best_tick: Option<Tick>,
    /// `svt_walk_base`.
    pub svt_walk_base: Option<U256>,
    /// `svt_walk_quote_num`.
    pub svt_walk_quote_num: Option<BigUint>,
    /// `svt_walk_quote_exp`.
    pub svt_walk_quote_exp: Option<u32>,
    /// `created_block`.
    pub created_block: u64,
    /// `created_log_index`.
    pub created_log_index: u32,
    /// `created_sub_index`.
    pub created_sub_index: u32,
    /// `created_tx`.
    pub created_tx: B256,
    /// `created_time`.
    pub created_time: u64,
    /// `closed_block`.
    pub closed_block: Option<u64>,
    /// `closed_log_index`.
    pub closed_log_index: Option<u32>,
    /// `closed_time`.
    pub closed_time: Option<u64>,
    /// `last_fill_block`.
    pub last_fill_block: Option<u64>,
    /// `last_fill_log_index`.
    pub last_fill_log_index: Option<u32>,
    /// `last_fill_sub_index`.
    pub last_fill_sub_index: Option<u32>,
    /// `last_fill_time`.
    pub last_fill_time: Option<u64>,
    /// `last_fill_tx`.
    pub last_fill_tx: Option<B256>,
}

/// A row of `batch_slots` (SCHEMA.md 3.6).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BatchSlotRow {
    /// `market_id`.
    pub market_id: MarketId,
    /// `version`.
    pub version: VersionNo,
    /// `maker`.
    pub maker: Address,
    /// `slot`.
    pub slot: Slot,
    /// `word`.
    pub word: U256,
    /// `set`.
    pub set: U256,
    /// `update_count`.
    pub update_count: u32,
}

/// A row of `batch_orders` (SCHEMA.md 3.6).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BatchOrderRow {
    /// `market_id`.
    pub market_id: MarketId,
    /// `version`.
    pub version: VersionNo,
    /// `maker`.
    pub maker: Address,
    /// `slot`.
    pub slot: Slot,
    /// `idx`.
    pub idx: u8,
    /// `incarnation`.
    pub incarnation: u32,
    /// `owner`.
    pub owner: Address,
    /// `is_bid`.
    pub is_bid: bool,
    /// `tick`.
    pub tick: Tick,
    /// `q`.
    pub q: u8,
    /// `placed_tick`.
    pub placed_tick: Tick,
    /// `placed_amount`.
    pub placed_amount: U256,
    /// `open`.
    pub open: U256,
    /// `unclaimed`.
    pub unclaimed: U256,
    /// `filled_total`.
    pub filled_total: U256,
    /// `claimed_total`.
    pub claimed_total: U256,
    /// `proceeds_base_total`.
    pub proceeds_base_total: U256,
    /// `proceeds_quote_total`.
    pub proceeds_quote_total: U256,
    /// `refunded_base_total`.
    pub refunded_base_total: U256,
    /// `refunded_quote_total`.
    pub refunded_quote_total: U256,
    /// `maker_part_total`.
    pub maker_part_total: U256,
    /// `status`.
    pub status: BatchStatus,
    /// `modifications`.
    pub modifications: u32,
    /// `queue_block`.
    pub queue_block: Option<u64>,
    /// `queue_log_index`.
    pub queue_log_index: Option<u32>,
    /// `queue_sub_index`.
    pub queue_sub_index: Option<u32>,
    /// `crossing`.
    pub crossing: Option<bool>,
    /// `created_block`.
    pub created_block: u64,
    /// `created_log_index`.
    pub created_log_index: u32,
    /// `created_tx`.
    pub created_tx: B256,
    /// `created_time`.
    pub created_time: u64,
    /// `closed_block`.
    pub closed_block: Option<u64>,
    /// `closed_log_index`.
    pub closed_log_index: Option<u32>,
    /// `closed_time`.
    pub closed_time: Option<u64>,
    /// `last_fill_block`.
    pub last_fill_block: Option<u64>,
    /// `last_fill_log_index`.
    pub last_fill_log_index: Option<u32>,
    /// `last_fill_sub_index`.
    pub last_fill_sub_index: Option<u32>,
    /// `last_fill_time`.
    pub last_fill_time: Option<u64>,
    /// `last_fill_tx`.
    pub last_fill_tx: Option<B256>,
}

fields!(PoolOrderRow {
    market_id,
    version,
    pos,
    incarnation,
    maker,
    owner,
    is_bid,
    tick,
    q,
    placed_tick,
    placed_amount,
    open,
    unclaimed,
    filled_total,
    claimed_total,
    proceeds_base_total,
    proceeds_quote_total,
    refunded_base_total,
    refunded_quote_total,
    maker_part_total,
    status,
    modifications,
    queue_block,
    queue_log_index,
    queue_sub_index,
    crossing,
    svt_best_tick,
    svt_walk_base,
    svt_walk_quote_num,
    svt_walk_quote_exp,
    created_block,
    created_log_index,
    created_sub_index,
    created_tx,
    created_time,
    closed_block,
    closed_log_index,
    closed_time,
    last_fill_block,
    last_fill_log_index,
    last_fill_sub_index,
    last_fill_time,
    last_fill_tx
});
fields!(BatchSlotRow {
    market_id,
    version,
    maker,
    slot,
    word,
    set,
    update_count
});
fields!(BatchOrderRow {
    market_id,
    version,
    maker,
    slot,
    idx,
    incarnation,
    owner,
    is_bid,
    tick,
    q,
    placed_tick,
    placed_amount,
    open,
    unclaimed,
    filled_total,
    claimed_total,
    proceeds_base_total,
    proceeds_quote_total,
    refunded_base_total,
    refunded_quote_total,
    maker_part_total,
    status,
    modifications,
    queue_block,
    queue_log_index,
    queue_sub_index,
    crossing,
    created_block,
    created_log_index,
    created_tx,
    created_time,
    closed_block,
    closed_log_index,
    closed_time,
    last_fill_block,
    last_fill_log_index,
    last_fill_sub_index,
    last_fill_time,
    last_fill_tx
});
