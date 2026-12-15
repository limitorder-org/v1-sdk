//! Flip to Make pairs' pending flips as just-in-time orders of a router hop (ALGORITHMS 7.3; OLO_ROUTER "Flips", "How
//! an SDK builds a swap"; BROKER_HOSTING "FlipStrategy: Flip to Make pairs, just in time"). A flip-pending leg's pair
//! (ALGORITHMS 7.3) whose other leg is on the side a take consumes is flipped on the view as a FLIPS hop of the
//! market's current version flips it (`engine::flip`): the other leg grows in the current version, where it rests or
//! where it lands past a busy position, and a pair of an older version moves there. A take that wants it names that
//! position in its list as an ordinary pool entry at the leg's tick, and its hop carries FLIPS and the flip: the
//! strategy, the pair's id in the position field, the probes, the entry's offset and the pair's version tag (0 for the
//! current version). The take fills what the leg holds, what rested before the flip included. Direct takes on the book
//! cannot flip; only a route's hop carries flips.

use alloy_primitives::Address;
use std::collections::BTreeSet;

use crate::derived::balances::flip_pending;
use crate::engine::error::EngineError;
use crate::engine::flip::{FlipCall, flip};
use crate::engine::overlay::{Overlay, current_version, position};
use crate::engine::positions::REST_PROBES;
use crate::protocol::config_word::ConfigWord;
use crate::protocol::ids::MarketId;
use crate::protocol::router_words::Flip;
use crate::protocol::take_list::{Segment, TakeList, pool_entry_offsets};
use crate::state::{OrderKey, PositionKey};

/// A pending flip done on the view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JitOrder {
    /// The FlipStrategy.
    pub strategy: Address,
    /// The pair.
    pub pair_id: u32,
    /// The pair's version's tag, 0 when the pair lives in the market's current version.
    pub version_tag: u64,
    /// The probes the flip sends.
    pub probes: u8,
    /// Where the grown leg rests in the market's current version.
    pub leg: PositionKey,
    /// Whether the grown leg is a bid.
    pub is_bid: bool,
}

/// The pending flips of `market`'s pairs whose grown leg a take consuming bids (a sell) or asks (a buy) fills, done on
/// the view in pair order; the clones in `exclude` (the taker's own) left out. A flip the strategy would refuse (its
/// seat, every probe busy) is not done.
pub fn place_pending(
    view: &mut Overlay<'_>,
    market: MarketId,
    consumes_bids: bool,
    exclude: &BTreeSet<Address>,
) -> Result<Vec<JitOrder>, EngineError> {
    let state = view.state();
    let current = current_version(state, market).ok_or(EngineError::UnknownMarket(market))?;
    let c = view
        .config_word(current)
        .ok_or(EngineError::UnknownMarket(market))?;
    // "Now": the state's cursor time (ALGORITHMS.md 1.2), which the seat's expiry is compared with.
    let time = state.book().cursor().time;
    let mut out = Vec::new();
    for (_, pair) in state.book().flip_pairs() {
        if pair.market_id != market {
            continue;
        }
        let Some(strategy) = state.book().strategy(pair.strategy) else {
            continue;
        };
        if exclude.contains(&strategy.broker) {
            continue;
        }
        // The filled leg r is on the other side: its flip grows the leg on the consumed side.
        let r = if consumes_bids {
            pair.ask_pos
        } else {
            pair.bid_pos
        };
        let pending = flip_pending(state, (market, pair.version, r))
            .map_err(|_| EngineError::NothingExecutable)?;
        if !pending.is_some_and(|j| j.pair_id == pair.pair_id && j.is_bid == consumes_bids) {
            continue;
        }
        let version_tag = if pair.version == current.1 {
            0
        } else {
            view.config_word((market, pair.version))
                .map_or(0, |w| ConfigWord::decode(w).tag())
        };
        let call = FlipCall {
            strategy: pair.strategy,
            pair_id: pair.pair_id,
            version_tag,
            probes: REST_PROBES,
        };
        let Ok(done) = flip(view, c, &call, time) else {
            continue;
        };
        if let Some((pos, is_bid)) = done.grown.into_iter().find(|g| g.1 == consumes_bids) {
            out.push(JitOrder {
                strategy: pair.strategy,
                pair_id: pair.pair_id,
                version_tag,
                probes: REST_PROBES,
                leg: position(current, pos),
                is_bid,
            });
        }
    }
    Ok(out)
}

/// The flips of a hop's list, in the order they were done: each JIT order whose leg the list names, with the byte
/// offset of its first pool entry there.
pub fn flips_of(list: &TakeList, jit: &[JitOrder]) -> Vec<Flip> {
    let offsets = pool_entry_offsets(list).unwrap_or_default();
    let entries: Vec<_> = list
        .segments
        .iter()
        .flat_map(|s| match s {
            Segment::Pool(entries) => entries.clone(),
            Segment::Batch(_) => Vec::new(),
        })
        .zip(offsets)
        .collect();
    let mut out = Vec::new();
    for j in jit {
        let Some((_, offset)) = entries.iter().find(|(entry, _)| entry.pos == j.leg.2) else {
            continue;
        };
        let Ok(entry) = u16::try_from(*offset) else {
            continue;
        };
        out.push(Flip {
            strategy: j.strategy,
            pair_id: j.pair_id,
            // Not read by FlipStrategy (OLO_ROUTER "Flips"): the leg's position.
            rest_pos: j.leg.2,
            probes: j.probes,
            entry,
            version_tag: j.version_tag,
        });
    }
    out
}

/// The JIT orders' keys, which a quote names neither as absorbers nor as backups (a flip runs,
/// and costs, whether the take reaches its leg or not).
pub fn keys(jit: &[JitOrder]) -> BTreeSet<OrderKey> {
    jit.iter().map(|j| OrderKey::Pool(j.leg)).collect()
}

#[cfg(test)]
mod tests;
