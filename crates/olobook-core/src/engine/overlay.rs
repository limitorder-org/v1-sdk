//! A copy-on-write view of the book over an indexed state (OLO_INDEXING 2, 3): each order as the book's word holds it
//! (its side, tick, q and open units), with the fills of simulated takes applied on top, so that a list naming an
//! order twice, a later hop of a route, or a quote's next try reads what the earlier ones left. A pool order's
//! unclaimed fills follow (a simulated take adds to them, a simulated claim or rest clears them), and so do what
//! simulated flips changed: the positions they ended, the legs they bound and the pairs they flipped (BROKER_HOSTING
//! FlipStrategy). A simulated call that reverts part way is undone by what its own writes replaced, however much the
//! view already holds. The state itself is never written.

use alloy_primitives::{Address, U256};
use std::collections::{BTreeMap, BTreeSet};

use crate::protocol::amount::units_of;
use crate::protocol::config_word::ConfigWord;
use crate::protocol::ids::{MarketId, Pos, Slot, Tick, VersionNo};
use crate::protocol::params::{Tag, config_of};
use crate::state::{DeploymentState, PositionKey, SlotKey, VersionKey};

/// An order as the walk reads it: its maker and owner, side, tick, q and open units (a pool word's or a sub-order's).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SimOrder {
    /// Its maker: the address the chain holds as the order's (OLO_INDEXING 2: a pool word's owner field, "the maker's
    /// whole address", the `maker` its Placed logged; a slot's maker, 1.5), a clone for a clone's order: the one
    /// address that can modify, cancel or claim it (OLO_INDEXING 3, NotOrderOwner).
    pub maker: Address,
    /// `attr(maker)` (EVENTS.md 1.4): a clone's owner for a clone's order.
    pub owner: Address,
    /// A bid.
    pub is_bid: bool,
    /// Its tick.
    pub tick: Tick,
    /// Its q.
    pub q: u8,
    /// Its open units of 10^q base wei.
    pub open: u32,
}

/// The state, and the open units simulated fills left.
#[derive(Clone, Debug)]
pub struct Overlay<'a> {
    state: &'a DeploymentState,
    pools: BTreeMap<PositionKey, SimOrder>,
    subs: BTreeMap<(SlotKey, u8), SimOrder>,
    /// Positions where a simulated place rested an order, each with its turn, and the turns so far.
    rested: BTreeMap<PositionKey, u64>,
    turns: u64,
    /// Pool orders' unclaimed base wei, where the view changed them.
    unclaimed: BTreeMap<PositionKey, U256>,
    /// Positions a simulated claim or cancel ended.
    ended: BTreeSet<PositionKey>,
    /// Leg bindings a simulated flip wrote: `(strategy, position)` to the pair's id.
    bound: BTreeMap<(Address, PositionKey), u32>,
    /// Pairs a simulated flip flipped, `(strategy, pair id)`.
    flipped: BTreeSet<(Address, u32)>,
    /// While a call that may revert runs, what each of its writes replaced.
    undo: Option<Vec<Entry>>,
}

/// An entry of the view and its value, `None` for no entry: what a write sets it to, and what the write replaced.
#[derive(Clone, Debug)]
enum Entry {
    Pool(PositionKey, Option<SimOrder>),
    Sub((SlotKey, u8), Option<SimOrder>),
    Rested(PositionKey, Option<u64>),
    Unclaimed(PositionKey, Option<U256>),
    Ended(PositionKey, bool),
    Bound((Address, PositionKey), Option<u32>),
    Flipped((Address, u32), bool),
}

/// Writes `value` at `key`, or removes the entry for `None`; what was there.
fn put<K: Ord, V>(map: &mut BTreeMap<K, V>, key: K, value: Option<V>) -> Option<V> {
    match value {
        Some(value) => map.insert(key, value),
        None => map.remove(&key),
    }
}

/// Writes whether `key` is in the set; whether it was.
fn mark<K: Ord>(set: &mut BTreeSet<K>, key: K, held: bool) -> bool {
    if held {
        !set.insert(key)
    } else {
        set.remove(&key)
    }
}

impl<'a> Overlay<'a> {
    /// The state as it is.
    pub fn new(state: &'a DeploymentState) -> Self {
        Self {
            state,
            pools: BTreeMap::new(),
            subs: BTreeMap::new(),
            rested: BTreeMap::new(),
            turns: 0,
            unclaimed: BTreeMap::new(),
            ended: BTreeSet::new(),
            bound: BTreeMap::new(),
            flipped: BTreeSet::new(),
            undo: None,
        }
    }

    /// Runs `call` on the view, and undoes its writes when it fails, as a call that reverts writes nothing. Such calls
    /// do not nest.
    pub(crate) fn attempt<T, E>(
        &mut self,
        call: impl FnOnce(&mut Self) -> Result<T, E>,
    ) -> Result<T, E> {
        self.undo = Some(Vec::new());
        let result = call(self);
        let writes = self.undo.take().unwrap_or_default();
        if result.is_err() {
            for write in writes.into_iter().rev() {
                self.write(write);
            }
        }
        result
    }

    /// The view's one write: an entry set to the value given, what it replaced kept while a call that may revert runs.
    fn write(&mut self, write: Entry) {
        let replaced = match write {
            Entry::Pool(key, order) => Entry::Pool(key, put(&mut self.pools, key, order)),
            Entry::Sub(key, order) => Entry::Sub(key, put(&mut self.subs, key, order)),
            Entry::Rested(key, turn) => Entry::Rested(key, put(&mut self.rested, key, turn)),
            Entry::Unclaimed(key, amount) => {
                Entry::Unclaimed(key, put(&mut self.unclaimed, key, amount))
            }
            Entry::Ended(key, ended) => Entry::Ended(key, mark(&mut self.ended, key, ended)),
            Entry::Bound(key, pair) => Entry::Bound(key, put(&mut self.bound, key, pair)),
            Entry::Flipped(key, flipped) => {
                Entry::Flipped(key, mark(&mut self.flipped, key, flipped))
            }
        };
        if let Some(undo) = &mut self.undo {
            undo.push(replaced);
        }
    }

    /// The state under the view.
    pub fn state(&self) -> &'a DeploymentState {
        self.state
    }

    /// The version a config word C names (OLO_INDEXING 1.1: its market id and version, and exactly that version's C);
    /// `None` for a word no version has, whose positions and slots hold nothing.
    pub fn version_of(&self, c: U256) -> Option<VersionKey> {
        let word = ConfigWord::decode(c);
        let key = (word.market_id, word.version);
        let market = self.state.book().market(word.market_id)?;
        let version = self.state.book().version(key)?;
        let tag = Tag {
            maker_bps: version.maker_bps,
            fee_ppm: version.fee_ppm,
            version: version.version,
        };
        (config_of(market.key, tag).ok()? == c).then_some(key)
    }

    /// The C of a version.
    pub fn config_word(&self, key: VersionKey) -> Option<U256> {
        let market = self.state.book().market(key.0)?;
        let version = self.state.book().version(key)?;
        config_of(
            market.key,
            Tag {
                maker_bps: version.maker_bps,
                fee_ppm: version.fee_ppm,
                version: version.version,
            },
        )
        .ok()
    }

    /// The order in a position, `None` for a position with no live order (never written, cancelled or claimed). An
    /// order filled whole reads with 0 open units.
    pub fn pool(&self, key: PositionKey) -> Option<SimOrder> {
        if self.ended.contains(&key) {
            return None;
        }
        if let Some(order) = self.pools.get(&key) {
            return Some(*order);
        }
        let record = self.state.book().position(key)?;
        if record.status.is_ended() {
            return None;
        }
        Some(SimOrder {
            maker: record.maker,
            owner: record.owner,
            is_bid: record.is_bid,
            tick: record.tick,
            q: record.q,
            open: units_of(record.open, record.q).ok()?,
        })
    }

    /// Sub-order `idx` of a slot, `None` when it holds none.
    pub fn sub(&self, key: SlotKey, idx: u8) -> Option<SimOrder> {
        if let Some(order) = self.subs.get(&(key, idx)) {
            return Some(*order);
        }
        let slot = self.state.book().slot(key)?;
        let order = slot.orders.get(usize::from(idx))?.as_ref()?;
        if !order.is_live() {
            return None;
        }
        Some(SimOrder {
            maker: slot.maker,
            owner: order.owner,
            is_bid: order.is_bid,
            tick: order.tick,
            q: order.q,
            open: units_of(order.open, order.q).ok()?,
        })
    }

    /// A pool order's unclaimed base wei as the view holds them: 0 for a position with no live order.
    pub fn pool_unclaimed(&self, key: PositionKey) -> U256 {
        if self.ended.contains(&key) {
            return U256::ZERO;
        }
        if let Some(unclaimed) = self.unclaimed.get(&key) {
            return *unclaimed;
        }
        self.state
            .book()
            .position(key)
            .filter(|record| !record.status.is_ended())
            .map_or(U256::ZERO, |record| record.unclaimed)
    }

    /// Takes `units` from a pool order's open units (the walk never takes more than it has); its unclaimed fills grow
    /// by them.
    pub(crate) fn fill_pool(&mut self, key: PositionKey, order: SimOrder, units: u32) {
        // The walk takes at most the open units: the subtraction never saturates.
        let open = order.open.saturating_sub(units);
        // Units below 2^30 of 10^q base wei, q at most 25: below 2^114, and the unclaimed fills of an order hold no
        // more than its amount, so the sum stays far below 2^256.
        let filled = crate::protocol::grid::Stored { q: order.q, units }
            .amount()
            .unwrap_or_default();
        let unclaimed = self.pool_unclaimed(key).saturating_add(filled);
        self.write(Entry::Unclaimed(key, Some(unclaimed)));
        self.write(Entry::Pool(key, Some(SimOrder { open, ..order })));
    }

    /// A simulated claim of a pool order's fills: its unclaimed fills paid, the order ended when nothing is open.
    pub(crate) fn claim_pool(&mut self, key: PositionKey) {
        match self.pool(key) {
            Some(order) if order.open != 0 => {
                self.write(Entry::Unclaimed(key, Some(U256::ZERO)));
            }
            _ => self.end_pool(key),
        }
    }

    /// A simulated cancel, or a claim of an order with nothing open: the position holds no order.
    pub(crate) fn end_pool(&mut self, key: PositionKey) {
        self.write(Entry::Pool(key, None));
        self.write(Entry::Unclaimed(key, None));
        self.write(Entry::Rested(key, None));
        self.write(Entry::Ended(key, true));
    }

    /// The pair whose leg `strategy` last rested in a position (EVENTS.md 5.6), simulated flips' included.
    pub fn binding(&self, strategy: Address, key: PositionKey) -> Option<u32> {
        if let Some(pair_id) = self.bound.get(&(strategy, key)) {
            return Some(*pair_id);
        }
        self.state.book().binding((strategy, key.0, key.1, key.2))
    }

    /// Binds a position to a pair, as a simulated flip that rested a leg there does.
    pub(crate) fn bind(&mut self, strategy: Address, key: PositionKey, pair_id: u32) {
        self.write(Entry::Bound((strategy, key), Some(pair_id)));
    }

    /// Whether a simulated flip flipped the pair already.
    pub fn was_flipped(&self, strategy: Address, pair_id: u32) -> bool {
        self.flipped.contains(&(strategy, pair_id))
    }

    /// Marks a pair flipped.
    pub(crate) fn mark_flipped(&mut self, strategy: Address, pair_id: u32) {
        self.write(Entry::Flipped((strategy, pair_id), true));
    }

    /// Takes `units` from a sub-order's open units.
    pub(crate) fn fill_sub(&mut self, key: SlotKey, idx: u8, order: SimOrder, units: u32) {
        // The walk takes at most the open units: the subtraction never saturates.
        let open = order.open.saturating_sub(units);
        self.write(Entry::Sub((key, idx), Some(SimOrder { open, ..order })));
    }

    /// Rests an order in a position (a flip's rest, a simulated place), replacing what the view held there.
    pub fn rest_pool(&mut self, key: PositionKey, order: SimOrder) {
        self.write(Entry::Ended(key, false));
        self.write(Entry::Unclaimed(key, Some(U256::ZERO)));
        self.write(Entry::Pool(key, Some(order)));
        // A turn a call: far below 2^64. One that is undone leaves a gap, and the order the same.
        self.turns = self.turns.saturating_add(1);
        self.write(Entry::Rested(key, Some(self.turns)));
    }

    /// The orders simulated places rested, oldest first, as they stand now.
    pub fn rested(&self) -> impl Iterator<Item = (PositionKey, SimOrder)> + '_ {
        let mut rested: Vec<(u64, PositionKey)> = self
            .rested
            .iter()
            .map(|(key, turn)| (*turn, *key))
            .collect();
        rested.sort_unstable();
        let order = |key: PositionKey| self.pools.get(&key).map(|order| (key, *order));
        rested.into_iter().filter_map(move |(_, key)| order(key))
    }

    /// Whether a position is busy for a place: it holds a live order (OLO_INDEXING 3, SlotBusy).
    pub fn busy(&self, key: PositionKey) -> bool {
        self.pool(key).is_some()
    }
}

/// A position of a version.
pub fn position(version: VersionKey, pos: Pos) -> PositionKey {
    (version.0, version.1, pos)
}

/// A slot of a version.
pub fn slot_key(version: VersionKey, maker: Address, slot: Slot) -> SlotKey {
    (version.0, version.1, maker, slot)
}

/// A market's current version.
pub fn current_version(state: &DeploymentState, market: MarketId) -> Option<VersionKey> {
    let m = state.book().market(market)?;
    Some((market, m.current_version))
}

/// The versions of a market, oldest first.
pub fn versions(state: &DeploymentState, market: MarketId) -> Vec<VersionNo> {
    state
        .book()
        .versions()
        .filter(|((m, _), _)| *m == market)
        .map(|((_, v), _)| *v)
        .collect()
}

#[cfg(test)]
mod tests;
