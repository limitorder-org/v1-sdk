//! The derived views (STATE.md 3): the order book per market (each side's levels over every version, each level's
//! orders in queue order, STATE.md 5.1, and by crossing class, 5.2), the owner index, and the token registry's
//! inverse (`token_ids`, STATE.md 2). Kept by the journal's one mutation function from each record's old and new
//! value, so an undo updates them too (STATE.md 6.1); never encoded or hashed.

use alloy_primitives::{Address, U256};
use std::collections::{BTreeMap, BTreeSet};

use super::book_state::{PositionKey, SlotKey};
use crate::protocol::ids::{MarketId, Ordinal, Tick, TokenId};
use crate::state::types::{BatchOrder, BatchSlot, PoolOrder, Token};

/// A book order's identity: a pool position, or a batch slot's index (STATE.md 5.1). The derived order is STATE.md
/// 5.1's tie order: pool before batch, pool by `(version, pos)`, batch by `(version, maker, slot, idx)` (orders of
/// one level share their market).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum OrderKey {
    /// A pool position.
    Pool(PositionKey),
    /// A batch slot's sub-order index.
    Batch(SlotKey, u8),
}

impl OrderKey {
    /// The order's market.
    pub fn market(&self) -> MarketId {
        match self {
            Self::Pool((market, _, _)) | Self::Batch((market, _, _, _), _) => *market,
        }
    }
}

/// An order's place in its tick's queue: its `queue` ordinal, `None` first, then its identity (STATE.md 5.1).
pub type QueueKey = (Option<Ordinal>, OrderKey);

/// One side's orders at one tick of a market, over every version (STATE.md 3).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Level {
    /// The orders' open base wei.
    pub open: U256,
    /// Resting orders, in queue order.
    pub resting: BTreeSet<QueueKey>,
    /// Crossing orders, in queue order.
    pub crossing: BTreeSet<QueueKey>,
    /// Orders without a class: the event being applied placed them or gave them a new queue ordinal, and classifies
    /// them when it ends (STATE.md 5.2).
    pub unclassified: BTreeSet<QueueKey>,
}

impl Level {
    fn is_empty(&self) -> bool {
        self.resting.is_empty() && self.crossing.is_empty() && self.unclassified.is_empty()
    }
}

/// A market's side and tick: a level's key.
pub type LevelKey = (MarketId, bool, Tick);

/// The views, rebuilt from the records at a load (STATE.md 7).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Views {
    pub(crate) levels: BTreeMap<LevelKey, Level>,
    pub(crate) owners: BTreeMap<Address, BTreeSet<OrderKey>>,
    pub(crate) token_ids: BTreeMap<Address, TokenId>,
}

/// What a record puts in the views.
struct BookEntry {
    key: OrderKey,
    is_bid: bool,
    tick: Tick,
    open: U256,
    queue: Option<Ordinal>,
    crossing: Option<bool>,
    owner: Address,
    live: bool,
}

fn pool_entry(key: PositionKey, record: &PoolOrder) -> BookEntry {
    BookEntry {
        key: OrderKey::Pool(key),
        is_bid: record.is_bid,
        tick: record.tick,
        open: record.open,
        queue: record.queue,
        crossing: record.crossing,
        owner: record.owner,
        live: !record.status.is_ended(),
    }
}

fn batch_entry(key: SlotKey, order: &BatchOrder) -> BookEntry {
    BookEntry {
        key: OrderKey::Batch(key, order.idx),
        is_bid: order.is_bid,
        tick: order.tick,
        open: order.open,
        queue: order.queue,
        crossing: order.crossing,
        owner: order.owner,
        live: order.is_live(),
    }
}

impl Views {
    fn apply(&mut self, entry: &BookEntry, add: bool) {
        if entry.live {
            let owned = self.owners.entry(entry.owner).or_default();
            if add {
                owned.insert(entry.key);
            } else {
                owned.remove(&entry.key);
                if owned.is_empty() {
                    self.owners.remove(&entry.owner);
                }
            }
        }
        // In the book: a live order with something open (STATE.md 3).
        if !entry.live || entry.open.is_zero() {
            return;
        }
        let at = (entry.key.market(), entry.is_bid, entry.tick);
        let level = self.levels.entry(at).or_default();
        let queued = (entry.queue, entry.key);
        let set = match entry.crossing {
            Some(false) => &mut level.resting,
            Some(true) => &mut level.crossing,
            None => &mut level.unclassified,
        };
        if add {
            set.insert(queued);
            // A level's open is a sum of open amounts, each below 2^30 × 10^25, over far fewer than 2^140 orders: it
            // never reaches 2^256, so the wrapping sum is the exact one.
            level.open = level.open.wrapping_add(entry.open);
        } else {
            set.remove(&queued);
            // The amount removed is one the level's sum holds (added when the record was written).
            level.open = level.open.wrapping_sub(entry.open);
            if level.is_empty() {
                self.levels.remove(&at);
            }
        }
    }

    /// A position's record changed from `old` to `new`.
    pub(super) fn reindex_position(
        &mut self,
        key: PositionKey,
        old: Option<&PoolOrder>,
        new: Option<&PoolOrder>,
    ) {
        if let Some(old) = old {
            self.apply(&pool_entry(key, old), false);
        }
        if let Some(new) = new {
            self.apply(&pool_entry(key, new), true);
        }
    }

    /// A slot changed from `old` to `new`.
    pub(super) fn reindex_slot(
        &mut self,
        key: SlotKey,
        old: Option<&BatchSlot>,
        new: Option<&BatchSlot>,
    ) {
        for order in old.iter().flat_map(|slot| slot.orders.iter().flatten()) {
            self.apply(&batch_entry(key, order), false);
        }
        for order in new.iter().flat_map(|slot| slot.orders.iter().flatten()) {
            self.apply(&batch_entry(key, order), true);
        }
    }

    /// A token changed from `old` to `new`.
    pub(super) fn reindex_token(&mut self, id: TokenId, old: Option<&Token>, new: Option<&Token>) {
        if let Some(old) = old {
            self.token_ids.remove(&old.address);
        }
        if let Some(new) = new {
            self.token_ids.insert(new.address, id);
        }
    }
}
