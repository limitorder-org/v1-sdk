//! Broker clones, their delegates and Hosting totals, flip strategies, their pairs and leg bindings (STATE.md 2:
//! `Broker`, `Delegate`, `Inflow`, `HostingTotal`, `FlipStrategy`, `FlipPair`, `BookState.bindings`; EVENTS.md 2.1,
//! 5.3 to 5.6; ALGORITHMS.md 11.2, 11.4).
//!
//! `Broker` here is STATE.md 2's type without its `delegates` and `hosting`: each delegate and each Hosting total
//! is an entity of its own (STATE.md 6.2, kinds 11 and 15).

use alloy_primitives::{Address, U256};
use std::collections::BTreeMap;

use crate::protocol::ids::{MarketId, Pos, Tick, VersionNo};

/// A registered Broker clone (STATE.md 2), without its delegates and Hosting totals: the entity of kind 10.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Broker {
    /// The clone.
    pub clone: Address,
    /// Its owner, fixed at its creation (EVENTS.md 1.4).
    pub owner: Address,
    /// Whether it is paused.
    pub paused: bool,
    /// Its strategy, when one was created for it (EVENTS.md 2.1).
    pub strategy: Option<Address>,
    /// The market of its first pool order record (EVENTS.md 7.5).
    pub home_market_id: Option<MarketId>,
    /// That record's placed tick.
    pub home_tick: Option<Tick>,
    /// `broker_transfers` rows with `attributed = false` (EVENTS.md 7.4).
    pub unknown_transfers: u32,
    /// The block of its `BrokerCreated`.
    pub created_block: u64,
    /// That block's time, unix seconds.
    pub created_time: u64,
}

/// A clone's delegate (STATE.md 2; EVENTS.md 5.4): the entity of kind 11.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Delegate {
    /// The seat's generation.
    pub generation: u64,
    /// When the seat expires, unix seconds.
    pub expiry: u64,
    /// The actions it may take, a bit mask.
    pub actions: u16,
    /// Whether it may act in every market.
    pub all_markets: bool,
    /// Whether it was retired.
    pub retired: bool,
    /// Its permission per market.
    pub market_permissions: BTreeMap<MarketId, bool>,
    /// What it may still move into the book per token.
    pub inflow: BTreeMap<Address, Inflow>,
}

/// A delegate's inflow allowance in one token (STATE.md 2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Inflow {
    /// What it may still move in.
    pub remaining: U256,
    /// Whether an allowance is set.
    pub set: bool,
}

/// A clone's Hosting total in one token (STATE.md 2; ALGORITHMS.md 11.2): the entity of kind 15.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HostingTotal {
    /// Deposited.
    pub deposited: U256,
    /// Withdrawn.
    pub withdrawn: U256,
    /// The deposits' value; `None` before the home market, or for a token not of it.
    pub deposited_value: Option<U256>,
    /// The withdrawals' value.
    pub withdrawn_value: Option<U256>,
}

/// A flip strategy (STATE.md 2; EVENTS.md 5.5, 5.6): the entity of kind 12.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlipStrategy {
    /// The strategy.
    pub strategy: Address,
    /// The registered clone it flips for (EVENTS.md 5.5).
    pub broker: Address,
    /// Its owner.
    pub owner: Address,
    /// Whether its policy is enabled (EVENTS.md 5.6).
    pub enabled: bool,
    /// The least unclaimed fill, base wei, a leg flips at while it is still open.
    pub min_eligible_filled: U256,
    /// The flips of its cancelled pairs, each pair's added at its `PairCancelled` (ALGORITHMS.md 11.4).
    pub retired_flips: u64,
    /// And their round trips.
    pub retired_round_trips: u64,
    /// The block of its `StrategyCreated`.
    pub created_block: u64,
}

/// A flip pair's key: the strategy and the pair's id (STATE.md 6.2, kind 16).
pub type FlipPairKey = (Address, u32);

/// A leg binding's key: the strategy, the market, the version and the position (STATE.md 6.2, kind 17). Its value is
/// the id of the pair whose leg the strategy last rested there (`legPairOf`, EVENTS.md 5.6).
pub type BindingKey = (Address, MarketId, VersionNo, Pos);

/// A live pair of a strategy (STATE.md 2; EVENTS.md 5.6; BROKER_HOSTING "FlipStrategy"): a bid leg and an ask leg of
/// one version of one market, the entity of kind 16.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlipPair {
    /// The strategy.
    pub strategy: Address,
    /// The pair's id.
    pub pair_id: u32,
    /// The market.
    pub market_id: MarketId,
    /// The version it lives in; a move raises it, the pair and its counts going on.
    pub version: VersionNo,
    /// The bid leg's position.
    pub bid_pos: Pos,
    /// The ask leg's position.
    pub ask_pos: Pos,
    /// The bid leg's tick.
    pub bid_tick: Tick,
    /// The ask leg's tick.
    pub ask_tick: Tick,
    /// Its `Flipped` logs that grew the bid leg (ALGORITHMS.md 11.4).
    pub bid_flips: u64,
    /// And the ask leg.
    pub ask_flips: u64,
}
