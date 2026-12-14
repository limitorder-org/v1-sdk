//! Pool order records (STATE.md 2, `PoolOrder`; EVENTS.md 1.7; OLO_INDEXING 5.3): one per incarnation of a
//! position, the columns of `pool_orders` (SCHEMA.md 3.5).

use alloy_primitives::{Address, B256, U256};
use num_bigint::BigUint;

use crate::protocol::ids::{Ordinal, Pos, Tick};

/// One incarnation of a pool position (STATE.md 2). Amounts are base wei of the order's q, except
/// `maker_part_total` (quote wei) and the proceeds and refunds kept per token (EVENTS.md 1.7).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PoolOrder {
    /// Its position.
    pub pos: Pos,
    /// The n-th order to rest in the position, from 1 (OLO_INDEXING 1.4).
    pub incarnation: u32,
    /// The maker, as logged.
    pub maker: Address,
    /// `attr(maker)` (EVENTS.md 1.4).
    pub owner: Address,
    /// Its side.
    pub is_bid: bool,
    /// Its current tick.
    pub tick: Tick,
    /// Its current q.
    pub q: u8,
    /// The tick it was placed at.
    pub placed_tick: Tick,
    /// The amount stored at the placement.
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
    /// Maker parts (rebates) paid, quote wei.
    pub maker_part_total: U256,
    /// Its status (EVENTS.md 1.7).
    pub status: PoolStatus,
    /// Modifications.
    pub modifications: u32,
    /// Its place in its tick's queue (STATE.md 5.1).
    pub queue: Option<Ordinal>,
    /// Its crossing class (STATE.md 5.2).
    pub crossing: Option<bool>,
    /// Its Saved vs taking reference (ALGORITHMS.md 8.2).
    pub svt: Option<SvtReference>,
    /// Its latest fill (EVENTS.md 4.11).
    pub last_fill: Option<FillRef>,
    /// The position of the log that created it.
    pub created: Ordinal,
    /// That log's transaction.
    pub created_tx: B256,
    /// That log's block time, unix seconds.
    pub created_time: u64,
    /// The position and block time of the log that ended it.
    pub closed: Option<(Ordinal, u64)>,
}

impl PoolOrder {
    /// Whether the order is live: open or unclaimed base wei left (EVENTS.md 4.6; OLO_INDEXING 5.1).
    pub fn is_live(&self) -> bool {
        !self.open.is_zero() || !self.unclaimed.is_zero()
    }
}

/// A pool order's status (EVENTS.md 1.7; SCHEMA.md 1.3 `pool_orders.status`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PoolStatus {
    /// Open, never filled.
    Open,
    /// Open, filled before.
    PartiallyFilled,
    /// Nothing open, fills unpaid.
    Filled,
    /// Ended by a claim with nothing open.
    Claimed,
    /// Ended by a cancel.
    Cancelled,
}

impl PoolStatus {
    /// Whether a record with this status has ended (`claimed`, `cancelled`).
    pub fn is_ended(self) -> bool {
        match self {
            Self::Claimed | Self::Cancelled => true,
            Self::Open | Self::PartiallyFilled | Self::Filled => false,
        }
    }
}

/// A record's latest fill (STATE.md 2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FillRef {
    /// The Take's block and log, the fill record's index in it.
    pub ordinal: Ordinal,
    /// The Take's block time.
    pub time: u64,
    /// The Take's transaction.
    pub tx: B256,
}

/// A placement's Saved vs taking reference (STATE.md 2; ALGORITHMS.md 8.2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SvtReference {
    /// The opposite best tick when it was placed.
    pub best_tick: Tick,
    /// The base the walk took.
    pub walk_base: U256,
    /// The walk's exact quote.
    pub walk_quote: Decimal,
}

/// An exact decimal `num / 10^exp` (STATE.md 2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decimal {
    /// The numerator.
    pub num: BigUint,
    /// The power of ten it is divided by.
    pub exp: u32,
}
