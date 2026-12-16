//! A market's take window (STATE.md 2, `TakeWindow` and `WindowTake`; 4.1): the takes of the last 24 hours, oldest
//! first, and the last one dropped from the front.

use alloy_primitives::U256;
use std::collections::VecDeque;

use crate::protocol::ids::{Ordinal, Tick, VersionNo};

/// A market's takes of the last 24 hours (STATE.md 4.1).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TakeWindow {
    /// Oldest first.
    pub takes: VecDeque<WindowTake>,
    /// The last take dropped from the front.
    pub before: Option<WindowTake>,
}

/// One take of a window (STATE.md 2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowTake {
    /// The `Take`'s position (sub_index 0).
    pub ordinal: Ordinal,
    /// Its block time, unix seconds.
    pub time: u64,
    /// The version it filled.
    pub version: VersionNo,
    /// `buyBase`.
    pub is_buy: bool,
    /// Base wei.
    pub base: U256,
    /// Quote wei before the fee.
    pub quote: U256,
    /// The fee, quote wei.
    pub fee: U256,
    /// The tick of its first record's order.
    pub first_tick: Tick,
    /// The tick of its last record's order.
    pub last_tick: Tick,
}
