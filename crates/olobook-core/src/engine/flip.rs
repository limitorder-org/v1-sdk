//! A FlipStrategy's `flip(C, pairId | tag << 206, restPos, probes)` replayed on the view (OLO_ROUTER "Flips";
//! BROKER_HOSTING "FlipStrategy: Flip to Make pairs, just in time", "The pair's version, and its move"; FlipStrategy
//! `flip`, `_flipPair`, `_movePair`, `_restMoved`, `_placeAt`, `_placeNear`, `_restable`, `_bidAmount`, `_cap` in
//! v1-periphery). `C` must be the market's current C (else `UnknownMarket`). The pair's version is its tag's, `C`'s for
//! 0; a pair not live in it, or a tag no older version of the market has, flips nothing. In `C`'s version the flip
//! claims the legs' eligible fills and adds them to the other leg: a filled bid's base into the ask (`claimToAmendRest`
//! where the ask rests, `claimToPlace` at its position or past a busy one where it does not), then a filled ask's quote
//! proceeds into the bid, as the largest bid they and the bid's open part escrow. A pair of an older version moves:
//! both legs cancelled there and rested again in `C`'s version, the fills added. A leg grows only to an amount the book
//! rests (worth the market's minQuote), and only when its stored amount grows.
//!
//! The legs are read from the view: their open units and unclaimed fills as simulated takes left them, the bindings
//! simulated flips wrote. A pair flips at most once on a view: what a take fills of a leg after its flip in the same
//! swap is not flipped again. A flip that reverts (the strategy disabled, the probes past 15, the clone paused, its seat
//! expired, retired, without an action the flip calls or without the market, every probe busy) changes nothing: the
//! router skips it.

use alloy_primitives::{Address, U256};

use crate::derived::balances::{AMEND, CANCEL, CLAIM, PLACE};
use crate::engine::overlay::{Overlay, SimOrder, position, versions};
use crate::engine::walk::land;
use crate::protocol::config_word::ConfigWord;
use crate::protocol::error::ArithmeticError;
use crate::protocol::grid::{Stored, base_within, meets_min_quote, quote_down};
use crate::protocol::ids::{MarketId, Pos, Tick};
use crate::state::types::FlipPair;
use crate::state::{PositionKey, VersionKey, attr};

/// The most probes a flip takes (FlipStrategy `BadProbes`; OloParams `MAX_PROBES`).
pub const MAX_PROBES: u8 = 15;

/// 2^112 − 1: 64 bits and 48 bits set.
const CAP: U256 = U256::from_limbs([u64::MAX, 0xFFFF_FFFF_FFFF, 0, 0]);

/// The amounts a FlipStrategy rests are capped below 2^112 (`_cap`).
pub(super) fn cap(amount: U256) -> U256 {
    amount.min(CAP)
}

/// One flip call: the strategy, the pair's id, its version's tag (0 for `C`'s; the strategy reads the 50 bits a tag
/// has) and the probes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlipCall {
    /// The FlipStrategy.
    pub strategy: Address,
    /// The pair's id.
    pub pair_id: u32,
    /// The pair's version's tag: its C's bits 174-223, 0 for the hop's own version.
    pub version_tag: u64,
    /// The probes.
    pub probes: u8,
}

/// What a flip did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FlipOutcome {
    /// The leg the strategy returns (OLO_ROUTER `REST_KNOWN | REST_BID | pos`): where the leg the flip grew rests in
    /// `C`'s version, and whether it is a bid; the bid when both grew; none when no leg grew.
    pub rest: Option<(Pos, bool)>,
    /// Every leg the flip grew, where it rests in `C`'s version, and whether it is a bid.
    pub grown: Vec<(Pos, bool)>,
}

/// Why a clone refuses its strategy's call (BROKER_HOSTING "Operators").
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CannotAct {
    /// The clone is paused.
    #[error("the clone is paused")]
    Paused,
    /// The strategy has no seat on the clone, never given or retired.
    #[error("the strategy has no seat on the clone")]
    NoSeat,
    /// The strategy's seat has expired.
    #[error("the strategy's seat on the clone has expired")]
    Expired,
    /// The seat has not every action the call needs.
    #[error("the strategy's seat on the clone lacks an action")]
    Action,
    /// The seat does not have the market.
    #[error("the strategy's seat on the clone lacks the market")]
    Market,
}

/// Why a flip reverts (the router skips it).
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum FlipRevert {
    /// The address is no FlipStrategy the state registered.
    #[error("not a registered FlipStrategy")]
    Unknown,
    /// `FlipDisabled()`.
    #[error("FlipDisabled")]
    Disabled,
    /// `BadProbes()`.
    #[error("BadProbes")]
    BadProbes,
    /// `UnknownMarket()`: `C` is not the market's current C.
    #[error("UnknownMarket")]
    UnknownMarket,
    /// The clone's own checks of the strategy's call.
    #[error("the clone refused the strategy's call: {0}")]
    NotOperator(CannotAct),
    /// Every probe busy (the book's `SlotBusy`).
    #[error("SlotBusy")]
    SlotBusy,
    /// An amount past what the arithmetic holds.
    #[error("{0}")]
    Arithmetic(#[from] ArithmeticError),
}

/// The flip on the view; the view unchanged when it reverts.
pub fn flip(
    view: &mut Overlay<'_>,
    c: U256,
    call: &FlipCall,
    now: u64,
) -> Result<FlipOutcome, FlipRevert> {
    view.attempt(|view| run(view, c, call, now))
}

/// Whether the flip, alone on the view, grows the pair's leg on the side `is_bid` names. The view is left as it was.
pub(super) fn grows_alone(
    view: &mut Overlay<'_>,
    c: U256,
    call: &FlipCall,
    now: u64,
    is_bid: bool,
) -> bool {
    let mut grows = false;
    // Refused whatever it does, so that its writes are undone.
    let undone = view.attempt(|view| {
        let done = run(view, c, call, now);
        grows = done.is_ok_and(|done| done.grown.iter().any(|(_, bid)| *bid == is_bid));
        Err::<(), ()>(())
    });
    undone.is_err() && grows
}

/// Who flips, for whom, under which seat.
struct Flipper {
    strategy: Address,
    clone: Address,
    pair_id: u32,
    market: MarketId,
    now: u64,
    min_quote: U256,
}

impl Flipper {
    /// The strategy of `pair`, for its clone, at the time `now`.
    fn of(view: &Overlay<'_>, pair: &FlipPair, now: u64) -> Result<Self, FlipRevert> {
        let book = view.state().book();
        let strategy = book.strategy(pair.strategy).ok_or(FlipRevert::Unknown)?;
        let market = book
            .market(pair.market_id)
            .ok_or(FlipRevert::UnknownMarket)?;
        Ok(Self {
            strategy: pair.strategy,
            clone: strategy.broker,
            pair_id: pair.pair_id,
            market: pair.market_id,
            now,
            min_quote: market.min_quote,
        })
    }

    /// The clone's checks of one call of the strategy (BROKER_HOSTING "Operators": seated, unexpired, the entry's
    /// actions, the market; the clone not paused).
    fn authorize(&self, view: &Overlay<'_>, needs: u16) -> Result<(), FlipRevert> {
        let book = view.state().book();
        let refused = |why| Err(FlipRevert::NotOperator(why));
        if book.broker(self.clone).is_none_or(|broker| broker.paused) {
            return refused(CannotAct::Paused);
        }
        let Some(seat) = book
            .delegate((self.clone, self.strategy))
            .filter(|seat| !seat.retired)
        else {
            return refused(CannotAct::NoSeat);
        };
        if seat.expiry <= self.now {
            return refused(CannotAct::Expired);
        }
        if !seat.all_markets && seat.market_permissions.get(&self.market) != Some(&true) {
            return refused(CannotAct::Market);
        }
        if seat.actions & needs != needs {
            return refused(CannotAct::Action);
        }
        Ok(())
    }

    /// `_restable`: `amount` stores at least a unit, worth the market's minQuote at `tick`.
    fn restable(&self, tick: Tick, amount: U256) -> Result<bool, FlipRevert> {
        Ok(meets_min_quote(stored_of(amount)?, tick, self.min_quote)?)
    }

    /// Rests the clone's order of `amount` at `key` (a place or a modify: the order's fills paid) and binds it to the
    /// pair.
    fn rest(
        &self,
        view: &mut Overlay<'_>,
        key: PositionKey,
        is_bid: bool,
        tick: Tick,
        amount: U256,
    ) -> Result<(), FlipRevert> {
        let stored = Stored::of(amount)?;
        let order = SimOrder {
            maker: self.clone,
            owner: attr(view.state(), self.clone),
            is_bid,
            tick,
            q: stored.q,
            open: stored.units,
        };
        view.rest_pool(key, order);
        view.bind(self.strategy, key, self.pair_id);
        Ok(())
    }
}

/// `amount` as an order stores it (`_storedOf`: toUnits' units × 10^q).
fn stored_of(amount: U256) -> Result<U256, ArithmeticError> {
    Stored::of(amount)?.amount()
}

/// `_bidAmount`: the largest base a bid at `tick` escrows within `quote` (quoteUp at most `quote`), capped.
fn bid_amount(quote: U256, tick: Tick) -> U256 {
    // Past 2^256 the amount is past the cap.
    base_within(quote, tick).map_or_else(|_| cap(U256::MAX), cap)
}

/// A leg as `_leg` reads it in a version: live when the clone's order at the pair's position is on the leg's side, at
/// its tick, holds something open or unclaimed and is bound to the pair; else empty, and busy when the position holds
/// any order.
#[derive(Clone, Copy, Debug)]
struct Leg {
    pos: Pos,
    tick: Tick,
    live: bool,
    busy: bool,
    open: U256,
    filled: U256,
}

impl Leg {
    fn read(
        view: &Overlay<'_>,
        who: &Flipper,
        version: VersionKey,
        pair: &FlipPair,
        is_bid: bool,
    ) -> Result<Self, FlipRevert> {
        let (pos, tick) = if is_bid {
            (pair.bid_pos, pair.bid_tick)
        } else {
            (pair.ask_pos, pair.ask_tick)
        };
        let key = position(version, pos);
        let order = view.pool(key);
        let open = match order {
            Some(o) => Stored {
                q: o.q,
                units: o.open,
            }
            .amount()?,
            None => U256::ZERO,
        };
        let filled = view.pool_unclaimed(key);
        let holds = !open.is_zero() || !filled.is_zero();
        let live = holds
            && order.is_some_and(|o| o.maker == who.clone && o.is_bid == is_bid && o.tick == tick)
            && view.binding(who.strategy, key) == Some(who.pair_id);
        Ok(if live {
            Self {
                pos,
                tick,
                live,
                busy: false,
                open,
                filled,
            }
        } else {
            Self {
                pos,
                tick,
                live,
                busy: holds,
                open: U256::ZERO,
                filled: U256::ZERO,
            }
        })
    }

    /// A leg goes on its own: fills, and nothing open or fills of at least the policy's minimum.
    fn goes(&self, min_eligible: U256) -> bool {
        !self.filled.is_zero() && (self.open.is_zero() || self.filled >= min_eligible)
    }
}

/// `_placeAt`: the place word's position and probes for a leg at `pos`, never in `other`.
fn place_at(pos: Pos, busy: bool, other: Pos, probes: u8) -> (Pos, u8) {
    let gap = other.0.wrapping_sub(pos.0);
    // `other` 1 .. probes past the position (a gap of 0 wraps past any probes).
    if gap.wrapping_sub(1) < u32::from(probes) {
        if busy {
            // gap ≥ 1 and gap − 1 < probes: probes ≥ 1.
            return (Pos(other.0.wrapping_add(1)), probes.saturating_sub(1));
        }
        // gap − 1 < probes ≤ 15: it fits.
        return (pos, u8::try_from(gap.wrapping_sub(1)).unwrap_or(probes));
    }
    (pos, probes)
}

/// `_placeNear`: `_placeAt` where the strategy reads whether the leg's position is busy only when the other leg's
/// position is within the probes.
fn place_near(
    view: &Overlay<'_>,
    version: VersionKey,
    pos: Pos,
    other: Pos,
    probes: u8,
) -> (Pos, u8) {
    // Positions wrap at 2^32, as the book's do; a gap of 0 wraps past any probes.
    let gap = other.0.wrapping_sub(pos.0);
    let busy =
        probes != 0 && gap.wrapping_sub(1) < u32::from(probes) && view.busy(position(version, pos));
    place_at(pos, busy, other, probes)
}

/// The book's place of the leg: the first free of the word's position and probes.
fn landing(
    view: &Overlay<'_>,
    version: VersionKey,
    (pos, probes): (Pos, u8),
) -> Result<Pos, FlipRevert> {
    land(view, version, pos, probes).ok_or(FlipRevert::SlotBusy)
}

fn run(
    view: &mut Overlay<'_>,
    c: U256,
    call: &FlipCall,
    now: u64,
) -> Result<FlipOutcome, FlipRevert> {
    let state = view.state();
    let strategy = state
        .book()
        .strategy(call.strategy)
        .ok_or(FlipRevert::Unknown)?;
    if !strategy.enabled {
        return Err(FlipRevert::Disabled);
    }
    if call.probes > MAX_PROBES {
        return Err(FlipRevert::BadProbes);
    }
    // `_checkCurrent(c)`: the market's current C, exactly.
    let hop = view.version_of(c).ok_or(FlipRevert::UnknownMarket)?;
    let market = state
        .book()
        .market(hop.0)
        .ok_or(FlipRevert::UnknownMarket)?;
    if market.current_version != hop.1 {
        return Err(FlipRevert::UnknownMarket);
    }
    // The pair's version: the 50 bits of a tag the strategy reads (`order >> 206`), `C`'s for none; an older version
    // of this market only, a tag no version has holding no pair.
    let tag = call.version_tag & ((1u64 << 50) - 1);
    let src = if tag == 0 {
        Some(hop.1)
    } else {
        versions(state, hop.0).into_iter().find(|v| {
            view.config_word((hop.0, *v))
                .is_some_and(|w| ConfigWord::decode(w).tag() == tag)
        })
    };
    let Some(src) = src.filter(|v| *v <= hop.1) else {
        return Ok(FlipOutcome::default());
    };
    let Some(pair) = state
        .book()
        .flip_pair((call.strategy, call.pair_id))
        .filter(|p| p.market_id == hop.0 && p.version == src)
        .copied()
    else {
        return Ok(FlipOutcome::default());
    };
    if view.was_flipped(call.strategy, call.pair_id) {
        return Ok(FlipOutcome::default());
    }
    let who = Flipper::of(view, &pair, now)?;
    let min_eligible = strategy.min_eligible_filled;
    if src == hop.1 {
        flip_pair(view, &who, hop, &pair, (call.probes, min_eligible))
    } else {
        move_pair(
            view,
            &who,
            (hop.0, src),
            hop,
            &pair,
            (call.probes, min_eligible),
        )
    }
}

/// `_flipPair` in `C`'s version: `min_eligible` the policy's for a flip, 0 for an `amendPair`.
fn flip_pair(
    view: &mut Overlay<'_>,
    who: &Flipper,
    version: VersionKey,
    pair: &FlipPair,
    (probes, min_eligible): (u8, U256),
) -> Result<FlipOutcome, FlipRevert> {
    let mut bid = Leg::read(view, who, version, pair, true)?;
    let mut ask = Leg::read(view, who, version, pair, false)?;
    let mut bid_go = bid.goes(min_eligible);
    let mut ask_go = ask.goes(min_eligible);
    // A leg about to be modified pays all its fills: they flip too.
    if ask_go && !bid.filled.is_zero() {
        bid_go = true;
    }
    if bid_go && ask.live && !ask.filled.is_zero() {
        ask_go = true;
    }
    if !bid_go && !ask_go {
        return Ok(FlipOutcome::default());
    }
    view.mark_flipped(who.strategy, who.pair_id);
    let op = ArithmeticError { op: "a flip's leg" };
    let mut out = FlipOutcome::default();
    let mut ask_paid = false;
    if bid_go {
        // The bid's base, all of it, into the ask.
        let amount = cap(ask.open.checked_add(bid.filled).ok_or(op)?);
        let fits = who.restable(ask.tick, amount)?;
        let grows = fits && (!ask.live || stored_of(amount)? > ask.open);
        if ask.live && fits && (grows || !ask.filled.is_zero()) {
            // claimToAmendRest: the bid's claim, then the ask's modify (which pays the ask's fills).
            who.authorize(view, CLAIM | AMEND)?;
            view.claim_pool(position(version, bid.pos));
            let size = if grows { amount } else { ask.open };
            who.rest(view, position(version, ask.pos), false, ask.tick, size)?;
            ask_paid = true;
            if grows {
                out.grown.push((ask.pos, false));
                out.rest = Some((ask.pos, false));
            }
            bid.live = !bid.open.is_zero();
        } else if !ask.live && grows {
            // claimToPlace: the bid's claim, then the ask's place at its position or past a busy one.
            who.authorize(view, CLAIM | PLACE)?;
            view.claim_pool(position(version, bid.pos));
            let word = place_at(ask.pos, ask.busy, bid.pos, probes);
            ask.pos = landing(view, version, word)?;
            who.rest(view, position(version, ask.pos), false, ask.tick, amount)?;
            out.grown.push((ask.pos, false));
            out.rest = Some((ask.pos, false));
            bid.live = !bid.open.is_zero();
        } else if bid.open.is_zero() {
            // A filled bid too small to rest as an ask, or to add to it: its base to the account.
            who.authorize(view, CLAIM)?;
            view.claim_pool(position(version, bid.pos));
            bid.live = false;
        }
    }
    if ask_go {
        // The ask's proceeds, all of them, into the bid, over what its open part escrows.
        let open = if bid.live { bid.open } else { U256::ZERO };
        let quote = quote_down(ask.filled, ask.tick)?
            .checked_add(quote_down(open, bid.tick)?)
            .ok_or(op)?;
        let amount = bid_amount(quote, bid.tick);
        let grows = stored_of(amount)? > open && who.restable(bid.tick, amount)?;
        if bid.live && grows {
            // amend, or claimToAmendRest: the ask's claim, then the bid's modify.
            who.authorize(view, if ask_paid { AMEND } else { CLAIM | AMEND })?;
            if !ask_paid {
                view.claim_pool(position(version, ask.pos));
            }
            who.rest(view, position(version, bid.pos), true, bid.tick, amount)?;
        } else if !bid.live && grows {
            // place, or claimToPlace: the ask's claim, then the bid's place.
            who.authorize(view, if ask_paid { PLACE } else { CLAIM | PLACE })?;
            if !ask_paid {
                view.claim_pool(position(version, ask.pos));
            }
            let word = place_at(bid.pos, bid.busy, ask.pos, probes);
            bid.pos = landing(view, version, word)?;
            who.rest(view, position(version, bid.pos), true, bid.tick, amount)?;
        } else {
            // Proceeds too small to rest a unit more: claimed once the ask has nothing open.
            if !ask_paid && ask.open.is_zero() {
                who.authorize(view, CLAIM)?;
                view.claim_pool(position(version, ask.pos));
            }
            return Ok(out);
        }
        out.grown.push((bid.pos, true));
        out.rest = Some((bid.pos, true));
    }
    Ok(out)
}

/// `_movePair` from `src` into `C`'s version, the legs at their own positions.
fn move_pair(
    view: &mut Overlay<'_>,
    who: &Flipper,
    src: VersionKey,
    version: VersionKey,
    pair: &FlipPair,
    (probes, min_eligible): (u8, U256),
) -> Result<FlipOutcome, FlipRevert> {
    let bid = Leg::read(view, who, src, pair, true)?;
    let ask = Leg::read(view, who, src, pair, false)?;
    if !bid.goes(min_eligible) && !ask.goes(min_eligible) {
        return Ok(FlipOutcome::default());
    }
    view.mark_flipped(who.strategy, who.pair_id);
    let op = ArithmeticError { op: "a moved leg" };
    // Both legs cancelled in `src`, fills and all, into the clone's book account.
    for leg in [&bid, &ask] {
        if leg.live {
            who.authorize(view, CANCEL)?;
            view.end_pool(position(src, leg.pos));
        }
    }
    let mut out = FlipOutcome::default();
    let (mut bid_pos, mut ask_pos) = (bid.pos, ask.pos);
    // The ask with its open base and the bid's fills, only when they add a stored unit.
    let mut amount = cap(ask.open.checked_add(bid.filled).ok_or(op)?);
    if stored_of(amount)? <= ask.open {
        amount = ask.open;
    }
    if who.restable(ask.tick, amount)? {
        who.authorize(view, PLACE)?;
        let word = place_near(view, version, ask_pos, bid_pos, probes);
        ask_pos = landing(view, version, word)?;
        who.rest(view, position(version, ask_pos), false, ask.tick, amount)?;
        // `_restMoved` logs it only when it grew.
        if stored_of(amount)? > ask.open {
            out.grown.push((ask_pos, false));
        }
        if !bid.filled.is_zero() {
            out.rest = Some((ask_pos, false));
        }
    }
    // The bid as the largest its open part's escrow and the ask's proceeds buy.
    let quote = quote_down(bid.open, bid.tick)?
        .checked_add(quote_down(ask.filled, ask.tick)?)
        .ok_or(op)?;
    let mut amount = bid_amount(quote, bid.tick);
    if amount > bid.open && stored_of(amount)? <= bid.open {
        amount = bid.open;
    }
    if who.restable(bid.tick, amount)? {
        who.authorize(view, PLACE)?;
        let word = place_near(view, version, bid_pos, ask_pos, probes);
        bid_pos = landing(view, version, word)?;
        who.rest(view, position(version, bid_pos), true, bid.tick, amount)?;
        if stored_of(amount)? > bid.open {
            out.grown.push((bid_pos, true));
        }
        if !ask.filled.is_zero() {
            out.rest = Some((bid_pos, true));
        }
    }
    Ok(out)
}

mod amend;
pub(in crate::engine) use amend::{LegAfter, PROBE_SHIFT, amend_pair};

#[cfg(test)]
mod tests;
