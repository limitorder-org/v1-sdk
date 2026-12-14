//! The batch words (EVENTS.md 3.1.2; OLO_INDEXING 2, 4.2): `BatchUpdated`'s packed word (kind 0-2 | acted 8-11 |
//! slot 128-143 | version 144-159 | marketId 160-191), a slot's main word W (USED at bit 1; sub-order i at
//! `2 + 61i`: tick 0-25 | q 26-30 | open units 31-60; its side D_i at `246 + i`, 1 a bid; bits 0 and 250-255 zero)
//! and its settlement word B (base_i, units, at `30i`; USED at bit 255; bits 120-254 zero).

use alloy_primitives::U256;

use crate::protocol::abi::{bits, bits_clear, bits_u8, bits_u16, bits_u32};
use crate::protocol::amount::{MAX_Q, UNITS_LIMIT};
use crate::protocol::error::{DecodeError, FieldFault, UnitsError};
use crate::protocol::ids::{MarketId, Slot, Tick, VersionNo};

/// Where each sub-order starts in the main word.
const SUB_AT: [usize; 4] = [2, 63, 124, 185];
/// Where each sub-order's side bit is.
const SIDE_AT: [usize; 4] = [246, 247, 248, 249];
/// Where each base is in the settlement word.
const BASE_AT: [usize; 4] = [0, 30, 60, 90];
/// The width of a sub-order and of a base.
const SUB_WIDTH: usize = 61;
const BASE_WIDTH: usize = 30;
/// Ticks are below 2^26 (OLO_INDEXING 1.2).
const TICK_LIMIT: u32 = 1 << 26;

/// What a `manageBatchSubs` call did (EVENTS.md 3.1.2; SCHEMA.md 1.3 `batch_updates.kind`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BatchKind {
    /// 0: rest the named orders in a slot with nothing live.
    Post,
    /// 1: settle every live sub-order, rest the named ones.
    Replace,
    /// 2: settle and rest the named sub-orders.
    Modify,
    /// 3: settle the named live sub-orders.
    Cancel,
    /// 4: pay the filled sub-orders.
    Claim,
}

/// `BatchUpdated`'s packed word (EVENTS.md 3.1.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BatchPacked {
    /// Bits 0-2.
    pub kind: BatchKind,
    /// Bits 8-11: the sub-order indices the call acted on.
    pub acted: u8,
    /// Bits 128-143.
    pub slot: Slot,
    /// Bits 144-159.
    pub version: VersionNo,
    /// Bits 160-191.
    pub market_id: MarketId,
}

impl BatchPacked {
    /// Decodes and checks the packed word: kind ≤ 4; bits 3-7, 12-127 and 192-255 zero.
    pub fn decode(word: U256) -> Result<Self, DecodeError> {
        const EVENT: &str = "BatchUpdated";
        if !(bits_clear(word, 3, 5) && bits_clear(word, 12, 116) && bits_clear(word, 192, 64)) {
            return Err(DecodeError::ReservedBits {
                event: EVENT,
                field: "packed",
            });
        }
        let kind = match bits_u8(word, 0, 3) {
            0 => BatchKind::Post,
            1 => BatchKind::Replace,
            2 => BatchKind::Modify,
            3 => BatchKind::Cancel,
            4 => BatchKind::Claim,
            kind => {
                let fault = FieldFault::BatchKind { kind };
                return Err(DecodeError::Field {
                    event: EVENT,
                    field: "packed",
                    fault,
                });
            }
        };
        Ok(Self {
            kind,
            acted: bits_u8(word, 8, 4),
            slot: Slot(bits_u16(word, 128)),
            version: VersionNo(bits_u16(word, 144)),
            market_id: MarketId(bits_u32(word, 160, 32)),
        })
    }
}

/// One sub-order of a main word: empty when all its fields are 0 (OLO_INDEXING 2).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SubOrder {
    /// Its tick.
    pub tick: Tick,
    /// Its q.
    pub q: u8,
    /// Its open units of `10^q`.
    pub open_units: u32,
}

impl SubOrder {
    /// Whether the sub-order is empty (its 61 bits zero), not live.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// A slot's main word W (OLO_INDEXING 2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MainWord {
    /// Bit 1: set by a post or a replace, kept after.
    pub used: bool,
    /// Sub-orders 0 to 3.
    pub subs: [SubOrder; 4],
    /// Each sub-order's side, true a bid.
    pub sides: [bool; 4],
}

impl MainWord {
    /// Decodes a main word, refusing set reserved bits (bit 0, bits 250-255) (EVENTS.md 3.1.2).
    pub fn decode(word: U256, event: &'static str) -> Result<Self, DecodeError> {
        if !(bits_clear(word, 0, 1) && bits_clear(word, 250, 6)) {
            return Err(DecodeError::ReservedBits {
                event,
                field: "word",
            });
        }
        Ok(Self {
            used: !bits_clear(word, 1, 1),
            subs: SUB_AT.map(|at| SubOrder {
                tick: Tick(bits_u32(word, at, 26)),
                q: bits_u8(bits(word, at, SUB_WIDTH), 26, 5),
                open_units: bits_u32(bits(word, at, SUB_WIDTH), 31, 30),
            }),
            sides: SIDE_AT.map(|at| !bits_clear(word, at, 1)),
        })
    }

    /// The word, refusing a field wider than its place (tick < 2^26, q ≤ 25, units < 2^30).
    pub fn encode(&self) -> Result<U256, UnitsError> {
        let mut word = if self.used {
            U256::from(2u8)
        } else {
            U256::ZERO
        };
        for ((sub, side), (at, side_at)) in self
            .subs
            .iter()
            .zip(self.sides)
            .zip(SUB_AT.into_iter().zip(SIDE_AT))
        {
            if sub.tick.0 >= TICK_LIMIT {
                return Err(UnitsError::TickTooWide { tick: sub.tick.0 });
            }
            if sub.q > MAX_Q {
                return Err(UnitsError::QAbove25 { q: sub.q });
            }
            if sub.open_units >= UNITS_LIMIT {
                return Err(UnitsError::TooManyUnits { q: sub.q });
            }
            // Each field was checked to fit its place above, and every place ends below bit 250.
            let packed = U256::from(sub.tick.0)
                | U256::from(sub.q).wrapping_shl(26)
                | U256::from(sub.open_units).wrapping_shl(31);
            word |= packed.wrapping_shl(at) | U256::from(u8::from(side)).wrapping_shl(side_at);
        }
        Ok(word)
    }

    /// `liveMask(W)`: the indices whose sub-order is live (OLO_INDEXING 2).
    pub fn live_mask(&self) -> u8 {
        mask(self.subs.map(|sub| !sub.is_empty()))
    }
}

/// A slot's settlement word B (OLO_INDEXING 2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SettlementWord {
    /// Bit 255.
    pub used: bool,
    /// Each sub-order's open units as of its last maker settlement.
    pub bases: [u32; 4],
}

impl SettlementWord {
    /// Decodes a settlement word, refusing set bits 120-254 (EVENTS.md 3.1.2).
    pub fn decode(word: U256, event: &'static str) -> Result<Self, DecodeError> {
        if !bits_clear(word, 120, 135) {
            return Err(DecodeError::ReservedBits {
                event,
                field: "set",
            });
        }
        Ok(Self {
            used: !bits_clear(word, 255, 1),
            bases: BASE_AT.map(|at| bits_u32(word, at, BASE_WIDTH)),
        })
    }

    /// The word, refusing a base of 2^30 units or more.
    pub fn encode(&self) -> Result<U256, UnitsError> {
        // USED at bit 255: within the word.
        let mut word = if self.used {
            U256::from(1u8).wrapping_shl(255)
        } else {
            U256::ZERO
        };
        for (base, at) in self.bases.into_iter().zip(BASE_AT) {
            if base >= UNITS_LIMIT {
                return Err(UnitsError::TooManyUnits { q: 0 });
            }
            // A base below 2^30 at bit 90 at most ends below bit 120.
            word |= U256::from(base).wrapping_shl(at);
        }
        Ok(word)
    }
}

/// `filledMask(W, B)`: the live indices with fills to pay, `base_i ≠ open_i` (OLO_INDEXING 2).
pub fn filled_mask(main: &MainWord, set: &SettlementWord) -> u8 {
    let mut filled = [false; 4];
    for ((flag, sub), base) in filled.iter_mut().zip(main.subs).zip(set.bases) {
        *flag = !sub.is_empty() && base != sub.open_units;
    }
    mask(filled)
}

/// A 4-bit mask, bit i for index i.
fn mask(flags: [bool; 4]) -> u8 {
    const BIT: [u8; 4] = [1, 2, 4, 8];
    flags
        .into_iter()
        .zip(BIT)
        .fold(0, |mask, (flag, bit)| if flag { mask | bit } else { mask })
}

#[cfg(test)]
mod tests;
