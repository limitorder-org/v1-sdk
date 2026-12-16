//! The strict ABI reader of EVENTS.md 1.5: exact topic count and data length, canonical `bytes` encodings,
//! addresses with zero high bytes, `uintN` values within N bits, `bool`s of 0 or 1; and the bit fields of packed
//! words (EVENTS.md 1.1: `w[a..b]` is bits a to b, counted from the least significant).

use alloy_primitives::{Address, B256, U256};

use crate::protocol::error::{BytesFault, DecodeError};
use crate::protocol::events::RawLog;

/// The width of an ABI word.
const WORD: usize = 32;

/// One log read as one event's signature (EVENTS.md 1.5). Every reader names the field it reads, for the error.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Fields<'a> {
    log: &'a RawLog,
    event: &'static str,
}

impl<'a> Fields<'a> {
    /// A log of a signature of `topics` topics (topic 0 included) and `words` static data words (checks 1 and 2).
    pub(crate) fn fixed(
        log: &'a RawLog,
        event: &'static str,
        topics: usize,
        words: usize,
    ) -> Result<Self, DecodeError> {
        let fields = Self::topics(log, event, topics)?;
        // `words` is a signature's static word count, a handful: the product is far below usize::MAX.
        let expected = words.saturating_mul(WORD);
        if log.data.len() != expected {
            return Err(DecodeError::DataLength {
                event,
                expected,
                got: log.data.len(),
            });
        }
        Ok(fields)
    }

    /// A log whose data is a head of `head` words, the last the offset of a `bytes` value, then that value: the
    /// reader and the value's bytes. The encoding must be the canonical one (check 2): the offset is the head's size,
    /// the length word is followed by exactly `ceil(len / 32)` words, and the padding bytes are zero.
    pub(crate) fn with_bytes(
        log: &'a RawLog,
        event: &'static str,
        topics: usize,
        head: usize,
        field: &'static str,
    ) -> Result<(Self, &'a [u8]), DecodeError> {
        let fields = Self::topics(log, event, topics)?;
        let fault = |fault| DecodeError::BytesEncoding {
            event,
            field,
            fault,
        };
        let head_bytes = head.checked_mul(WORD).ok_or(fault(BytesFault::Padding))?;
        let offset = fields.word(head.checked_sub(1).ok_or(fault(BytesFault::Padding))?)?;
        if offset != U256::from(head_bytes) {
            return Err(fault(BytesFault::Offset {
                offset,
                expected: head_bytes,
            }));
        }
        let len = fields.word(head)?;
        let short = |expected| {
            fault(BytesFault::Length {
                len,
                expected,
                got: log.data.len(),
            })
        };
        let body = head_bytes.checked_add(WORD).ok_or(short(usize::MAX))?;
        let len_bytes = usize::try_from(len).map_err(|_| short(usize::MAX))?;
        let padded = len_bytes
            .div_ceil(WORD)
            .checked_mul(WORD)
            .ok_or(short(usize::MAX))?;
        let end = body.checked_add(len_bytes).ok_or(short(usize::MAX))?;
        let expected = body.checked_add(padded).ok_or(short(usize::MAX))?;
        if log.data.len() != expected {
            return Err(short(expected));
        }
        let value = log.data.get(body..end).ok_or(short(expected))?;
        let padding = log.data.get(end..).ok_or(short(expected))?;
        if padding.iter().any(|byte| *byte != 0) {
            return Err(fault(BytesFault::Padding));
        }
        Ok((fields, value))
    }

    fn topics(log: &'a RawLog, event: &'static str, topics: usize) -> Result<Self, DecodeError> {
        if log.topics.len() != topics {
            return Err(DecodeError::TopicCount {
                event,
                expected: topics,
                got: log.topics.len(),
            });
        }
        Ok(Self { log, event })
    }

    /// Topic `i`.
    fn topic(&self, i: usize) -> Result<B256, DecodeError> {
        self.log
            .topics
            .get(i)
            .copied()
            .ok_or(DecodeError::TopicCount {
                event: self.event,
                // The error's field only: `i` is a topic index below 4.
                expected: i.saturating_add(1),
                got: self.log.topics.len(),
            })
    }

    /// Data word `i`.
    pub(crate) fn word(&self, i: usize) -> Result<U256, DecodeError> {
        let (words, _) = self.log.data.as_chunks::<WORD>();
        let word = words.get(i).ok_or(DecodeError::DataLength {
            event: self.event,
            // The error's field only: `i` is a word index of the signature's head.
            expected: i.saturating_add(1).saturating_mul(WORD),
            got: self.log.data.len(),
        })?;
        Ok(U256::from_be_bytes(*word))
    }

    /// An indexed `address`.
    pub(crate) fn topic_address(
        &self,
        i: usize,
        field: &'static str,
    ) -> Result<Address, DecodeError> {
        address(self.topic(i)?, self.event, field)
    }

    /// An indexed `uintN`.
    pub(crate) fn topic_uint(
        &self,
        i: usize,
        bits: u16,
        field: &'static str,
    ) -> Result<U256, DecodeError> {
        self.fit(U256::from_be_bytes(self.topic(i)?.0), bits, field)
    }

    /// An `address` in data word `i`.
    pub(crate) fn address(&self, i: usize, field: &'static str) -> Result<Address, DecodeError> {
        address(B256::from(self.word(i)?), self.event, field)
    }

    /// A `uintN` in data word `i`.
    pub(crate) fn uint(
        &self,
        i: usize,
        bits: u16,
        field: &'static str,
    ) -> Result<U256, DecodeError> {
        self.fit(self.word(i)?, bits, field)
    }

    /// A `bool` in data word `i`.
    pub(crate) fn bool(&self, i: usize, field: &'static str) -> Result<bool, DecodeError> {
        let word = self.word(i)?;
        if word == U256::ZERO {
            Ok(false)
        } else if word == U256::from(1u8) {
            Ok(true)
        } else {
            Err(DecodeError::Bool {
                event: self.event,
                field,
            })
        }
    }

    /// `value` as a `uintN`: it must fit in N bits (check 3).
    fn fit(&self, value: U256, bits: u16, field: &'static str) -> Result<U256, DecodeError> {
        if value.bit_len() > usize::from(bits) {
            return Err(DecodeError::UintOverflow {
                event: self.event,
                field,
                bits,
            });
        }
        Ok(value)
    }

    /// A `uintN` that the decoder checked to fit in N bits, as the integer type N fits.
    pub(crate) fn narrow<T: TryFrom<U256>>(
        &self,
        value: U256,
        bits: u16,
        field: &'static str,
    ) -> Result<T, DecodeError> {
        T::try_from(value).map_err(|_| DecodeError::UintOverflow {
            event: self.event,
            field,
            bits,
        })
    }
}

/// An address held in a 32-byte word, whose top 12 bytes MUST be zero (EVENTS.md 1.1, 1.5 check 3).
pub(crate) fn address(
    word: B256,
    event: &'static str,
    field: &'static str,
) -> Result<Address, DecodeError> {
    if word.0.iter().take(12).any(|byte| *byte != 0) {
        return Err(DecodeError::AddressHighBits { event, field });
    }
    Ok(Address::from_word(word))
}

/// Bits `lo .. lo + width - 1` of `word`, as an unsigned integer (EVENTS.md 1.1 notation). A width above 256
/// reads to the word's top.
pub fn bits(word: U256, lo: usize, width: usize) -> U256 {
    // Right shifts drop the bits below `lo`, and the mask keeps `width` bits (all 256 for a width of 256 or more):
    // dropping bits is what a field read does, and neither shift can lose one that belongs to the field.
    let mask = U256::MAX.wrapping_shr(256usize.saturating_sub(width));
    word.wrapping_shr(lo) & mask
}

/// [`bits`] of a field at most 32 bits wide.
pub(crate) fn bits_u32(word: U256, lo: usize, width: usize) -> u32 {
    // Masked to at most 32 bits: the conversion is exact.
    bits(word, lo, width.min(32)).saturating_to::<u32>()
}

/// [`bits`] of a field at most 16 bits wide.
pub(crate) fn bits_u16(word: U256, lo: usize) -> u16 {
    // Masked to 16 bits: the conversion is exact.
    bits(word, lo, 16).saturating_to::<u16>()
}

/// [`bits`] of a field at most 8 bits wide.
pub(crate) fn bits_u8(word: U256, lo: usize, width: usize) -> u8 {
    // Masked to at most 8 bits: the conversion is exact.
    bits(word, lo, width.min(8)).saturating_to::<u8>()
}

/// [`bits`] of a field at most 64 bits wide.
pub(crate) fn bits_u64(word: U256, lo: usize, width: usize) -> u64 {
    // Masked to at most 64 bits: the conversion is exact.
    bits(word, lo, width.min(64)).saturating_to::<u64>()
}

/// Whether bits `lo .. lo + width - 1` of `word` are all zero.
pub(crate) fn bits_clear(word: U256, lo: usize, width: usize) -> bool {
    bits(word, lo, width).is_zero()
}

#[cfg(test)]
mod tests;
