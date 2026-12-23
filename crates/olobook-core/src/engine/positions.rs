//! Picking a pool position for a place (OLO_INDEXING 6, "Picking a position"): a free position of the market's current
//! version, preferring used ones (a warmed range from `PoolWarmed`, or a dead position: a rewrite instead of a fresh
//! write), one picked at random among them, with up to 8 probes (a place takes at most 15, a takeThenRest's rest 7);
//! never a position, nor a probe window over one, where the maker holds a live order in an older version, nor one that
//! a live pair of the maker's FlipStrategy names, when the maker is a clone that has one (TRANSACTIONS 3, "Position"):
//! the strategy knows a pair's leg by its position (BROKER_HOSTING "FlipStrategy"). The core has no randomness
//! (CONTRIBUTING.md R2): the SDK passes a seed, and the draws are a fixed function of it (SplitMix64). What the
//! document leaves open (64 random tries, then a scan; a fresh position when none is used) is the reference
//! implementation's convention.

use alloy_primitives::Address;
use std::collections::BTreeSet;

use crate::engine::overlay::{Overlay, position};
use crate::protocol::ids::{MarketId, Pos};
use crate::state::VersionKey;

/// The probes a place sends by default (OLO_INDEXING 6: "send up to 8 probes").
pub const DEFAULT_PROBES: u8 = 8;
/// The most probes a place takes (OLO_INDEXING 3).
pub const PLACE_PROBES: u8 = 15;
/// The most probes a takeThenRest's rest takes (OLO_INDEXING 3).
pub const REST_PROBES: u8 = 7;

/// A picked position.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placement {
    /// The version the place rests in.
    pub version: VersionKey,
    /// The position.
    pub pos: Pos,
    /// The probes to send: the order lands on the first free one of `pos .. pos + probes`.
    pub probes: u8,
    /// A used position (warmed or dead), a cheap rewrite.
    pub used: bool,
}

/// SplitMix64: the seed's draws.
struct Draws(u64);

impl Draws {
    fn next(&mut self) -> u64 {
        // SplitMix64 (Steele, Lea, Flood 2014): wrapping arithmetic is its definition.
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// A draw below `n` (n > 0).
    fn below(&mut self, n: u64) -> u64 {
        self.next().checked_rem(n).unwrap_or(0)
    }
}

/// Where a maker may place.
#[derive(Clone, Debug)]
pub struct Picker<'v, 'a> {
    view: &'v Overlay<'a>,
    version: VersionKey,
    maker: Address,
    /// The positions the live pairs of the maker's strategy name in the market (TRANSACTIONS 3, "Position").
    legs: BTreeSet<Pos>,
    /// Positions not to pick (reserved by earlier picks, or found busy on chain).
    pub exclude: BTreeSet<Pos>,
}

impl<'v, 'a> Picker<'v, 'a> {
    /// A picker of `market`'s current version for `maker`; `None` for a market the state does not hold.
    pub fn new(view: &'v Overlay<'a>, market: MarketId, maker: Address) -> Option<Self> {
        let book = view.state().book();
        let current = book.market(market)?.current_version;
        let strategy = book.broker(maker).and_then(|broker| broker.strategy);
        // Both legs' positions, an empty leg's too, whatever the pair's version: a flip moves it into the current one.
        let legs = strategy
            .into_iter()
            .flat_map(|strategy| book.strategy_pairs(strategy))
            .filter(|pair| pair.market_id == market)
            .flat_map(|pair| [pair.bid_pos, pair.ask_pos])
            .collect();
        Some(Self {
            view,
            version: (market, current),
            maker,
            legs,
            exclude: BTreeSet::new(),
        })
    }

    /// Whether `maker` holds a live order at `pos` in another version of the market: the record's `maker`, the address
    /// the chain holds as the order's (a clone for a clone's order), not its attribution.
    fn held_elsewhere(&self, pos: Pos) -> bool {
        let book = self.view.state().book();
        book.versions()
            .filter(|((m, v), _)| *m == self.version.0 && *v != self.version.1)
            .any(|((m, v), _)| {
                book.position((*m, *v, pos))
                    .is_some_and(|r| !r.status.is_ended() && r.maker == self.maker)
            })
    }

    /// Whether no order of the maker's may land at `pos`, free or not: a leg's position of its strategy's pairs, or a
    /// number it holds in another version.
    fn kept_clear(&self, pos: Pos) -> bool {
        self.legs.contains(&pos) || self.held_elsewhere(pos)
    }

    /// Free for the maker: no live order there now, not to be kept clear of its orders, not excluded.
    pub fn available(&self, pos: Pos) -> bool {
        !self.exclude.contains(&pos)
            && !self.view.busy(position(self.version, pos))
            && !self.kept_clear(pos)
    }

    /// `probes` cut before the first position after `pos` to be kept clear of the maker's orders.
    fn probes_for(&self, pos: Pos, probes: u8) -> u8 {
        (1..=probes)
            // Positions wrap past 2^32 − 1 (OLO_INDEXING 3, the probes "mod 2^32").
            .find(|k| self.kept_clear(Pos(pos.0.wrapping_add(u32::from(*k)))))
            .map_or(probes, |k| k.saturating_sub(1))
    }

    /// The version's used positions: dead ones, then each warmed range's.
    fn used(&self) -> (Vec<Pos>, Vec<(u32, u64)>) {
        let book = self.view.state().book();
        let dead: Vec<Pos> = book
            .positions()
            .filter(|((m, v, _), r)| (*m, *v) == self.version && r.status.is_ended())
            .map(|((_, _, pos), _)| *pos)
            .collect();
        let warm: Vec<(u32, u64)> = book
            .warm_ranges(self.version)
            .iter()
            .filter(|r| r.n > 0)
            .map(|r| (r.from, r.n))
            .collect();
        (dead, warm)
    }

    /// A free position: a random used one when the version has any free, else a random never-written one; `probes`
    /// wanted, at most `max_probes`.
    pub fn pick(&self, seed: u64, probes: u8, max_probes: u8) -> Option<Placement> {
        let probes = probes.min(max_probes);
        let take = |pos: Pos, used: bool| Placement {
            version: self.version,
            pos,
            probes: self.probes_for(pos, probes),
            used,
        };
        let mut draws = Draws(seed);
        let (dead, warm) = self.used();
        let weight = warm.iter().fold(
            u64::try_from(dead.len()).unwrap_or(u64::MAX),
            // Ranges of at most 2^32 positions each, a handful: the sum stays far below u64::MAX.
            |w, (_, n)| w.saturating_add(*n),
        );
        let nth = |mut k: u64| -> Option<Pos> {
            if let Some(pos) = usize::try_from(k).ok().and_then(|i| dead.get(i)) {
                return Some(*pos);
            }
            // k ≥ dead.len() past the first branch: no saturation.
            k = k.saturating_sub(u64::try_from(dead.len()).unwrap_or(u64::MAX));
            for (from, n) in &warm {
                if k < *n {
                    // k < n ≤ 2^32: a position, wrapping as positions do.
                    return Some(Pos(from.wrapping_add(u32::try_from(k).ok()?)));
                }
                k = k.saturating_sub(*n);
            }
            None
        };
        if weight > 0 {
            for _ in 0..64 {
                if let Some(pos) = nth(draws.below(weight)).filter(|p| self.available(*p)) {
                    return Some(take(pos, true));
                }
            }
            if let Some(pos) = dead.iter().copied().find(|p| self.available(*p)) {
                return Some(take(pos, true));
            }
            for (from, n) in &warm {
                for i in 0..*n {
                    // i < n ≤ 2^32: a position, wrapping past 2^32 − 1 as positions do (OLO_INDEXING 3).
                    let pos = Pos(from.wrapping_add(u32::try_from(i).ok()?));
                    if self.available(pos) {
                        return Some(take(pos, true));
                    }
                }
            }
        }
        self.fresh(&mut draws).map(|pos| take(pos, false))
    }

    /// A random never-written free position: random starts, then a forward scan.
    fn fresh(&self, draws: &mut Draws) -> Option<Pos> {
        let book = self.view.state().book();
        let written = |pos: Pos| book.position(position(self.version, pos)).is_some();
        let mut start = u32::try_from(draws.below(1 << 32)).ok()?;
        for tries in 0..(1u32 << 16) {
            let pos = Pos(start);
            if !written(pos) && self.available(pos) {
                return Some(pos);
            }
            start = if tries < 64 {
                u32::try_from(draws.below(1 << 32)).ok()?
            } else {
                // A forward scan wraps past 2^32 − 1 as positions do.
                start.wrapping_add(1)
            };
        }
        None
    }
}

#[cfg(test)]
mod tests;
