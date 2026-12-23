//! A FlipStrategy's `amendPair` replayed on the view (BROKER_HOSTING "FlipStrategy: Flip to Make pairs, just in time";
//! TRANSACTIONS 3, "Amending a leg"; FlipStrategy `amendPair`, `_flipPair`, `_amendLeg` in v1-periphery). The pair's
//! fills flip first, as a flip's do but whatever their size and whether or not the policy is enabled; then each leg,
//! the bid before the ask, rests at the tick the call gives it, with the call's amount, or with what it rests for 0:
//! by the clone's `amend` where the leg rests, unless it rests so already, and by its `place` where it is empty, at its
//! position or past a busy one. A leg that is empty stays so for 0.

use super::{FlipPair, FlipRevert, Overlay, Pos, Tick};
use super::{Flipper, Leg, U256, VersionKey, flip_pair, landing, place_at, position, stored_of};
use crate::derived::balances::{AMEND, PLACE};
use crate::protocol::calls::AmendPair;

/// Where a call's flags hold its probes (v1-periphery OloParams `PROBE_SHIFT`).
pub(in crate::engine) const PROBE_SHIFT: u32 = 4;

/// A leg after the call: where it rests, or last rested when it is empty, its tick, and what it rests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::engine) struct LegAfter {
    pub(in crate::engine) pos: Pos,
    pub(in crate::engine) tick: Tick,
    pub(in crate::engine) open: U256,
}

/// The bid leg and the ask leg of `pair`, live in its market's current version, as `call` leaves them at the time
/// `now`; what it wrote stays on the view, also when it reverts. A strategy that cannot act on its clone is refused
/// whatever the call would do, one that would change nothing too (TRANSACTIONS 3, "Refused at the view").
pub(in crate::engine) fn amend_pair(
    view: &mut Overlay<'_>,
    pair: &FlipPair,
    call: &AmendPair,
    now: u64,
) -> Result<(LegAfter, LegAfter), FlipRevert> {
    let who = Flipper::of(view, pair, now)?;
    who.authorize(view, 0)?;
    let version = (pair.market_id, pair.version);
    let probes = call.flags >> PROBE_SHIFT;
    let flipped = flip_pair(view, &who, version, pair, (probes, U256::ZERO))?;
    // A leg the flip placed again may rest past its position: the legs are read where the flip left them.
    let mut pair = *pair;
    for (pos, is_bid) in flipped.grown {
        if is_bid {
            pair.bid_pos = pos;
        } else {
            pair.ask_pos = pos;
        }
    }
    let bid = Leg::read(view, &who, version, &pair, true)?;
    let ask = Leg::read(view, &who, version, &pair, false)?;
    let to = (call.bid_tick, call.bid_amount);
    let bid = amend_leg(view, &who, version, (bid, true), to, (ask.pos, probes))?;
    let to = (call.ask_tick, call.ask_amount);
    let ask = amend_leg(view, &who, version, (ask, false), to, (bid.pos, probes))?;
    Ok((bid, ask))
}

/// `_amendLeg`: the leg, a bid or not, to `tick` with `amount`; `other` is where the other leg rests, which a place
/// keeps clear of.
fn amend_leg(
    view: &mut Overlay<'_>,
    who: &Flipper,
    version: VersionKey,
    (leg, is_bid): (Leg, bool),
    (tick, amount): (Tick, U256),
    (other, probes): (Pos, u8),
) -> Result<LegAfter, FlipRevert> {
    let next = if amount.is_zero() { leg.open } else { amount };
    let (pos, changes) = if leg.live {
        (leg.pos, tick != leg.tick || next != leg.open)
    } else if next.is_zero() {
        (leg.pos, false)
    } else {
        who.authorize(view, PLACE)?;
        let word = place_at(leg.pos, leg.busy, other, probes);
        (landing(view, version, word)?, true)
    };
    if changes {
        if leg.live {
            who.authorize(view, AMEND)?;
        }
        who.rest(view, position(version, pos), is_bid, tick, next)?;
    }
    Ok(LegAfter {
        pos,
        tick,
        open: stored_of(next)?,
    })
}
