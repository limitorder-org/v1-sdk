//! A market's key K and a version's config word C (OLO_INDEXING 1.1; EVENTS.md 4.1, 4.4): baseId 0-31 | quoteId
//! 32-63 | spacing 64-73 | minQuote 74-169 | proprietary 170 | zero 171-173 | makerBps 174-187 | feePpm 188-207 |
//! version 208-223 | marketId 224-255. K is C with the tag (bits 174-223) cleared.

use alloy_primitives::U256;

use crate::protocol::abi::{bits, bits_clear, bits_u16, bits_u32};
use crate::protocol::error::ConfigFault;
use crate::protocol::ids::{MarketId, TokenId, VersionNo};

/// The tag's bits, 174 to 223: what K lacks and C has.
const TAG_LO: usize = 174;
const TAG_WIDTH: usize = 50;

/// A config word's fields (OLO_INDEXING 1.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConfigWord {
    /// The word itself.
    pub raw: U256,
    /// The base token's id.
    pub base_id: TokenId,
    /// The quote token's id.
    pub quote_id: TokenId,
    /// The maker tick spacing.
    pub spacing: u32,
    /// minQuote, quote wei.
    pub min_quote: U256,
    /// Bit 170: listed as a proprietary market (EVENTS.md 4.1).
    pub proprietary: bool,
    /// The makers' part of the fee, bps.
    pub maker_bps: u32,
    /// The taker fee, ppm.
    pub fee_ppm: u32,
    /// The version.
    pub version: VersionNo,
    /// The market id.
    pub market_id: MarketId,
}

impl ConfigWord {
    /// Reads a config word's fields; [`ConfigWord::check_structure`] says whether they make one.
    pub fn decode(word: U256) -> Self {
        Self {
            raw: word,
            base_id: TokenId(bits_u32(word, 0, 32)),
            quote_id: TokenId(bits_u32(word, 32, 32)),
            spacing: bits_u32(word, 64, 10),
            min_quote: bits(word, 74, 96),
            proprietary: !bits_clear(word, 170, 1),
            maker_bps: bits_u32(word, 174, 14),
            fee_ppm: bits_u32(word, 188, 20),
            version: VersionNo(bits_u16(word, 208)),
            market_id: MarketId(bits_u32(word, 224, 32)),
        }
    }

    /// The tag: bits 174-223, makerBps, feePpm and version (OLO_INDEXING 1.1; OLO_ROUTER "Flips", a FLIPS entry's
    /// version tag).
    pub fn tag(&self) -> u64 {
        crate::protocol::abi::bits_u64(self.raw, TAG_LO, TAG_WIDTH)
    }

    /// K: the word with its tag cleared (OLO_INDEXING 1.1).
    pub fn key(&self) -> U256 {
        // A 50-bit mask moved to bits 174-223: no bit leaves the word.
        self.raw & !bits(U256::MAX, 0, TAG_WIDTH).wrapping_shl(TAG_LO)
    }

    /// The structure every version's C has (OLO_INDEXING 1.1; EVENTS.md 4.1): bits 171-173 zero, spacing 1, 10, 100
    /// or 1000, distinct nonzero token ids, feePpm ≤ 1,000,000, makerBps ≤ 10,000, version and marketId nonzero.
    /// Necessary, not sufficient: whether a market logged this C is the state's to say.
    pub fn check_structure(&self) -> Result<(), ConfigFault> {
        if !bits_clear(self.raw, 171, 3) {
            return Err(ConfigFault::ReservedBits);
        }
        if ![1, 10, 100, 1000].contains(&self.spacing) {
            return Err(ConfigFault::Spacing {
                spacing: self.spacing,
            });
        }
        if self.base_id.0 == 0 || self.quote_id.0 == 0 {
            return Err(ConfigFault::ZeroTokenId);
        }
        if self.base_id == self.quote_id {
            return Err(ConfigFault::SameTokens);
        }
        if self.fee_ppm > 1_000_000 {
            return Err(ConfigFault::FeePpm {
                fee_ppm: self.fee_ppm,
            });
        }
        if self.maker_bps > 10_000 {
            return Err(ConfigFault::MakerBps {
                maker_bps: self.maker_bps,
            });
        }
        if self.version.0 == 0 {
            return Err(ConfigFault::ZeroVersion);
        }
        if self.market_id.0 == 0 {
            return Err(ConfigFault::ZeroMarketId);
        }
        Ok(())
    }
}

/// Whether a market word is a K, naming a market's current version, rather than a C, naming its own version: bits
/// 174-223 zero (EVENTS.md 3.1.3; OLO_INDEXING 3.2).
pub fn is_key(word: U256) -> bool {
    bits_clear(word, TAG_LO, TAG_WIDTH)
}

#[cfg(test)]
mod tests;
