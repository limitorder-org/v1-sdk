//! Flip-pending legs (ALGORITHMS.md 7.3): a Flip to Make pair's leg whose fill a flip of the pair would claim now and
//! add to the pair's other leg, and the JIT order that shows it; a pair's legs (EVENTS.md 5.6: the clone's live record
//! at a position bound to the pair, on its side, at its tick, in its version); the actions a flip calls (v1-periphery
//! FlipStrategy `_flipPair`; BROKER_HOSTING "FlipStrategy: Flip to Make pairs, just in time"). The reducer counts the
//! JIT orders in the hourly values (9.2); the derived layer's balances (7.2, 7.3) and the engine's JIT levels and flips
//! reuse the rule.

use alloy_primitives::{Address, U256};
use thiserror::Error;

use crate::protocol::error::ArithmeticError;
use crate::protocol::grid::{Stored, base_within, meets_min_quote, quote_down};
use crate::protocol::ids::{MarketId, Pos, Tick, VersionNo};
use crate::state::deployment::{DeploymentState, PositionKey};
use crate::state::types::{FlipPair, Market, PoolOrder};

/// A seat's action bit a flip calls (ALGORITHMS.md 7.3 condition 5; BROKER_HOSTING, the actions table): place.
pub const PLACE: u16 = 1;
/// Amend (a modify).
pub const AMEND: u16 = 2;
/// Cancel.
pub const CANCEL: u16 = 4;
/// Claim.
pub const CLAIM: u16 = 8;

/// Why a leg could not be judged: an amount past its bound, or a live record of a market the state does not list.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub(crate) enum FlipPendingError {
    /// An exact computation failed.
    #[error("arithmetic: {0}")]
    Arithmetic(#[from] ArithmeticError),
    /// The state has no market of this id.
    #[error("no market {0:?}")]
    UnknownMarket(MarketId),
}

/// A flip-pending leg `r` of a pair and the JIT order its fill shows (ALGORITHMS.md 7.3): what a flip of the pair
/// adds to its other leg `O`, of size `n − o`, on `O`'s side at `O`'s tick in the market's current version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlipJit {
    /// The clone whose leg it is.
    pub clone: Address,
    /// The clone's FlipStrategy.
    pub strategy: Address,
    /// The pair.
    pub pair_id: u32,
    /// The pair's version: older than the market's current one when the flip moves it.
    pub pair_version: VersionNo,
    /// `O`'s side: a bid for a filled ask leg, an ask for a filled bid leg.
    pub is_bid: bool,
    /// `O`'s tick.
    pub tick: Tick,
    /// `O`'s position in the pair's version.
    pub pos: Pos,
    /// `o`: `O`'s open, 0 when that leg is empty.
    pub open: U256,
    /// `n`: the stored amount `O` would hold.
    pub stored: U256,
}

impl FlipJit {
    /// The JIT order's size, `n − o` (ALGORITHMS.md 7.3): above 0, since a flip-pending leg has `n > o`.
    pub fn size(&self) -> U256 {
        self.stored.saturating_sub(self.open)
    }
}

/// A pair's leg on one side (EVENTS.md 5.6): the clone's live record at the pair's position for that side, on that
/// side, at the pair's tick for it, in the pair's version, at a position bound to the pair; none when that leg is
/// empty.
pub fn pair_leg<'a>(
    state: &'a DeploymentState,
    pair: &FlipPair,
    clone: Address,
    is_bid: bool,
) -> Option<&'a PoolOrder> {
    let (pos, tick) = if is_bid {
        (pair.bid_pos, pair.bid_tick)
    } else {
        (pair.ask_pos, pair.ask_tick)
    };
    let book = state.book();
    let bound = book.binding((pair.strategy, pair.market_id, pair.version, pos));
    book.position((pair.market_id, pair.version, pos))
        .filter(|record| {
            bound == Some(pair.pair_id)
                && record.is_live()
                && record.maker == clone
                && record.is_bid == is_bid
                && record.tick == tick
        })
}

/// The live pair the pool order at `key` is a leg of, and whether its bid leg, as `clone`'s FlipStrategy takes it for one
/// (TRANSACTIONS 3, "Amending a leg"; EVENTS.md 5.6): the pair its position is bound to, the order that pair's
/// [`pair_leg`] on one side, in the market's current version. None for any other order, whatever pair it was placed for:
/// one whose pair has ended or names another position, one at another tick or on the other side, one in a position no
/// leg rested in, one of an older version.
pub fn leg_at(
    state: &DeploymentState,
    clone: Address,
    key: PositionKey,
) -> Option<(&FlipPair, bool)> {
    let (market, version, pos) = key;
    let book = state.book();
    if book.market(market)?.current_version != version {
        return None;
    }
    let strategy = book.broker(clone)?.strategy?;
    // A live pair bound in the market's current version is in that version: a strategy moves a pair only into the
    // current one, and never to another market.
    let pair_id = book.binding((strategy, market, version, pos))?;
    let pair = book.flip_pair((strategy, pair_id))?;
    let is_bid = book.position(key)?.is_bid;
    let at = if is_bid { pair.bid_pos } else { pair.ask_pos };
    (at == pos && pair_leg(state, pair, clone, is_bid).is_some()).then_some((pair, is_bid))
}

/// Whether a leg goes on its own (ALGORITHMS.md 7.3 condition 3): `unclaimed > 0`, and `open` 0 or `unclaimed` at
/// least the policy's `minEligibleFilled`.
fn goes(leg: &PoolOrder, min_eligible: U256) -> bool {
    !leg.unclaimed.is_zero() && (leg.open.is_zero() || leg.unclaimed >= min_eligible)
}

/// 2^112 − 1, the most an order's amount can be, at which FlipStrategy caps what it rests (`_cap`): 64 bits and 48 bits
/// set.
const CAP: U256 = U256::from_limbs([u64::MAX, 0xFFFF_FFFF_FFFF, 0, 0]);

/// The largest bid at `tick` that `quote` escrows (ALGORITHMS.md 7.3 condition 4; `_bidAmount`): one past 256 bits,
/// `base_within`'s only error at a tick of the grid, counts as 2^112 − 1.
fn bid_within(quote: U256, tick: Tick) -> U256 {
    base_within(quote, tick).unwrap_or(CAP)
}

/// The stored amount of `amount` (`_storedOf`).
fn stored_of(amount: U256) -> Result<U256, ArithmeticError> {
    Stored::of(amount)?.amount()
}

/// Whether the book rests `amount` at `tick` (`_restable`): a stored amount worth the market's minQuote.
fn restable(market: &Market, tick: Tick, amount: U256) -> Result<bool, ArithmeticError> {
    meets_min_quote(stored_of(amount)?, tick, market.min_quote)
}

/// Every action a flip of `pair` calls, both legs counted (ALGORITHMS.md 7.3 condition 5), `r` one of its legs and
/// `other` the other (none when empty). A pair of an older version moves: place, amend, cancel and claim. In the
/// market's current version (v1-periphery FlipStrategy `_flipPair`), first the bid's fills, all of them, into the ask:
/// claim and amend where the ask rests, the bid's base fits it and grows it or the ask has fills of its own to pay;
/// claim and place where the ask is empty and the base grows it; else claim alone for a bid with nothing open. Then the
/// ask's proceeds into the bid: amend where the bid still rests, place where it is empty or the first step claimed it
/// empty, each with the ask's claim unless the ask's modify paid it; else claim alone for an ask with nothing open.
fn flip_actions(
    market: &Market,
    pair: &FlipPair,
    (r, other): (&PoolOrder, Option<&PoolOrder>),
    min_eligible: U256,
) -> Result<u16, ArithmeticError> {
    if pair.version != market.current_version {
        return Ok(PLACE | AMEND | CANCEL | CLAIM);
    }
    let (bid, ask) = if r.is_bid {
        (Some(r), other)
    } else {
        (other, Some(r))
    };
    let filled = |leg: Option<&PoolOrder>| leg.map_or(U256::ZERO, |leg| leg.unclaimed);
    let open = |leg: Option<&PoolOrder>| leg.map_or(U256::ZERO, |leg| leg.open);
    let mut bid_go = bid.is_some_and(|leg| goes(leg, min_eligible));
    let mut ask_go = ask.is_some_and(|leg| goes(leg, min_eligible));
    // A leg about to be modified pays all its fills: they flip too.
    bid_go |= ask_go && !filled(bid).is_zero();
    ask_go |= bid_go && ask.is_some() && !filled(ask).is_zero();
    let op = ArithmeticError { op: "a flip's leg" };
    let (mut actions, mut ask_paid, mut bid_live) = (0, false, bid.is_some());
    if bid_go {
        let amount = open(ask).checked_add(filled(bid)).ok_or(op)?.min(CAP);
        let fits = restable(market, pair.ask_tick, amount)?;
        let grows = fits && (ask.is_none() || stored_of(amount)? > open(ask));
        if ask.is_some() && fits && (grows || !filled(ask).is_zero()) {
            (actions, ask_paid, bid_live) = (CLAIM | AMEND, true, !open(bid).is_zero());
        } else if ask.is_none() && grows {
            (actions, bid_live) = (CLAIM | PLACE, !open(bid).is_zero());
        } else if open(bid).is_zero() {
            (actions, bid_live) = (CLAIM, false);
        }
    }
    if ask_go {
        let o = if bid_live { open(bid) } else { U256::ZERO };
        let quote = quote_down(filled(ask), pair.ask_tick)?
            .checked_add(quote_down(o, pair.bid_tick)?)
            .ok_or(op)?;
        let amount = bid_within(quote, pair.bid_tick).min(CAP);
        let claim = if ask_paid { 0 } else { CLAIM };
        if stored_of(amount)? > o && restable(market, pair.bid_tick, amount)? {
            actions |= claim | if bid_live { AMEND } else { PLACE };
        } else if open(ask).is_zero() {
            actions |= claim;
        }
    }
    Ok(actions)
}

/// The flip of a flip-pending leg, or none when any condition of ALGORITHMS.md 7.3 fails, at `now`, unix seconds: a
/// read's own time, the block time of the state's cursor (1.2), or for an hourly value the hour itself (9.2). Batch
/// sub-orders are never flip-pending (a pair's legs are pool orders).
pub(crate) fn flip_pending(
    state: &DeploymentState,
    key: PositionKey,
    now: u64,
) -> Result<Option<FlipJit>, FlipPendingError> {
    let book = state.book();
    let Some(r) = book.position(key).filter(|r| r.is_live()) else {
        return Ok(None);
    };
    // 1. a registered clone with a strategy whose policy is enabled; the clone not paused.
    let clone = r.maker;
    let Some(broker) = book.broker(clone) else {
        return Ok(None);
    };
    let Some(strategy) = broker.strategy else {
        return Ok(None);
    };
    let Some(policy) = book.strategy(strategy) else {
        return Ok(None);
    };
    if !policy.enabled || broker.paused {
        return Ok(None);
    }
    // 2. a leg of a live pair of the strategy, with unclaimed fills; O the pair's other leg.
    let Some(pair_id) = book.binding((strategy, key.0, key.1, key.2)) else {
        return Ok(None);
    };
    let Some(pair) = book.flip_pair((strategy, pair_id)) else {
        return Ok(None);
    };
    if pair_leg(state, pair, clone, r.is_bid).is_none_or(|leg| leg != r) || r.unclaimed.is_zero() {
        return Ok(None);
    }
    let other = pair_leg(state, pair, clone, !r.is_bid);
    let o = other.map_or(U256::ZERO, |leg| leg.open);
    // 3. not "nothing to flip": r or O goes on its own, and a flip that flips one leg flips the other's fills too.
    let min_eligible = policy.min_eligible_filled;
    if !(goes(r, min_eligible) || other.is_some_and(|leg| goes(leg, min_eligible))) {
        return Ok(None);
    }
    // 4. the flip grows O to a size the book rests.
    let market = book
        .market(key.0)
        .ok_or(FlipPendingError::UnknownMarket(key.0))?;
    let (o_pos, o_tick) = if r.is_bid {
        (pair.ask_pos, pair.ask_tick)
    } else {
        (pair.bid_pos, pair.bid_tick)
    };
    let op = ArithmeticError {
        op: "a flip's other leg",
    };
    let n = if r.is_bid {
        // r bought base: it all goes into the ask.
        stored_of(o.checked_add(r.unclaimed).ok_or(op)?)?
    } else {
        // r sold base: its proceeds without the maker part, and what O's open escrows, buy the largest bid.
        let quote = quote_down(r.unclaimed, r.tick)?
            .checked_add(quote_down(o, o_tick)?)
            .ok_or(op)?;
        stored_of(bid_within(quote, o_tick))?
    };
    if n <= o || !meets_min_quote(n, o_tick, market.min_quote)? {
        return Ok(None);
    }
    // 5. the strategy's seat on the clone, with every action the pair's flip calls, both legs counted.
    let Some(seat) = book.delegate((clone, strategy)) else {
        return Ok(None);
    };
    let needs = flip_actions(market, pair, (r, other), min_eligible)?;
    let allowed = seat.all_markets || seat.market_permissions.get(&key.0) == Some(&true);
    if seat.retired || seat.expiry <= now || seat.actions & needs != needs || !allowed {
        return Ok(None);
    }
    Ok(Some(FlipJit {
        clone,
        strategy,
        pair_id,
        pair_version: pair.version,
        is_bid: !r.is_bid,
        tick: o_tick,
        pos: o_pos,
        open: o,
        stored: n,
    }))
}
