//! The router's packed words (OLO_ROUTER "Interface"): `amounts` (amountIn 0-127 | amountOut 128-255), `dest`
//! (recipient 0-159 | deadline 160-223 | UNWRAP_OUT 255; 224-254 not read), and a route's `hops`: each hop's C (32
//! bytes) | take (32) | keep (14, a uint112) | its list's length (2) | its list; with FLIPS, the flips' count (1) and
//! 38 bytes a flip: strategy (20) | the pair's id (4, the `pos` field) | `restPos` (4, not read by FlipStrategy) | the
//! probes (1) | the byte offset in the list of the pool entry that names the leg the flip grows (2) | the pair's
//! version tag (7: its C's bits 174-223, 0 for the hop's own version) ("Flips"). Every word is read strictly, as
//! `params` reads the book's.

use alloy_primitives::{Address, U256};
use thiserror::Error;

use crate::protocol::abi::{bits, bits_u64};
use crate::protocol::ids::Pos;
use crate::protocol::packed::Packed;
use crate::protocol::params::{ParamsError, TakeParams, hop};
use crate::protocol::take_list::{POOL_ENTRY_BYTES, TakeList, TakeListError};

/// `dest` bit 255: deliver WETH as native ETH.
const UNWRAP_OUT: usize = 255;
/// A flip's bytes in the hops stream.
pub const FLIP_BYTES: usize = 38;

/// A flip's version tag: 7 bytes.
const TAG_BYTES: usize = 7;

/// A word or a hops stream that is not the router's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum RouterWordError {
    /// A field past its width.
    #[error("{field} does not fit")]
    Width {
        /// The field.
        field: &'static str,
    },
    /// A `dest` word with a bit set in 224-254.
    #[error("a dest word with bits 224-254 set")]
    DestBits,
    /// A hop's bytes past the end of `hops` (BadHop).
    #[error("hop {hop} runs past the hops")]
    HopPastEnd {
        /// The hop's index.
        hop: usize,
    },
    /// A flip's entry (8 bytes from its offset) past the hop's list (BadHop).
    #[error("hop {hop}: a flip's entry at {entry} runs past the list")]
    FlipEntry {
        /// The hop's index.
        hop: usize,
        /// The entry's offset.
        entry: u16,
    },
    /// A take word with a tag: the router writes the version's tag itself (BadHop).
    #[error("hop {hop}: a take word with bits 206-255 set")]
    TakeTag {
        /// The hop's index.
        hop: usize,
    },
    /// A hop with flips but no FLIPS bit, or more than 255 flips.
    #[error("hop {hop}: flips that its take word does not announce")]
    Flips {
        /// The hop's index.
        hop: usize,
    },
    /// A take word that is no take word.
    #[error("hop {hop}: {source}")]
    Take {
        /// The hop's index.
        hop: usize,
        /// Why.
        source: ParamsError,
    },
    /// A list that is no take list, or one of more than 65,535 bytes.
    #[error("hop {hop}: {source}")]
    List {
        /// The hop's index.
        hop: usize,
        /// Why.
        source: TakeListError,
    },
}

/// `amounts`: the most the payer pays and the least delivered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Amounts {
    /// amountIn, bits 0-127.
    pub amount_in: U256,
    /// amountOut, bits 128-255.
    pub amount_out: U256,
}

impl Amounts {
    /// The word.
    pub fn encode(&self) -> Result<U256, RouterWordError> {
        for (value, field) in [(self.amount_in, "amountIn"), (self.amount_out, "amountOut")] {
            if bits(value, 0, 128) != value {
                return Err(RouterWordError::Width { field });
            }
        }
        // 128 bits moved to 128-255: none leaves the word.
        Ok(self.amount_in | self.amount_out.wrapping_shl(128))
    }

    /// The fields of a word (every bit is a field's).
    pub fn decode(word: U256) -> Self {
        Self {
            amount_in: bits(word, 0, 128),
            amount_out: bits(word, 128, 128),
        }
    }
}

/// `dest`: where the output goes, until when, and whether it is unwrapped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dest {
    /// The recipient; zero is the sender.
    pub recipient: Address,
    /// The deadline, a unix time (64 bits).
    pub deadline: u64,
    /// UNWRAP_OUT.
    pub unwrap: bool,
}

impl Dest {
    /// The word.
    pub fn encode(&self) -> U256 {
        // Fields of 160, 64 and 1 bits at 0, 160 and 255: none leaves the word.
        U256::from_be_slice(self.recipient.as_slice())
            | U256::from(self.deadline).wrapping_shl(160)
            | U256::from(u8::from(self.unwrap)).wrapping_shl(UNWRAP_OUT)
    }

    /// The fields of a word, refused with a bit in 224-254.
    pub fn decode(word: U256) -> Result<Self, RouterWordError> {
        let low = bits(word, 0, 160).to_be_bytes::<32>();
        let dest = Self {
            recipient: Address::from_slice(low.get(12..).unwrap_or(&[0; 20])),
            deadline: bits_u64(word, 160, 64),
            unwrap: !bits(word, UNWRAP_OUT, 1).is_zero(),
        };
        if dest.encode() == word {
            Ok(dest)
        } else {
            Err(RouterWordError::DestBits)
        }
    }
}

/// A flip before a hop's take (OLO_ROUTER "Flips"): the router calls `flip(C, pairId | versionTag << 206, restPos,
/// probes)` on the strategy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Flip {
    /// The flip strategy.
    pub strategy: Address,
    /// The pair's id, in the layout's `pos` field.
    pub pair_id: u32,
    /// `restPos`, which FlipStrategy does not read.
    pub rest_pos: Pos,
    /// The probes.
    pub probes: u8,
    /// The byte offset in the hop's list of the pool entry that names the leg the flip grows.
    pub entry: u16,
    /// The pair's version tag (its C's bits 174-223), 0 for the hop's own version; 7 bytes, so below 2^56.
    pub version_tag: u64,
}

/// One hop of a route.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hop {
    /// The C of the version whose orders the list names.
    pub c: U256,
    /// The take word, its router bits included and no tag.
    pub take: TakeParams,
    /// The most the router keeps of this hop's output (a uint112).
    pub keep: U256,
    /// The list.
    pub list: TakeList,
    /// The flips, present exactly when the take word has FLIPS.
    pub flips: Vec<Flip>,
}

/// The `hops` bytes.
pub fn encode_hops(hops: &[Hop]) -> Result<Vec<u8>, RouterWordError> {
    let mut out = Vec::new();
    for (index, h) in hops.iter().enumerate() {
        let take = h.take.encode().map_err(|e| RouterWordError::Take {
            hop: index,
            source: e,
        })?;
        if bits(h.keep, 0, 112) != h.keep {
            return Err(RouterWordError::Width { field: "keep" });
        }
        let list = h.list.encode().map_err(|e| RouterWordError::List {
            hop: index,
            source: e,
        })?;
        let len = u16::try_from(list.len()).map_err(|_| RouterWordError::List {
            hop: index,
            source: TakeListError::SegmentTooLong { len: list.len() },
        })?;
        let flips_on = h.take.router & hop::FLIPS != 0;
        if !flips_on && !h.flips.is_empty() {
            return Err(RouterWordError::Flips { hop: index });
        }
        out.extend_from_slice(&h.c.to_be_bytes::<32>());
        out.extend_from_slice(&take.to_be_bytes::<32>());
        out.extend_from_slice(h.keep.to_be_bytes::<32>().get(18..).unwrap_or(&[0; 14]));
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(&list);
        if flips_on {
            let count =
                u8::try_from(h.flips.len()).map_err(|_| RouterWordError::Flips { hop: index })?;
            out.push(count);
            for flip in &h.flips {
                let tag = flip.version_tag.to_be_bytes();
                let tag = match tag.split_first() {
                    Some((0, rest)) => rest,
                    _ => {
                        return Err(RouterWordError::Width {
                            field: "versionTag",
                        });
                    }
                };
                out.extend_from_slice(flip.strategy.as_slice());
                out.extend_from_slice(&flip.pair_id.to_be_bytes());
                out.extend_from_slice(&flip.rest_pos.0.to_be_bytes());
                out.push(flip.probes);
                out.extend_from_slice(&flip.entry.to_be_bytes());
                out.extend_from_slice(tag);
            }
        }
    }
    Ok(out)
}

/// The hops of `bytes`, each take word, list and flip read strictly (a flip's entry within its list).
pub fn decode_hops(bytes: &[u8]) -> Result<Vec<Hop>, RouterWordError> {
    let mut input = Packed::new(bytes);
    let mut hops = Vec::new();
    while !input.is_done() {
        let index = hops.len();
        let past = RouterWordError::HopPastEnd { hop: index };
        let c = input.uint(32).ok_or(past)?;
        let take =
            TakeParams::decode(input.uint(32).ok_or(past)?).map_err(|e| RouterWordError::Take {
                hop: index,
                source: e,
            })?;
        if !take.tag.is_none() {
            return Err(RouterWordError::TakeTag { hop: index });
        }
        let keep = input.uint(14).ok_or(past)?;
        let len = input.u16().ok_or(past)?;
        let raw = input.take(usize::from(len)).ok_or(past)?;
        let list = TakeList::decode(raw).map_err(|e| RouterWordError::List {
            hop: index,
            source: e,
        })?;
        let mut flips = Vec::new();
        if take.router & hop::FLIPS != 0 {
            let count = input.u8().ok_or(past)?;
            for _ in 0..count {
                let flip = Flip {
                    strategy: input.address().ok_or(past)?,
                    pair_id: input.u32().ok_or(past)?,
                    rest_pos: Pos(input.u32().ok_or(past)?),
                    probes: input.u8().ok_or(past)?,
                    entry: input.u16().ok_or(past)?,
                    version_tag: bits_u64(input.uint(TAG_BYTES).ok_or(past)?, 0, 56),
                };
                // A u16 plus 8: far below usize::MAX.
                if usize::from(flip.entry).saturating_add(POOL_ENTRY_BYTES) > usize::from(len) {
                    return Err(RouterWordError::FlipEntry {
                        hop: index,
                        entry: flip.entry,
                    });
                }
                flips.push(flip);
            }
        }
        hops.push(Hop {
            c,
            take,
            keep,
            list,
            flips,
        });
    }
    Ok(hops)
}

#[cfg(test)]
mod tests;
