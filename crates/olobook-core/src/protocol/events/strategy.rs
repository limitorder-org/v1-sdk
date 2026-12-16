//! The FlipStrategyFactory's and its strategies' events (EVENTS.md 3.5: the pair strategy, Flip to Make pairs; OI 4.5).

use alloy_primitives::{Address, U256};

use crate::protocol::abi::{Fields, bits, bits_clear, bits_u16, bits_u32};
use crate::protocol::error::DecodeError;
use crate::protocol::events::{RawLog, StrategyEvent};
use crate::protocol::ids::{MarketId, Pos, Tick, VersionNo};

/// `StrategyCreated(address indexed owner, address indexed broker, address indexed strategy)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StrategyCreated {
    /// The broker's owner, the caller.
    pub owner: Address,
    /// The broker: a registered clone, when the strategy counts (EVENTS.md 2.1, 5.5).
    pub broker: Address,
    /// The strategy.
    pub strategy: Address,
}

pub(super) fn strategy_created(log: &RawLog) -> Result<StrategyCreated, DecodeError> {
    let fields = Fields::fixed(log, "StrategyCreated", 4, 0)?;
    Ok(StrategyCreated {
        owner: fields.topic_address(1, "owner")?,
        broker: fields.topic_address(2, "broker")?,
        strategy: fields.topic_address(3, "strategy")?,
    })
}

pub(super) fn initialized(log: &RawLog) -> Result<StrategyEvent, DecodeError> {
    let fields = Fields::fixed(log, "Initialized", 3, 0)?;
    Ok(StrategyEvent::Initialized {
        owner: fields.topic_address(1, "owner")?,
        broker: fields.topic_address(2, "broker")?,
    })
}

/// `PolicySet((bool enabled, uint112 minEligibleFilled) policy)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Policy {
    /// Whether flips run.
    pub enabled: bool,
    /// The least unclaimed fill, base wei, a leg flips at while it is still open.
    pub min_eligible_filled: U256,
}

/// `Flipped`'s `leg` word: tick 0-25, isBid 26, stored 27-138, pos 144-175, marketId 176-207, the
/// version it rests in 208-223, the version its fills were in 224-239; bits 139-143 and 240-255 zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlipLeg {
    /// The leg's tick.
    pub tick: Tick,
    /// Its side.
    pub is_bid: bool,
    /// The base wei it holds once stored.
    pub stored: U256,
    /// Its position.
    pub pos: Pos,
    /// The market.
    pub market_id: MarketId,
    /// The version it rests in, the market's current one.
    pub version: VersionNo,
    /// The version its fills were in: the same, or the older one a moved pair came from.
    pub from_version: VersionNo,
}

/// `PairSet`'s and `PairCancelled`'s `pair` word: bidPos 0-31, askPos 32-63, bidTick 64-89, askTick 90-115, marketId
/// 176-207, version 208-223; bits 116-175 and 224-255 zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PairWord {
    /// The bid leg's position.
    pub bid_pos: Pos,
    /// The ask leg's position.
    pub ask_pos: Pos,
    /// The bid leg's tick.
    pub bid_tick: Tick,
    /// The ask leg's tick.
    pub ask_tick: Tick,
    /// The market.
    pub market_id: MarketId,
    /// The pair's version.
    pub version: VersionNo,
}

/// A `leg` word, or none when a reserved bit is set.
pub fn flip_leg(word: U256) -> Option<FlipLeg> {
    (bits_clear(word, 139, 5) && bits_clear(word, 240, 16)).then(|| FlipLeg {
        tick: Tick(bits_u32(word, 0, 26)),
        is_bid: !bits_clear(word, 26, 1),
        stored: bits(word, 27, 112),
        pos: Pos(bits_u32(word, 144, 32)),
        market_id: MarketId(bits_u32(word, 176, 32)),
        version: VersionNo(bits_u16(word, 208)),
        from_version: VersionNo(bits_u16(word, 224)),
    })
}

/// A `pair` word, or none when a reserved bit is set.
pub fn pair_word(word: U256) -> Option<PairWord> {
    (bits_clear(word, 116, 60) && bits_clear(word, 224, 32)).then(|| PairWord {
        bid_pos: Pos(bits_u32(word, 0, 32)),
        ask_pos: Pos(bits_u32(word, 32, 32)),
        bid_tick: Tick(bits_u32(word, 64, 26)),
        ask_tick: Tick(bits_u32(word, 90, 26)),
        market_id: MarketId(bits_u32(word, 176, 32)),
        version: VersionNo(bits_u16(word, 208)),
    })
}

pub(super) fn policy_set(log: &RawLog) -> Result<StrategyEvent, DecodeError> {
    let fields = Fields::fixed(log, "PolicySet", 1, 2)?;
    Ok(StrategyEvent::PolicySet(Policy {
        enabled: fields.bool(0, "enabled")?,
        min_eligible_filled: fields.uint(1, 112, "minEligibleFilled")?,
    }))
}

pub(super) fn flipped(log: &RawLog) -> Result<StrategyEvent, DecodeError> {
    const EVENT: &str = "Flipped";
    let fields = Fields::fixed(log, EVENT, 3, 1)?;
    let leg = flip_leg(fields.word(0)?).ok_or(DecodeError::ReservedBits {
        event: EVENT,
        field: "leg",
    })?;
    Ok(StrategyEvent::Flipped {
        caller: fields.topic_address(1, "caller")?,
        pair_id: fields.narrow(fields.topic_uint(2, 32, "pairId")?, 32, "pairId")?,
        leg,
    })
}

/// `PairSet(uint32 indexed pairId, uint256 pair)`'s or `PairCancelled`'s fields: the pair's id and word.
fn pair_fields(log: &RawLog, event: &'static str) -> Result<(u32, PairWord), DecodeError> {
    let fields = Fields::fixed(log, event, 2, 1)?;
    let pair = pair_word(fields.word(0)?).ok_or(DecodeError::ReservedBits {
        event,
        field: "pair",
    })?;
    let pair_id = fields.narrow(fields.topic_uint(1, 32, "pairId")?, 32, "pairId")?;
    Ok((pair_id, pair))
}

pub(super) fn pair_set(log: &RawLog) -> Result<StrategyEvent, DecodeError> {
    let (pair_id, pair) = pair_fields(log, "PairSet")?;
    Ok(StrategyEvent::PairSet { pair_id, pair })
}

pub(super) fn pair_cancelled(log: &RawLog) -> Result<StrategyEvent, DecodeError> {
    let (pair_id, pair) = pair_fields(log, "PairCancelled")?;
    Ok(StrategyEvent::PairCancelled { pair_id, pair })
}
