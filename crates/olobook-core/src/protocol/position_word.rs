//! A pool position's word as the chain holds it (OLO_INDEXING 2, 5.1): `orderWord(C, pos)` is
//! `tick 0-25 | q 26-32 | open units 33-62 | filled units 63-92 | isBid 93 | USED 94 | owner 96-255`, with bits 0-92
//! zero once the order is dead (a cancel, or a claim that leaves nothing open) and exactly `1 << 94` when the
//! position was only warmed.

use alloy_primitives::{Address, U256};

use crate::protocol::amount::{MAX_Q, UNITS_LIMIT};
use crate::protocol::error::UnitsError;
use crate::protocol::ids::Tick;

/// The USED bit (OLO_INDEXING 2): a warmed position's whole word.
pub const USED: U256 = U256::from_limbs([0, 1 << 30, 0, 0]);

/// Ticks are below 2^26: the width of the word's tick field (OLO_INDEXING 1.2, `MAX_TICK` < 2^26).
const TICK_LIMIT: u32 = 1 << 26;

/// The word of a live order: open or filled units nonzero. Each value must fit its field (tick < 2^26, q ≤ 25,
/// units < 2^30); one that does not is an error, never a word with one field spilled into the next.
pub fn live(
    tick: Tick,
    q: u8,
    open_units: u32,
    filled_units: u32,
    is_bid: bool,
    owner: Address,
) -> Result<U256, UnitsError> {
    if tick.0 >= TICK_LIMIT {
        return Err(UnitsError::TickTooWide { tick: tick.0 });
    }
    if q > MAX_Q {
        return Err(UnitsError::QAbove25 { q });
    }
    if open_units >= UNITS_LIMIT || filled_units >= UNITS_LIMIT {
        return Err(UnitsError::TooManyUnits { q });
    }
    // Each value was checked to fit its field above, so no shift carries a bit out of the word or into the next
    // field.
    Ok(U256::from(tick.0)
        | U256::from(q).wrapping_shl(26)
        | U256::from(open_units).wrapping_shl(33)
        | U256::from(filled_units).wrapping_shl(63)
        | dead(is_bid, owner))
}

/// The word of a dead order: its side, USED and its owner kept, every other bit 0 (OLO_INDEXING 2).
pub fn dead(is_bid: bool, owner: Address) -> U256 {
    // A bit at 93, and a 160-bit address at 96 ending at bit 255: no shift carries a bit out of the word.
    U256::from(u8::from(is_bid)).wrapping_shl(93)
        | USED
        | U256::from_be_slice(owner.as_slice()).wrapping_shl(96)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Spec: OI 2 ("warmed: exactly 1 << 94"; "a dead bid is 1 << 94 | 1 << 93 | owner << 96")
    #[test]
    fn warmed_and_dead_words() {
        assert_eq!(USED, U256::from(1u8) << 94);
        let owner = Address::with_last_byte(0xab);
        let expected =
            (U256::from(1u8) << 94) | (U256::from(1u8) << 93) | (U256::from(0xabu8) << 96);
        assert_eq!(dead(true, owner), expected);
        assert_eq!(
            dead(false, owner),
            (U256::from(1u8) << 94) | (U256::from(0xabu8) << 96)
        );
    }

    /// Spec: OI 2 (the position word's fields)
    #[test]
    fn live_word_places_each_field() {
        let owner = Address::repeat_byte(0xff);
        let word = live(Tick(26_250_000), 10, 1_000_000_000, 3, false, owner).unwrap();
        let expected = U256::from(26_250_000u32)
            | (U256::from(10u8) << 26)
            | (U256::from(1_000_000_000u32) << 33)
            | (U256::from(3u8) << 63)
            | (U256::from(1u8) << 94)
            | (U256::from_be_slice(&[0xff; 20]) << 96);
        assert_eq!(word, expected);
    }

    /// Spec: OI 2 (field widths: tick 26 bits, q 25 at most, units below 2^30)
    #[test]
    fn values_wider_than_their_fields_are_refused() {
        let owner = Address::ZERO;
        assert_eq!(
            live(Tick(1 << 26), 0, 1, 0, false, owner),
            Err(UnitsError::TickTooWide { tick: 1 << 26 })
        );
        assert_eq!(
            live(Tick(1), 26, 1, 0, false, owner),
            Err(UnitsError::QAbove25 { q: 26 })
        );
        assert_eq!(
            live(Tick(1), 0, 1 << 30, 0, false, owner),
            Err(UnitsError::TooManyUnits { q: 0 })
        );
        assert_eq!(
            live(Tick(1), 0, 0, 1 << 30, false, owner),
            Err(UnitsError::TooManyUnits { q: 0 })
        );
    }
}
