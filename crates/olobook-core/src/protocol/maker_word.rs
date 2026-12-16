//! The maker packed word of `Placed`, `Modified`, `Cancelled` and `Claimed` (EVENTS.md 3.1.1; OLO_INDEXING 4.1).

use alloy_primitives::U256;

use crate::protocol::abi::{bits, bits_clear, bits_u8, bits_u16, bits_u32};
use crate::protocol::amount::{MAX_Q, units_of};
use crate::protocol::error::{DecodeError, FieldFault, UnitsError};
use crate::protocol::ids::{MarketId, Pos, Tick, VersionNo};

/// The event a maker word comes from. Its amount means something else in each (EVENTS.md 3.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MakerEvent {
    /// The stored amount.
    Placed,
    /// The new stored amount; bits 224-249 hold the old tick.
    Modified,
    /// The open amount refunded.
    Cancelled,
    /// The filled amount paid.
    Claimed,
}

impl MakerEvent {
    fn name(self) -> &'static str {
        match self {
            Self::Placed => "Placed",
            Self::Modified => "Modified",
            Self::Cancelled => "Cancelled",
            Self::Claimed => "Claimed",
        }
    }
}

/// A decoded maker word (EVENTS.md 3.1.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MakerWord {
    /// Bits 0-25: the tick (Modified: the new tick).
    pub tick: Tick,
    /// Bit 26.
    pub is_bid: bool,
    /// Bits 27-31: the order's q (Modified: the new order's).
    pub q: u8,
    /// Bits 32-143, base wei: see [`MakerEvent`].
    pub amount: U256,
    /// Bits 144-175.
    pub pos: Pos,
    /// Bits 176-191.
    pub version: VersionNo,
    /// Bits 192-223.
    pub market_id: MarketId,
    /// Bits 224-249 of a Modified: the old tick. `None` for the other events.
    pub old_tick: Option<Tick>,
}

impl MakerWord {
    /// Decodes and checks a maker word (EVENTS.md 3.1.1): bits 250-255 zero, and 224-249 too except in a Modified;
    /// `q ≤ 25`; for Placed and Modified, an amount of a whole number of units of `10^q`, fewer than 2^30.
    pub fn decode(word: U256, event: MakerEvent) -> Result<Self, DecodeError> {
        let name = event.name();
        let reserved = |field| DecodeError::ReservedBits { event: name, field };
        if !bits_clear(word, 250, 6) {
            return Err(reserved("packed"));
        }
        let old_tick = match event {
            MakerEvent::Modified => Some(Tick(bits_u32(word, 224, 26))),
            MakerEvent::Placed | MakerEvent::Cancelled | MakerEvent::Claimed => {
                if !bits_clear(word, 224, 26) {
                    return Err(reserved("packed"));
                }
                None
            }
        };
        let decoded = Self {
            tick: Tick(bits_u32(word, 0, 26)),
            is_bid: !bits_clear(word, 26, 1),
            q: bits_u8(word, 27, 5),
            amount: bits(word, 32, 112),
            pos: Pos(bits_u32(word, 144, 32)),
            version: VersionNo(bits_u16(word, 176)),
            market_id: MarketId(bits_u32(word, 192, 32)),
            old_tick,
        };
        decoded.check(event)?;
        Ok(decoded)
    }

    /// The field checks of EVENTS.md 3.1.1: `q ≤ 25` in all four events; in Placed and Modified, an amount of a whole
    /// number of units of `10^q`, fewer than 2^30.
    fn check(&self, event: MakerEvent) -> Result<(), DecodeError> {
        let field = |field, fault: UnitsError| DecodeError::Field {
            event: event.name(),
            field,
            fault: FieldFault::Units(fault),
        };
        if self.q > MAX_Q {
            return Err(field("q", UnitsError::QAbove25 { q: self.q }));
        }
        match event {
            MakerEvent::Placed | MakerEvent::Modified => {
                units_of(self.amount, self.q).map_err(|fault| field("amount", fault))?;
                Ok(())
            }
            MakerEvent::Cancelled | MakerEvent::Claimed => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use alloy_primitives::uint;

    use super::*;

    /// OLO_INDEXING 4.1's example: an ask of 1e19 at tick 26,250,000 (q 10), position 7, market 2 at version 1.
    const EXAMPLE: U256 =
        uint!(0x00000000000000020001000000070000000000008ac7230489e8000051908b10_U256);

    /// Spec: OI 4.1; EVENTS 3.1.1
    #[test]
    fn decodes_the_example_word() {
        let w = MakerWord::decode(EXAMPLE, MakerEvent::Placed).unwrap();
        assert_eq!(
            w,
            MakerWord {
                tick: Tick(26_250_000),
                is_bid: false,
                q: 10,
                amount: U256::from(10_000_000_000_000_000_000u128),
                pos: Pos(7),
                version: VersionNo(1),
                market_id: MarketId(2),
                old_tick: None,
            }
        );
        assert_eq!(units_of(w.amount, w.q), Ok(1_000_000_000));
    }

    /// Spec: EVENTS 3.1.1
    #[test]
    fn reserved_bits_must_be_zero() {
        let high = EXAMPLE | (U256::from(1u8) << 250);
        for event in [
            MakerEvent::Placed,
            MakerEvent::Modified,
            MakerEvent::Cancelled,
            MakerEvent::Claimed,
        ] {
            assert_eq!(
                MakerWord::decode(high, event),
                Err(DecodeError::ReservedBits {
                    event: event.name(),
                    field: "packed"
                })
            );
        }
        let old_tick_bits = EXAMPLE | (U256::from(1u8) << 224);
        assert!(matches!(
            MakerWord::decode(old_tick_bits, MakerEvent::Placed),
            Err(DecodeError::ReservedBits { .. })
        ));
        assert!(matches!(
            MakerWord::decode(old_tick_bits, MakerEvent::Cancelled),
            Err(DecodeError::ReservedBits { .. })
        ));
        assert!(matches!(
            MakerWord::decode(old_tick_bits, MakerEvent::Claimed),
            Err(DecodeError::ReservedBits { .. })
        ));
    }

    /// Spec: EVENTS 3.1.1
    #[test]
    fn modified_carries_the_old_tick() {
        let word = EXAMPLE | (U256::from(26_000_000u32) << 224);
        let w = MakerWord::decode(word, MakerEvent::Modified).unwrap();
        assert_eq!(w.old_tick, Some(Tick(26_000_000)));
        assert_eq!(w.tick, Tick(26_250_000));
    }

    fn with(q: u64, amount: U256) -> U256 {
        let fields =
            U256::from(0x1fu8).wrapping_shl(27) | U256::MAX.wrapping_shr(144).wrapping_shl(32);
        (EXAMPLE & !fields) | U256::from(q).wrapping_shl(27) | amount.wrapping_shl(32)
    }

    /// Spec: EVENTS 3.1.1 ("q ≤ 25"; a whole number of units of 10^q, fewer than 2^30)
    #[test]
    fn amount_and_q_checks() {
        let q26 = with(26, U256::from(10u8).pow(U256::from(26u8)));
        let fault = |event, field, fault| {
            Err(DecodeError::Field {
                event,
                field,
                fault: FieldFault::Units(fault),
            })
        };
        assert_eq!(
            MakerWord::decode(q26, MakerEvent::Claimed),
            fault("Claimed", "q", UnitsError::QAbove25 { q: 26 })
        );
        let not_whole = with(2, U256::from(150u8));
        assert_eq!(
            MakerWord::decode(not_whole, MakerEvent::Placed),
            fault("Placed", "amount", UnitsError::NotWholeUnits { q: 2 })
        );
        // Cancelled and Claimed carry no such check (EVENTS.md 3.1.1 names Placed and Modified).
        assert!(MakerWord::decode(not_whole, MakerEvent::Cancelled).is_ok());
        let limit = with(0, U256::from(1u64 << 30));
        assert_eq!(
            MakerWord::decode(limit, MakerEvent::Modified),
            fault("Modified", "amount", UnitsError::TooManyUnits { q: 0 })
        );
        let below = with(0, U256::from((1u64 << 30) - 1));
        let w = MakerWord::decode(below, MakerEvent::Placed).unwrap();
        assert_eq!(units_of(w.amount, w.q), Ok((1 << 30) - 1));
        // OLO_INDEXING 1.2's table: 2^30 stored at q 1 as 107,374,182 units.
        let q1 = with(1, U256::from(1_073_741_820u64));
        let w = MakerWord::decode(q1, MakerEvent::Placed).unwrap();
        assert_eq!(units_of(w.amount, w.q), Ok(107_374_182));
    }

    proptest::proptest! {
        /// Spec: EVENTS 1.5 (a decode error, never a panic)
        #[test]
        fn any_word_decodes_or_errs(limbs in proptest::array::uniform4(proptest::num::u64::ANY)) {
            let word = U256::from_limbs(limbs);
            for event in [MakerEvent::Placed, MakerEvent::Modified, MakerEvent::Cancelled, MakerEvent::Claimed] {
                if let Ok(decoded) = MakerWord::decode(word, event) {
                    proptest::prop_assert!(decoded.q <= MAX_Q);
                    proptest::prop_assert!(bits_clear(word, 250, 6));
                }
            }
        }
    }
}
