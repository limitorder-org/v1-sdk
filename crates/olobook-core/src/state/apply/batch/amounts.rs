//! A `BatchUpdated`'s sets, per-index amounts, maker part split and expected words (EVENTS.md 4.12; OLO_INDEXING 2,
//! 3, 5.2, 5.4; ALGORITHMS.md 6.1).

use alloy_primitives::U256;

use crate::protocol::amount::{mul, pow10};
use crate::protocol::batch_word::{BatchKind, MainWord, SettlementWord, SubOrder, filled_mask};
use crate::protocol::error::ArithmeticError;
use crate::protocol::grid::{fee_down, quote_down, quote_up};
use crate::state::apply::records::sub;
use crate::state::formulas::settle::{proceeds_of, refund_of};

/// The sub-orders a call settles (S), pays (K) and rests (R), as masks of indices (EVENTS.md 4.12).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Sets {
    pub(crate) settled: u8,
    pub(crate) claimed: u8,
    pub(crate) rested: u8,
}

/// Why a call's `acted` is not one its kind allows on the slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ActedFault {
    pub(crate) live: u8,
    pub(crate) filled: u8,
}

impl Sets {
    /// The sets by kind (EVENTS.md 4.12; OLO_INDEXING 5.2).
    pub(crate) fn of(
        kind: BatchKind,
        acted: u8,
        w: &MainWord,
        b: &SettlementWord,
    ) -> Result<Self, ActedFault> {
        let live = w.live_mask();
        let filled = filled_mask(w, b);
        let fault = ActedFault { live, filled };
        let (settled, claimed, rested) = match kind {
            BatchKind::Post if live == 0 => (0, 0, acted),
            BatchKind::Post => return Err(fault),
            BatchKind::Replace => (live, 0, acted),
            BatchKind::Modify => (acted & live, 0, acted),
            BatchKind::Cancel if acted != 0 && acted & !live == 0 => (acted, 0, 0),
            BatchKind::Cancel => return Err(fault),
            BatchKind::Claim if acted != 0 && acted == filled => (0, acted, 0),
            BatchKind::Claim => return Err(fault),
        };
        Ok(Self {
            settled,
            claimed,
            rested,
        })
    }

    /// Whether index `i` is in a mask.
    pub(crate) fn has(mask: u8, i: u8) -> bool {
        mask.checked_shr(u32::from(i))
            .is_some_and(|bits| bits & 1 == 1)
    }
}

/// One index's amounts (EVENTS.md 4.12), 0 where its set does not include it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct IndexAmounts {
    /// `fills_i`, base wei.
    pub(crate) fills: U256,
    /// `fee_i`.
    pub(crate) fee: U256,
    /// `proc_i`.
    pub(crate) proceeds: U256,
    /// `refund_i`, 0 when kept.
    pub(crate) refund: U256,
    /// `stored_i`, base wei.
    pub(crate) stored: U256,
    /// `escrow_i`, 0 when kept.
    pub(crate) escrow: U256,
    /// `kept_i`.
    pub(crate) kept: bool,
    /// `give_i`.
    pub(crate) give_back: U256,
    /// `part_i` (ALGORITHMS.md 6.1).
    pub(crate) part: U256,
}

/// `units × 10^q`.
pub(crate) fn amount(units: u32, q: u8) -> Result<U256, ArithmeticError> {
    mul(U256::from(units), pow10(u32::from(q))?)
}

/// What the slot's words say of one index before and after the call.
#[derive(Clone, Copy, Debug)]
pub(crate) struct IndexWords {
    /// W's sub-order and side.
    pub(crate) old: SubOrder,
    pub(crate) old_bid: bool,
    /// B's base, units.
    pub(crate) base: u32,
    /// W''s sub-order and side.
    pub(crate) new: SubOrder,
    pub(crate) new_bid: bool,
}

/// Why an index's amounts cannot be computed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IndexFault {
    /// `base_i < open_i`: no slot holds that (OLO_INDEXING 2).
    BaseBelowOpen,
    /// An amount past 256 bits.
    Arithmetic(ArithmeticError),
}

impl From<ArithmeticError> for IndexFault {
    fn from(error: ArithmeticError) -> Self {
        Self::Arithmetic(error)
    }
}

/// Index `i`'s amounts (EVENTS.md 4.12), at the version's `fee_ppm`.
pub(crate) fn index_amounts(
    kind: BatchKind,
    sets: &Sets,
    i: u8,
    words: &IndexWords,
    fee_ppm: u32,
) -> Result<IndexAmounts, IndexFault> {
    let (s, k, r) = (
        Sets::has(sets.settled, i),
        Sets::has(sets.claimed, i),
        Sets::has(sets.rested, i),
    );
    let mut out = IndexAmounts::default();
    let old = words.old;
    let open = amount(old.open_units, old.q)?;
    if s || k {
        let filled_units = words
            .base
            .checked_sub(old.open_units)
            .ok_or(IndexFault::BaseBelowOpen)?;
        out.fills = amount(filled_units, old.q)?;
        out.fee = fee_down(out.fills, old.tick, fee_ppm)?;
        out.proceeds = proceeds_of(out.fills, old.tick, words.old_bid)?;
    }
    if s {
        out.refund = refund_of(open, old.tick, words.old_bid)?;
    }
    if r {
        out.stored = amount(words.new.open_units, words.new.q)?;
        out.escrow = if words.new_bid {
            quote_up(out.stored, words.new.tick)?
        } else {
            out.stored
        };
    }
    out.kept = kind == BatchKind::Modify
        && s
        && r
        && words.base != old.open_units
        && words.new.tick == old.tick
        && out.stored == open
        && words.new_bid == words.old_bid;
    if out.kept {
        out.refund = U256::ZERO;
        out.escrow = U256::ZERO;
        if words.old_bid {
            out.give_back = sub(
                quote_up(out.stored, old.tick)?,
                quote_down(out.stored, old.tick)?,
                "give-back",
            )?;
        }
    }
    Ok(out)
}

/// The words a call must log (EVENTS.md 4.12, "Checks"; OLO_INDEXING 5.2).
pub(crate) fn expected_words(
    kind: BatchKind,
    sets: &Sets,
    w: &MainWord,
    b: &SettlementWord,
    logged: &MainWord,
) -> (MainWord, SettlementWord) {
    let fresh = matches!(kind, BatchKind::Post | BatchKind::Replace);
    let mut main = if fresh {
        MainWord {
            used: true,
            subs: [SubOrder::default(); 4],
            sides: logged.sides,
        }
    } else {
        *w
    };
    let mut set = if kind == BatchKind::Post || (kind == BatchKind::Replace && w.live_mask() == 0) {
        SettlementWord {
            used: true,
            bases: [0; 4],
        }
    } else {
        *b
    };
    let slots = main
        .subs
        .iter_mut()
        .zip(main.sides.iter_mut())
        .zip(set.bases.iter_mut());
    let words = w
        .subs
        .iter()
        .zip(logged.subs.iter().zip(logged.sides.iter()));
    for (i, (((sub, side), base), (old, (new, new_side)))) in (0u8..4).zip(slots.zip(words)) {
        if Sets::has(sets.settled, i) {
            *sub = SubOrder::default();
            *side = false;
        }
        if Sets::has(sets.claimed, i) {
            *base = old.open_units;
            if old.open_units == 0 {
                *sub = SubOrder::default();
                *side = false;
            }
        }
        if Sets::has(sets.rested, i) {
            *sub = *new;
            *side = *new_side;
            *base = new.open_units;
        }
    }
    (main, set)
}
