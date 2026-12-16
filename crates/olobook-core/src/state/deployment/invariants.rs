//! STATE.md 2's invariants, checked by `verify` (STATE.md 9.2) and, in debug builds, after every block: every record's
//! `claimed_total + unclaimed = filled_total`; a slot's record at index i has `idx = i`; a live record sits at an index
//! live in its main word W, and at every such index the record is live and agrees with W and the settlement word B: its tick, q and side are W's, its
//! `open` is W's open units × 10^q, and its `unclaimed` is B's units filled since the last settlement, `(B_i − open
//! units) × 10^q` (OLO_INDEXING 2); `token_ids` is the inverse of `tokens`; every market's base and quote are
//! registered. A position or slot index holds one record, its latest incarnation, by the state's own types.

use alloy_primitives::U256;

use super::DeploymentState;
use crate::protocol::amount::{mul, pow10};
use crate::protocol::batch_word::{MainWord, SettlementWord, SubOrder};
use crate::state::types::{BatchOrder, BatchSlot};

/// `claimed_total + unclaimed = filled_total`.
fn adds_up(claimed: U256, unclaimed: U256, filled: U256) -> bool {
    claimed.checked_add(unclaimed) == Some(filled)
}

/// `units × 10^q`; none when it leaves 256 bits.
fn amount(units: u32, q: u8) -> Option<U256> {
    mul(U256::from(units), pow10(u32::from(q)).ok()?).ok()
}

/// Whether a live index's record agrees with its sub-order, side and settlement base.
fn agrees(record: &BatchOrder, (sub, is_bid, base): (SubOrder, bool, u32)) -> bool {
    let filled = base.checked_sub(sub.open_units);
    record.is_live()
        && record.tick == sub.tick
        && record.q == sub.q
        && record.is_bid == is_bid
        && amount(sub.open_units, sub.q) == Some(record.open)
        && filled.and_then(|units| amount(units, sub.q)) == Some(record.unclaimed)
}

/// The first invariant a slot breaks.
fn slot_breaks(slot: &BatchSlot) -> Option<&'static str> {
    let records = slot.orders.iter().zip(0u8..);
    if records
        .clone()
        .any(|(order, i)| order.as_ref().is_some_and(|o| o.idx != i))
    {
        return Some("a slot's record is not at its index");
    }
    if (slot.orders.iter().flatten())
        .any(|o| !adds_up(o.claimed_total, o.unclaimed, o.filled_total))
    {
        return Some("a record's claimed and unclaimed amounts do not add up to its fills");
    }
    let (Ok(w), Ok(b)) = (
        MainWord::decode(slot.word, "slot"),
        SettlementWord::decode(slot.set, "slot"),
    ) else {
        return Some("a slot's words do not decode");
    };
    let indices = (w.subs.iter().zip(w.sides.iter()).zip(b.bases.iter())).zip(slot.orders.iter());
    for (((sub, is_bid), base), record) in indices {
        if sub.is_empty() {
            if record.as_ref().is_some_and(BatchOrder::is_live) {
                return Some("a slot's live record is at an index its main word holds empty");
            }
        } else if !record
            .as_ref()
            .is_some_and(|r| agrees(r, (*sub, *is_bid, *base)))
        {
            return Some("a slot's record does not agree with its words at a live index");
        }
    }
    None
}

impl DeploymentState {
    /// The first invariant of STATE.md 2 the state breaks; none when it keeps them all.
    pub fn broken_invariant(&self) -> Option<&'static str> {
        let book = self.book();
        if (book.positions()).any(|(_, r)| !adds_up(r.claimed_total, r.unclaimed, r.filled_total)) {
            return Some("a record's claimed and unclaimed amounts do not add up to its fills");
        }
        if let Some(what) = book.slots().find_map(|(_, slot)| slot_breaks(slot)) {
            return Some(what);
        }
        let inverse = book.tokens().count() == self.views.token_ids.len()
            && (book.tokens()).all(|(id, t)| self.token_id(t.address) == Some(*id));
        if !inverse {
            return Some("token_ids is not the inverse of tokens");
        }
        let registered = (book.markets())
            .all(|(_, m)| book.token(m.base_id).is_some() && book.token(m.quote_id).is_some());
        if !registered {
            return Some("a market's base or quote is not a registered token");
        }
        None
    }
}
