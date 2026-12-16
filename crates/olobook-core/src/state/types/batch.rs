//! Batch slots and their sub-order records (STATE.md 2, `BatchSlot` and `BatchOrder`; EVENTS.md 1.7, 4.12;
//! OLO_INDEXING 1.5, 2, 5.3): a slot's two words as the chain holds them, and one record per sub-order incarnation,
//! the columns of `batch_orders` (SCHEMA.md 3.6) without the slot's key.

use alloy_primitives::{Address, B256, U256};

use crate::protocol::ids::{Ordinal, Slot, Tick};
use crate::state::types::FillRef;

/// A maker's batch slot in one version of a market (STATE.md 2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BatchSlot {
    /// The slot's maker.
    pub maker: Address,
    /// The slot.
    pub slot: Slot,
    /// W, the main word, as the chain holds it (takes since the last call applied).
    pub word: U256,
    /// B, the settlement word, as the last `BatchUpdated` logged it.
    pub set: U256,
    /// The `BatchUpdated` calls on the slot.
    pub update_count: u32,
    /// The latest incarnation at each index, live or ended.
    pub orders: [Option<BatchOrder>; 4],
}

/// One incarnation of a batch sub-order (STATE.md 2). Amounts are base wei of its q, except `maker_part_total`
/// (quote wei) and the proceeds and refunds kept per token (EVENTS.md 1.7).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BatchOrder {
    /// The sub-order's index, 0 to 3.
    pub idx: u8,
    /// The n-th order to rest at the index, from 1 (OLO_INDEXING 5.3).
    pub incarnation: u32,
    /// `attr(maker)` of the slot's maker (EVENTS.md 1.4).
    pub owner: Address,
    /// Its side; a continued modify can change it (EVENTS.md 4.12).
    pub is_bid: bool,
    /// Its current tick.
    pub tick: Tick,
    /// Its current q.
    pub q: u8,
    /// The tick it rested at first.
    pub placed_tick: Tick,
    /// The amount stored when it rested first.
    pub placed_amount: U256,
    /// Open base wei.
    pub open: U256,
    /// Filled base wei not yet paid.
    pub unclaimed: U256,
    /// All fills.
    pub filled_total: U256,
    /// Fills paid.
    pub claimed_total: U256,
    /// A bid's proceeds, base wei.
    pub proceeds_base_total: U256,
    /// An ask's proceeds, quote wei.
    pub proceeds_quote_total: U256,
    /// An ask's refunds, base wei.
    pub refunded_base_total: U256,
    /// A bid's refunds, quote wei.
    pub refunded_quote_total: U256,
    /// Its split of the calls' maker parts, quote wei (ALGORITHMS.md 6.1).
    pub maker_part_total: U256,
    /// Its status (EVENTS.md 1.7).
    pub status: BatchStatus,
    /// Continued modifies.
    pub modifications: u32,
    /// Its place in its tick's queue (OLO_INDEXING 7).
    pub queue: Option<Ordinal>,
    /// Its crossing class (STATE.md 5.2).
    pub crossing: Option<bool>,
    /// Its latest fill (EVENTS.md 4.11).
    pub last_fill: Option<FillRef>,
    /// The position of the `BatchUpdated` that rested it, its index as sub_index.
    pub created: Ordinal,
    /// That log's transaction.
    pub created_tx: B256,
    /// That log's block time, unix seconds.
    pub created_time: u64,
    /// The position and block time of the log that ended it.
    pub closed: Option<(Ordinal, u64)>,
}

impl BatchOrder {
    /// Whether the record is live: not ended by a settle or a cancel (EVENTS.md 1.7).
    pub fn is_live(&self) -> bool {
        !self.status.is_ended()
    }
}

/// A batch sub-order's status (EVENTS.md 1.7; SCHEMA.md 1.3 `batch_orders.status`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BatchStatus {
    /// Open, never filled.
    Open,
    /// Open, filled before.
    PartiallyFilled,
    /// Nothing open, fills unpaid.
    Filled,
    /// Ended after fills.
    Settled,
    /// Ended with nothing ever filled.
    Cancelled,
}

impl BatchStatus {
    /// Whether a record with this status has ended (`settled`, `cancelled`).
    pub fn is_ended(self) -> bool {
        match self {
            Self::Settled | Self::Cancelled => true,
            Self::Open | Self::PartiallyFilled | Self::Filled => false,
        }
    }
}
