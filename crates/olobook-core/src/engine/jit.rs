//! Flip to Make pairs' pending flips as just-in-time orders of a router hop (ALGORITHMS 7.3; TRANSACTIONS 3, "Flips";
//! OLO_ROUTER "Flips", "How an SDK builds a swap"; BROKER_HOSTING "FlipStrategy: Flip to Make pairs, just in time"). A
//! flip-pending leg's flip grows its pair's other leg, on the side a take may consume: to a pick, what the flip adds is
//! an order of its own at that leg's tick ([`pending`]). The flips a take carries are run on the view as a FLIPS hop of
//! the market's current version runs them ([`run`], `engine::flip`): each leg grows in the current version, where it
//! rests or where it lands past a busy position, and a pair of an older version moves there. The take's list names the
//! leg as an ordinary pool entry at its tick, and the hop carries FLIPS and the flip ([`flips_of`]): the strategy, the
//! pair's id in the position field, the probes, the entry's offset and the pair's version tag (0 for the current
//! version). The take fills what the leg holds, what rested before the flip included. Takes on the book itself cannot
//! flip; only a route's hop carries flips.

use alloy_primitives::{Address, U256};
use std::collections::{BTreeMap, BTreeSet};

use crate::engine::book::BookOrder;
use crate::engine::error::EngineError;
use crate::engine::flip::{FlipCall, cap, flip, grows_alone};
use crate::engine::overlay::{Overlay, SimOrder, current_version, position};
use crate::engine::positions::REST_PROBES;
use crate::protocol::config_word::ConfigWord;
use crate::protocol::grid::Stored;
use crate::protocol::ids::{MarketId, Pos, Tick};
use crate::protocol::router_words::Flip;
use crate::protocol::take_list::{Segment, TakeList, pool_entry_offsets};
use crate::state::formulas::flip::{FlipPendingError, flip_pending};
use crate::state::types::FlipPair;
use crate::state::{OrderKey, PositionKey, VersionKey, attr};

/// A pending flip a take may carry (ALGORITHMS 7.3): the pair, and what its flip adds to the leg it grows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JitOrder {
    /// The pair's Broker clone.
    pub clone: Address,
    /// The FlipStrategy, which the router calls.
    pub strategy: Address,
    /// The pair.
    pub pair_id: u32,
    /// The pair's version's tag, 0 when the pair lives in the market's current version.
    pub version_tag: u64,
    /// Whether the leg the flip grows is a bid.
    pub is_bid: bool,
    /// The leg's tick, where it fills.
    pub tick: Tick,
    /// What the flip adds to the leg, base wei: `n − o`, `n` at most the 2^112 − 1 that a leg rests (`_cap`).
    pub quantity: U256,
    /// Where the leg rests in the market's current version.
    pub leg: PositionKey,
}

/// A pair: its strategy, and its id there.
pub(crate) type Pair = (Address, u32);

impl JitOrder {
    pub(crate) fn pair(&self) -> Pair {
        (self.strategy, self.pair_id)
    }
}

/// The pending flips of `market`'s pairs whose leg a take consuming bids (a sale) or asks (a buy) fills, by strategy
/// address, then pair id, which is their order in a call (TRANSACTIONS 3, "Flips"), each with what it adds as an order
/// ([`pending_of`]).
pub(crate) fn pending(
    view: &Overlay<'_>,
    market: MarketId,
    consumes_bids: bool,
    exclude: &BTreeSet<Address>,
) -> Result<Vec<(JitOrder, BookOrder)>, EngineError> {
    let pairs = view.state().book().flip_pairs().map(|(_, pair)| pair);
    pairs
        .filter(|pair| pair.market_id == market)
        .filter_map(|pair| pending_of(view, pair, consumes_bids, exclude).transpose())
        .collect()
}

/// The markets that a pending flip brings an order to on the side a take there consumes: `consumes_bids` says whether
/// that is its bids, or nothing of a market that is not asked about. One with a flip that cannot be judged is among
/// them: a take there is refused for it.
pub(crate) fn brought_to(
    view: &Overlay<'_>,
    consumes_bids: impl Fn(MarketId) -> Option<bool>,
    exclude: &BTreeSet<Address>,
) -> BTreeSet<MarketId> {
    let pairs = view.state().book().flip_pairs().map(|(_, pair)| pair);
    pairs
        .filter(|pair| {
            consumes_bids(pair.market_id)
                .is_some_and(|bids| !matches!(pending_of(view, pair, bids, exclude), Ok(None)))
        })
        .map(|pair| pair.market_id)
        .collect()
}

/// `pair`'s pending flip, when a take consuming bids or asks fills the leg that it grows, with what it adds as an
/// order: the leg's, open for that alone, in the units the grown leg is stored in. To the current version, which a take
/// with flips fills, a pair of an older one that moves there adds its whole leg, what rested in the older one included
/// (ALGORITHMS 7.3). One that adds less than a unit adds no order. The pairs of the clones in `exclude` (the taker's
/// own) are left out.
fn pending_of(
    view: &Overlay<'_>,
    pair: &FlipPair,
    consumes_bids: bool,
    exclude: &BTreeSet<Address>,
) -> Result<Option<(JitOrder, BookOrder)>, EngineError> {
    let (state, market) = (view.state(), pair.market_id);
    let current = current_version(state, market).ok_or(EngineError::UnknownMarket(market))?;
    // "Now": the state's cursor time (ALGORITHMS.md 1.2), which the seat's expiry is compared with.
    let now = state.book().cursor().time;
    // The filled leg is on the other side: its flip grows the leg on the consumed side.
    let filled = if consumes_bids {
        pair.ask_pos
    } else {
        pair.bid_pos
    };
    let Some(jit) = flip_pending(state, (market, pair.version, filled), now)? else {
        return Ok(None);
    };
    // The position's record may be another pair's leg, or on this side.
    let this = (jit.strategy, jit.pair_id) == (pair.strategy, pair.pair_id);
    if !this || jit.is_bid != consumes_bids || exclude.contains(&jit.clone) {
        return Ok(None);
    }
    let version_tag = if pair.version == current.1 {
        0
    } else {
        view.config_word((market, pair.version))
            .map(|c| ConfigWord::decode(c).tag())
            .ok_or(EngineError::UnknownVersion(market, pair.version))?
    };
    // The most a leg rests (`_cap`).
    let stored = cap(jit.stored);
    let grows = stored.saturating_sub(jit.open);
    let flip = JitOrder {
        clone: jit.clone,
        strategy: jit.strategy,
        pair_id: jit.pair_id,
        version_tag,
        is_bid: jit.is_bid,
        tick: jit.tick,
        quantity: grows,
        leg: position(current, jit.pos),
    };
    let adds = if version_tag == 0 { grows } else { stored };
    let order = added(view, &flip, (adds, stored))?;
    Ok((order.order.open > 0).then_some((flip, order)))
}

/// The `adds` that `flip` brings to its leg, stored as `stored` once grown, as an order: whole units of the grown leg's
/// `10^q`.
fn added(
    view: &Overlay<'_>,
    flip: &JitOrder,
    (adds, stored): (U256, U256),
) -> Result<BookOrder, EngineError> {
    let q = Stored::of(stored)?.q;
    let (units, _) =
        crate::protocol::amount::div_rem(adds, crate::protocol::amount::pow10(u32::from(q))?)?;
    let open = u32::try_from(units).map_err(|_| crate::protocol::error::ArithmeticError {
        op: "a flip's units",
    })?;
    Ok(BookOrder {
        key: OrderKey::Pool(flip.leg),
        version: flip.leg.1,
        order: SimOrder {
            maker: flip.clone,
            owner: attr(view.state(), flip.clone),
            is_bid: flip.is_bid,
            tick: flip.tick,
            q,
            open,
        },
        crossing: false,
    })
}

impl From<FlipPendingError> for EngineError {
    fn from(error: FlipPendingError) -> Self {
        match error {
            FlipPendingError::Arithmetic(e) => Self::Arithmetic(e),
            FlipPendingError::UnknownMarket(market) => Self::UnknownMarket(market),
        }
    }
}

/// The probes each flip is sent with (OLO_ROUTER "Flips").
pub(super) const PROBES: u8 = REST_PROBES;

/// The version a FLIPS hop of `market` fills, its C, and "now", the state's cursor time (ALGORITHMS.md 1.2).
fn hop(view: &Overlay<'_>, market: MarketId) -> Result<(VersionKey, U256, u64), EngineError> {
    let unknown = EngineError::UnknownMarket(market);
    let current = current_version(view.state(), market).ok_or(unknown)?;
    let c = view.config_word(current).ok_or(unknown)?;
    Ok((current, c, view.state().book().cursor().time))
}

/// A flip as the router calls it.
fn call_of(jit: &JitOrder) -> FlipCall {
    FlipCall {
        strategy: jit.strategy,
        pair_id: jit.pair_id,
        version_tag: jit.version_tag,
        probes: PROBES,
    }
}

/// Runs `flips` on the view, in the order given, as a FLIPS hop of `market`'s current version runs them before its
/// take: those that grew their leg, each with the position the leg now rests in. One that reverts, which the router
/// skips, or that grows no leg of its side is left out.
pub(crate) fn run(
    view: &mut Overlay<'_>,
    market: MarketId,
    flips: &[JitOrder],
) -> Result<Vec<JitOrder>, EngineError> {
    run_each(view, market, flips, |_, _| {})
}

/// Whether `jit` alone grows its leg on the view, which is left as it was.
pub(crate) fn lands_alone(
    view: &mut Overlay<'_>,
    market: MarketId,
    jit: &JitOrder,
) -> Result<bool, EngineError> {
    let (_, c, now) = hop(view, market)?;
    Ok(grows_alone(view, c, &call_of(jit), now, jit.is_bid))
}

/// The pairs whose flip, run alone, finds no place or reverts: asked of flips that contend for no place.
pub(crate) fn landless(
    view: &Overlay<'_>,
    market: MarketId,
    flips: &[JitOrder],
) -> Result<BTreeSet<Pair>, EngineError> {
    let (_, c, now) = hop(view, market)?;
    let mut alone = view.clone();
    let grows = |jit: &JitOrder| grows_alone(&mut alone, c, &call_of(jit), now, jit.is_bid);
    let grown: Vec<bool> = flips.iter().map(grows).collect();
    let landless = flips.iter().zip(grown).filter(|(_, grows)| !grows);
    Ok(landless.map(|(jit, _)| jit.pair()).collect())
}

/// As [`run`], on `running`, a copy of `view` that the flips before these have run on, where the places of a pair's
/// legs stay busy to the others once its flip claims or moves them. So each of these has its place whichever of the
/// others run: one fewer leaves a place more, and a place that another would free is none.
pub(crate) fn run_apart<'a>(
    view: &Overlay<'a>,
    running: &mut Overlay<'a>,
    market: MarketId,
    flips: &[JitOrder],
) -> Result<Vec<JitOrder>, EngineError> {
    let book = view.state().book();
    run_each(running, market, flips, |running, jit| {
        let Some(pair) = book.flip_pair(jit.pair()) else {
            return;
        };
        for pos in [pair.bid_pos, pair.ask_pos] {
            let key = position((pair.market_id, pair.version), pos);
            if let Some(order) = view.pool(key).filter(|_| !running.busy(key)) {
                running.rest_pool(key, order);
            }
        }
    })
}

/// The pairs of `flips` that may contend for a place with another of them, and whether the flip of one may free a place
/// for another. A leg lands at its position or on one of the probes past it, or past the pair's other leg when that is
/// among them (BROKER_HOSTING "FlipStrategy", `_placeAt`): so two pairs contend only within the probes of a leg.
pub(crate) fn contending(view: &Overlay<'_>, flips: &[JitOrder]) -> (BTreeSet<Pair>, bool) {
    let book = view.state().book();
    let mut legs: Vec<(Pos, Pair, bool)> = Vec::new();
    for jit in flips {
        let Some(pair) = book.flip_pair(jit.pair()) else {
            continue;
        };
        for pos in [pair.bid_pos, pair.ask_pos] {
            // A leg of its own there leaves the place when it flips.
            let order = view.pool((pair.market_id, pair.version, pos));
            let leaves = order.is_some_and(|order| order.maker == jit.clone);
            legs.push((pos, jit.pair(), leaves));
        }
    }
    legs.sort_unstable();
    // Groups of legs each within reach of the one before; a probe wraps past 2^32 − 1 (OLO_INDEXING 3), and so may a
    // group: they start after a gap.
    let near = |(at, ..): &(Pos, Pair, bool), (next, ..): &(Pos, Pair, bool)| {
        next.0.wrapping_sub(at.0) <= u32::from(PROBES)
    };
    let gap = legs
        .iter()
        .zip(legs.iter().skip(1))
        .position(|(a, b)| !near(a, b));
    legs.rotate_left(gap.map_or(0, |at| at.saturating_add(1)));
    let (mut contending, mut frees) = (BTreeSet::new(), false);
    for group in legs.chunk_by(near) {
        let pairs: BTreeSet<Pair> = group.iter().map(|(_, pair, _)| *pair).collect();
        if pairs.len() > 1 {
            contending.extend(pairs);
            frees |= group.iter().any(|(.., leaves)| *leaves);
        }
    }
    (contending, frees)
}

fn run_each<'a>(
    view: &mut Overlay<'a>,
    market: MarketId,
    flips: &[JitOrder],
    after: impl Fn(&mut Overlay<'a>, &JitOrder),
) -> Result<Vec<JitOrder>, EngineError> {
    let (current, c, now) = hop(view, market)?;
    let mut grown = Vec::new();
    for jit in flips {
        let legs = flip(view, c, &call_of(jit), now).map_or_else(|_| Vec::new(), |done| done.grown);
        if let Some((pos, _)) = legs.into_iter().find(|(_, is_bid)| *is_bid == jit.is_bid) {
            grown.push(JitOrder {
                leg: position(current, pos),
                ..*jit
            });
        }
        after(view, jit);
    }
    Ok(grown)
}

/// The hop's flips (OLO_ROUTER "Interface"), in the order given: each flip whose leg the list names, with the byte
/// offset of the leg's entry there.
pub fn flips_of(list: &TakeList, flips: &[JitOrder]) -> Result<Vec<Flip>, EngineError> {
    let offsets = pool_entry_offsets(list).map_err(|_| EngineError::NothingExecutable)?;
    let positions = list.segments.iter().flat_map(|segment| match segment {
        Segment::Pool(entries) => entries.as_slice(),
        Segment::Batch(_) => &[],
    });
    let entries: BTreeMap<_, _> = positions.map(|entry| entry.pos).zip(offsets).collect();
    let mut out = Vec::new();
    for jit in flips {
        let Some(offset) = entries.get(&jit.leg.2) else {
            continue;
        };
        out.push(Flip {
            strategy: jit.strategy,
            pair_id: jit.pair_id,
            // Not read by FlipStrategy (OLO_ROUTER "Flips"): the leg's position.
            rest_pos: jit.leg.2,
            probes: PROBES,
            // A list the router takes is at most 65,535 bytes long (OLO_ROUTER "Interface").
            entry: u16::try_from(*offset).map_err(|_| EngineError::NothingExecutable)?,
            version_tag: jit.version_tag,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
