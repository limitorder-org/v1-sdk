//! An amend of a Flip to Make leg (TRANSACTIONS 2, "Through a Broker clone"; 3, "Amending a leg"; BACKEND_API 1.5, 3.6):
//! the clone's strategy's `amendPair`, the order's side at its new tick with its new amount, always written so that the
//! calldata holds what it spends, the other side at the pair's own tick with 0, which keeps what rests there. It is
//! refused at the view when the strategy would not make it, and never falls back to the clone's `amend`, which would
//! leave the pair at its old tick. The call is replayed on the view (`flip::amend_pair`), for both legs as it would
//! leave them.

use alloy_primitives::{Address, U256};

use super::{BuildError, Planned, place_flags};
use crate::engine::error::EngineError;
use crate::engine::flip::{self, CannotAct, FlipRevert};
use crate::engine::overlay::Overlay;
use crate::protocol::calls::{AmendPair, Call};
use crate::protocol::ids::{Pos, Tick};
use crate::protocol::intent::{Illegal, Intent};
use crate::state::types::FlipPair;

/// The probes of a leg placed again (TRANSACTIONS 3, "Amending a leg").
const PROBES: u8 = 7;

/// Why a Flip to Make leg is not amended (TRANSACTIONS 3, "Amending a leg", "Refused at the view"; BACKEND_API 1.5),
/// beside what no amend rests (`TickOutOfRange` in [`EngineError::Refused`], [`EngineError::BelowMinQuote`]) and a leg to
/// place again whose every position is busy, [`EngineError::NoFreePosition`]. New refusals may come in a minor version:
/// a caller's match keeps an arm for others.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum LegRefusal {
    /// The pair's bid would not stay below its ask (`BadPair`): names the tick or the price.
    #[error("the pair's bid would not be below its ask")]
    BidNotBelowAsk,
    /// More than an order holds, 2^112 − 1 (`BadPair`): names the quantity.
    #[error("more than an order holds")]
    AmountTooLarge,
    /// The strategy cannot act on the clone: names `via`.
    #[error("the clone's strategy cannot act: {0}")]
    CannotAct(CannotAct),
}

/// A leg as an `amendPair` would leave it at the view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExpectedLeg {
    /// Its position: where it rests, or where an empty leg last did.
    pub pos: Pos,
    /// Its tick.
    pub tick: Tick,
    /// What it rests, base wei, as the book stores it: 0 for an empty leg.
    pub quantity: U256,
}

/// The pair of an amended leg as the call would leave it at the view (BACKEND_API 3.6, `expectedPair`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExpectedPair {
    /// The clone, whose strategy the call goes to.
    pub clone: Address,
    /// The pair's id in that strategy.
    pub pair_id: u32,
    /// Its bid leg.
    pub bid: ExpectedLeg,
    /// Its ask leg.
    pub ask: ExpectedLeg,
}

/// The `amendPair` that moves the leg of `pair`, one of `clone`'s, on the side `is_bid` names to `new_tick` with
/// `new_quantity`, an order the book would rest: never 0, the strategy's word for what the leg rests already.
pub(super) fn amend(
    view: &Overlay<'_>,
    intent: &Intent,
    clone: Address,
    (pair, is_bid): (&FlipPair, bool),
    (new_tick, new_quantity): (Tick, U256),
) -> Result<Planned, BuildError> {
    let book = view.state().book();
    let (bid_tick, bid_amount, ask_tick, ask_amount) = if is_bid {
        (new_tick, new_quantity, pair.ask_tick, U256::ZERO)
    } else {
        (pair.bid_tick, U256::ZERO, new_tick, new_quantity)
    };
    if bid_tick >= ask_tick {
        return Err(LegRefusal::BidNotBelowAsk.into());
    }
    if flip::cap(new_quantity) != new_quantity {
        return Err(LegRefusal::AmountTooLarge.into());
    }
    let version = (pair.market_id, pair.version);
    let call = AmendPair {
        c: view
            .config_word(version)
            .ok_or(EngineError::UnknownVersion(version.0, version.1))?,
        pair_id: pair.pair_id,
        bid_tick,
        bid_amount,
        ask_tick,
        ask_amount,
        flags: place_flags(intent) | PROBES << flip::PROBE_SHIFT,
    };
    let after = flip::amend_pair(&mut view.clone(), pair, &call, book.cursor().time);
    let (bid, ask) = after.map_err(refusal)?;
    let leg = |leg: flip::LegAfter| ExpectedLeg {
        pos: leg.pos,
        tick: leg.tick,
        quantity: leg.open,
    };
    Ok(Planned {
        // The clone pulls what the call pays, never its strategy (TRANSACTIONS 4).
        spender: clone,
        order_side: Some(is_bid),
        expected_pair: Some(ExpectedPair {
            clone,
            pair_id: pair.pair_id,
            bid: leg(bid),
            ask: leg(ask),
        }),
        ..Planned::of(Call::Strategy(call), pair.strategy)
    })
}

/// A call the strategy's replay reverts, as the build refuses it.
fn refusal(revert: FlipRevert) -> BuildError {
    match revert {
        FlipRevert::NotOperator(why) => LegRefusal::CannotAct(why).into(),
        FlipRevert::SlotBusy => EngineError::NoFreePosition.into(),
        FlipRevert::Arithmetic(e) => EngineError::Arithmetic(e).into(),
        // A flip's alone: the plan names a strategy, a market and probes that the state and the call can have.
        FlipRevert::Unknown
        | FlipRevert::Disabled
        | FlipRevert::BadProbes
        | FlipRevert::UnknownMarket => BuildError::Illegal(Illegal { parameter: "via" }),
    }
}
