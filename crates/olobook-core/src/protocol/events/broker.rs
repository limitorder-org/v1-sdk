//! The BrokerFactory's and its clones' events (EVENTS.md 3.4).

use alloy_primitives::{Address, U256};

use crate::protocol::abi::{Fields, bits_clear, bits_u16, bits_u64};
use crate::protocol::error::DecodeError;
use crate::protocol::events::{CloneEvent, RawLog};
use crate::protocol::ids::MarketId;

/// `BrokerCreated(address indexed owner, address indexed broker)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BrokerCreated {
    /// The clone's owner.
    pub owner: Address,
    /// The clone.
    pub clone: Address,
}

/// A delegate's seat, `DelegateAdded`'s `seat` word: expiry 0-63, generation 64-127, actions 128-143, allMarkets 144,
/// bits 145-255 zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Seat {
    /// Unix seconds from which the seat is expired.
    pub expiry: u64,
    /// The seat's generation.
    pub generation: u64,
    /// The actions it may take (a factory seat's 0 is logged as every action).
    pub actions: u16,
    /// Every market, or only those it is permitted.
    pub all_markets: bool,
}

/// `MarketPermission(address indexed who, uint64 indexed generation, uint32 indexed marketId, bool allowed)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MarketPermission {
    /// The delegate.
    pub who: Address,
    /// The generation the permission is of.
    pub generation: u64,
    /// The market.
    pub market_id: MarketId,
    /// Allowed or not.
    pub allowed: bool,
}

/// `DelegateInflowSet(address indexed who, address indexed token, uint256 remaining, uint64 generation, bool set)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DelegateInflowSet {
    /// The delegate.
    pub who: Address,
    /// The token.
    pub token: Address,
    /// The cap left.
    pub remaining: U256,
    /// The generation the cap is of.
    pub generation: u64,
    /// Whether a cap is set.
    pub set: bool,
}

/// A clone's token movement: `Deposited` (`by` the actor), `Withdrew` and `Rescued` (`by` the owner).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CloneFlow {
    /// The actor or the owner the event names.
    pub by: Address,
    /// The token.
    pub token: Address,
    /// The amount.
    pub amount: U256,
}

pub(super) fn broker_created(log: &RawLog) -> Result<BrokerCreated, DecodeError> {
    let fields = Fields::fixed(log, "BrokerCreated", 3, 0)?;
    Ok(BrokerCreated {
        owner: fields.topic_address(1, "owner")?,
        clone: fields.topic_address(2, "broker")?,
    })
}

pub(super) fn initialized(log: &RawLog) -> Result<CloneEvent, DecodeError> {
    let fields = Fields::fixed(log, "Initialized", 2, 0)?;
    Ok(CloneEvent::Initialized {
        owner: fields.topic_address(1, "owner")?,
    })
}

pub(super) fn paused_set(log: &RawLog) -> Result<CloneEvent, DecodeError> {
    let fields = Fields::fixed(log, "PausedSet", 1, 1)?;
    Ok(CloneEvent::PausedSet {
        paused: fields.bool(0, "paused")?,
    })
}

pub(super) fn delegate_added(log: &RawLog) -> Result<CloneEvent, DecodeError> {
    const EVENT: &str = "DelegateAdded";
    let fields = Fields::fixed(log, EVENT, 2, 1)?;
    let seat = fields.word(0)?;
    if !bits_clear(seat, 145, 111) {
        return Err(DecodeError::ReservedBits {
            event: EVENT,
            field: "seat",
        });
    }
    Ok(CloneEvent::DelegateAdded {
        who: fields.topic_address(1, "who")?,
        seat: Seat {
            expiry: bits_u64(seat, 0, 64),
            generation: bits_u64(seat, 64, 64),
            actions: bits_u16(seat, 128),
            all_markets: !bits_clear(seat, 144, 1),
        },
    })
}

pub(super) fn delegate_updated(log: &RawLog) -> Result<CloneEvent, DecodeError> {
    let fields = Fields::fixed(log, "DelegateUpdated", 2, 3)?;
    Ok(CloneEvent::DelegateUpdated {
        who: fields.topic_address(1, "who")?,
        all_markets: fields.bool(0, "allMarkets")?,
        actions: fields.narrow(fields.uint(1, 16, "actions")?, 16, "actions")?,
        expiry: fields.narrow(fields.uint(2, 64, "expiry")?, 64, "expiry")?,
    })
}

pub(super) fn delegate_retired(log: &RawLog) -> Result<CloneEvent, DecodeError> {
    let fields = Fields::fixed(log, "DelegateRetired", 2, 1)?;
    Ok(CloneEvent::DelegateRetired {
        who: fields.topic_address(1, "who")?,
        generation: fields.narrow(fields.uint(0, 64, "generation")?, 64, "generation")?,
    })
}

pub(super) fn market_permission(log: &RawLog) -> Result<CloneEvent, DecodeError> {
    let fields = Fields::fixed(log, "MarketPermission", 4, 1)?;
    Ok(CloneEvent::MarketPermission(MarketPermission {
        who: fields.topic_address(1, "who")?,
        generation: fields.narrow(fields.topic_uint(2, 64, "generation")?, 64, "generation")?,
        market_id: MarketId(fields.narrow(
            fields.topic_uint(3, 32, "marketId")?,
            32,
            "marketId",
        )?),
        allowed: fields.bool(0, "allowed")?,
    }))
}

pub(super) fn delegate_inflow_set(log: &RawLog) -> Result<CloneEvent, DecodeError> {
    let fields = Fields::fixed(log, "DelegateInflowSet", 3, 3)?;
    Ok(CloneEvent::DelegateInflowSet(DelegateInflowSet {
        who: fields.topic_address(1, "who")?,
        token: fields.topic_address(2, "token")?,
        remaining: fields.word(0)?,
        generation: fields.narrow(fields.uint(1, 64, "generation")?, 64, "generation")?,
        set: fields.bool(2, "set")?,
    }))
}

/// `Deposited`, `Withdrew` or `Rescued`: two indexed addresses and an amount.
fn flow(log: &RawLog, event: &'static str, by: &'static str) -> Result<CloneFlow, DecodeError> {
    let fields = Fields::fixed(log, event, 3, 1)?;
    Ok(CloneFlow {
        by: fields.topic_address(1, by)?,
        token: fields.topic_address(2, "token")?,
        amount: fields.word(0)?,
    })
}

pub(super) fn deposited(log: &RawLog) -> Result<CloneEvent, DecodeError> {
    flow(log, "Deposited", "actor").map(CloneEvent::Deposited)
}

pub(super) fn withdrew(log: &RawLog) -> Result<CloneEvent, DecodeError> {
    flow(log, "Withdrew", "owner").map(CloneEvent::Withdrew)
}

pub(super) fn rescued(log: &RawLog) -> Result<CloneEvent, DecodeError> {
    flow(log, "Rescued", "owner").map(CloneEvent::Rescued)
}

pub(super) fn nonces_invalidated(log: &RawLog) -> Result<CloneEvent, DecodeError> {
    let fields = Fields::fixed(log, "NoncesInvalidated", 2, 1)?;
    Ok(CloneEvent::NoncesInvalidated {
        signer: fields.topic_address(1, "signer")?,
        next: fields.word(0)?,
    })
}
