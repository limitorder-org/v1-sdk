//! The book entries' packed parameter words (OLO_INDEXING 3's table; 1.1 the tag, 1.4 order ids): `place`, `cancel`
//! and `claim`, `modify`, `take` (and a router hop's take word, OLO_ROUTER "Interface"), `takeThenRest`,
//! `manageBatchSubs` and its amount words. Every field is checked against its width when a word is built, and a word
//! is read strictly: it must be exactly the word its fields build, so a bit no field holds is refused (a bit the book
//! does not read is still the caller's to leave at 0).

use alloy_primitives::U256;
use thiserror::Error;

use crate::protocol::abi::{bits, bits_u8, bits_u16, bits_u32};
use crate::protocol::batch_word::BatchKind;
use crate::protocol::config_word::ConfigWord;
use crate::protocol::ids::{Pos, Slot, Tick, VersionNo};

/// Where the tag sits in a config word C (OLO_INDEXING 1.1: bits 174-223).
const TAG_IN_C: usize = 174;
/// Where a params word or an order id carries the tag (bits 206-255).
const TAG_CARRIED: usize = 206;
/// The tag's width: makerBps 14 | feePpm 20 | version 16.
const TAG_BITS: usize = 50;
/// An order's or a take's amount: 112 bits (OLO_INDEXING 1.2).
const AMOUNT_BITS: usize = 112;
/// A tick in a params word: 26 bits.
const TICK_BITS: usize = 26;
/// FOK's tolerance: 77 bits (params 121-197).
const MAX_LEFT_BITS: usize = 77;

/// A word that is no params word of its entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum ParamsError {
    /// A field past its width.
    #[error("{field} does not fit {bits} bits")]
    Width {
        /// The field.
        field: &'static str,
        /// Its width.
        bits: usize,
    },
    /// A word with a bit set that no field of its entry holds.
    #[error("a {entry} params word with bits outside its fields")]
    Unread {
        /// The entry.
        entry: &'static str,
    },
    /// A batch kind above 4 (OLO_INDEXING 3: 5-15 are BadBatch).
    #[error("batch kind {0} names no operation")]
    BatchKind(u8),
}

/// `value` as a field of `bits` bits at `lo`, refused past its width.
fn field(value: U256, lo: usize, width: usize, name: &'static str) -> Result<U256, ParamsError> {
    if bits(value, 0, width) != value {
        return Err(ParamsError::Width {
            field: name,
            bits: width,
        });
    }
    // Every field ends at or below bit 255 (lo + width <= 256): the shift loses no bit of it.
    Ok(value.wrapping_shl(lo))
}

/// A field narrower than its width, moved to `lo`: a bool, a u8 flag byte, a u16 slot, a u32 position.
fn at(value: impl Into<u64>, lo: usize) -> U256 {
    // The callers' fields end at or below bit 255: the shift loses no bit.
    U256::from(value.into()).wrapping_shl(lo)
}

/// A version's tag (OLO_INDEXING 1.1): its maker share, fee and number, `makerBps | feePpm << 14 | version << 34`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Tag {
    /// The makers' part of the fee, bps (14 bits).
    pub maker_bps: u32,
    /// The taker fee, ppm (20 bits).
    pub fee_ppm: u32,
    /// The version (16 bits).
    pub version: VersionNo,
}

impl Tag {
    /// The tag of config word C: its bits 174-223.
    pub fn of_config(c: U256) -> Self {
        let word = ConfigWord::decode(c);
        Self {
            maker_bps: word.maker_bps,
            fee_ppm: word.fee_ppm,
            version: word.version,
        }
    }

    /// The tag a params word or an order id carries in bits 206-255.
    pub fn carried_by(word: U256) -> Self {
        Self::from_bits(bits(word, TAG_CARRIED, TAG_BITS))
    }

    fn from_bits(tag: U256) -> Self {
        Self {
            maker_bps: bits_u32(tag, 0, 14),
            fee_ppm: bits_u32(tag, 14, 20),
            version: VersionNo(bits_u16(tag, 34)),
        }
    }

    /// The tag's 50 bits.
    pub fn bits(self) -> Result<U256, ParamsError> {
        Ok(field(U256::from(self.maker_bps), 0, 14, "makerBps")?
            | field(U256::from(self.fee_ppm), 14, 20, "feePpm")?
            | at(self.version.0, 34))
    }

    /// The tag in bits 206-255, as a params word or an order id carries it.
    pub fn carried(self) -> Result<U256, ParamsError> {
        // 50 bits moved to 206-255: no bit leaves the word.
        Ok(self.bits()?.wrapping_shl(TAG_CARRIED))
    }

    /// Whether this is no tag at all (bits 206-255 zero).
    pub fn is_none(self) -> bool {
        self == Self::default()
    }
}

/// A version's C from its market's K and its tag: `k | tag << 174` (OLO_INDEXING 3: the book forms it so).
pub fn config_of(k: U256, tag: Tag) -> Result<U256, ParamsError> {
    // 50 bits moved to 174-223.
    Ok(ConfigWord::decode(k).key() | tag.bits()?.wrapping_shl(TAG_IN_C))
}

/// A pool order's id: `pos | tag << 206` (OLO_INDEXING 1.4).
pub fn order_id(pos: Pos, tag: Tag) -> Result<U256, ParamsError> {
    Ok(U256::from(pos.0) | tag.carried()?)
}

/// Checks that `word` is exactly what its decoded fields build.
fn canonical<T, W: PartialEq>(
    word: W,
    decoded: T,
    encode: impl Fn(&T) -> Result<W, ParamsError>,
    entry: &'static str,
) -> Result<T, ParamsError> {
    if encode(&decoded)? == word {
        Ok(decoded)
    } else {
        Err(ParamsError::Unread { entry })
    }
}

/// `place(K, p)`: `isBid 0 | tick 1-26 | amount 27-138 | pos 139-170 | flags 171-178`, no tag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlaceParams {
    /// A bid.
    pub is_bid: bool,
    /// The tick.
    pub tick: Tick,
    /// The amount, base wei (stored as `toUnits` of it).
    pub amount: U256,
    /// The position.
    pub pos: Pos,
    /// The settle flags (WALLET 0x02, AUTO 0x04, CALLBACK 0x08) and the probes in bits 4-7.
    pub flags: u8,
}

impl PlaceParams {
    /// The word.
    pub fn encode(&self) -> Result<U256, ParamsError> {
        Ok(U256::from(u8::from(self.is_bid))
            | field(U256::from(self.tick.0), 1, TICK_BITS, "tick")?
            | field(self.amount, 27, AMOUNT_BITS, "amount")?
            | at(self.pos.0, 139)
            | at(self.flags, 171))
    }

    /// The fields of a word.
    pub fn decode(word: U256) -> Result<Self, ParamsError> {
        let decoded = Self {
            is_bid: bits(word, 0, 1) == U256::from(1u8),
            tick: Tick(bits_u32(word, 1, TICK_BITS)),
            amount: bits(word, 27, AMOUNT_BITS),
            pos: Pos(bits_u32(word, 139, 32)),
            flags: bits_u8(word, 171, 8),
        };
        canonical(word, decoded, Self::encode, "place")
    }
}

/// `cancel(K, p)` and `claim(K, p)`: `pos 0-31 | flags 32-39 | tag 206-255`, the order id with its flags.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SettleParams {
    /// The position.
    pub pos: Pos,
    /// The settle flags.
    pub flags: u8,
    /// The order's version's tag.
    pub tag: Tag,
}

impl SettleParams {
    /// The word.
    pub fn encode(&self) -> Result<U256, ParamsError> {
        Ok(U256::from(self.pos.0) | at(self.flags, 32) | self.tag.carried()?)
    }

    /// The fields of a word.
    pub fn decode(word: U256) -> Result<Self, ParamsError> {
        let decoded = Self {
            pos: Pos(bits_u32(word, 0, 32)),
            flags: bits_u8(word, 32, 8),
            tag: Tag::carried_by(word),
        };
        canonical(word, decoded, Self::encode, "cancel or claim")
    }
}

/// `modify(K, p)`: `pos 0-31 | newTick 32-57 | newAmount 58-169 | flags 170-177 | tag 206-255`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModifyParams {
    /// The position.
    pub pos: Pos,
    /// The new tick.
    pub new_tick: Tick,
    /// The new amount, base wei.
    pub new_amount: U256,
    /// The settle flags.
    pub flags: u8,
    /// The current version's tag.
    pub tag: Tag,
}

impl ModifyParams {
    /// The word.
    pub fn encode(&self) -> Result<U256, ParamsError> {
        Ok(U256::from(self.pos.0)
            | field(U256::from(self.new_tick.0), 32, TICK_BITS, "newTick")?
            | field(self.new_amount, 58, AMOUNT_BITS, "newAmount")?
            | at(self.flags, 170)
            | self.tag.carried()?)
    }

    /// The fields of a word.
    pub fn decode(word: U256) -> Result<Self, ParamsError> {
        let decoded = Self {
            pos: Pos(bits_u32(word, 0, 32)),
            new_tick: Tick(bits_u32(word, 32, TICK_BITS)),
            new_amount: bits(word, 58, AMOUNT_BITS),
            flags: bits_u8(word, 170, 8),
            tag: Tag::carried_by(word),
        };
        canonical(word, decoded, Self::encode, "modify")
    }
}

/// Take mode bits (OLO_INDEXING 3, "Take mode").
pub mod mode {
    /// Settle through the wallet.
    pub const WALLET: u8 = 0x01;
    /// The amount is quote wei (`take`, `takeAndPay` only).
    pub const QUOTE: u8 = 0x02;
    /// The account first, the wallet for the rest.
    pub const AUTO: u8 = 0x04;
    /// The wallet's payment by `oloPayCallback`.
    pub const CALLBACK: u8 = 0x08;
    /// Fill or kill (`take`, `takeAndPay` only).
    pub const FOK: u8 = 0x80;
}

/// A router hop's bits in a take word (OLO_ROUTER "Interface": bits 198-205 the router's).
pub mod hop {
    /// The input from the payer, by callback (bit 198).
    pub const FROM_PAYER: u8 = 0x01;
    /// The output to the recipient (bit 199).
    pub const TO_RECIPIENT: u8 = 0x02;
    /// Flips before the take (bit 200).
    pub const FLIPS: u8 = 0x04;
}

/// `take(K, list, p)` and a router hop's take word: `buyBase 0 | amount 1-112 | mode 113-120 | maxLeft 121-197 |
/// router bits 198-205 | tag 206-255`. The book reads no router bit; a router writes the tag itself, so its take words
/// carry none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TakeParams {
    /// A buy of base.
    pub buy_base: bool,
    /// The amount: base wei, or quote wei in quote mode; 0 a router's auto amount.
    pub amount: U256,
    /// The mode byte.
    pub mode: u8,
    /// FOK's tolerance, in the amount's unit (77 bits).
    pub max_left: U256,
    /// Bits 198-205: a router hop's FROM_PAYER, TO_RECIPIENT, FLIPS.
    pub router: u8,
    /// The tag of the version whose orders the list names.
    pub tag: Tag,
}

impl TakeParams {
    /// The word.
    pub fn encode(&self) -> Result<U256, ParamsError> {
        Ok(U256::from(u8::from(self.buy_base))
            | field(self.amount, 1, AMOUNT_BITS, "amount")?
            | at(self.mode, 113)
            | field(self.max_left, 121, MAX_LEFT_BITS, "maxLeft")?
            | at(self.router, 198)
            | self.tag.carried()?)
    }

    /// The fields of a word.
    pub fn decode(word: U256) -> Result<Self, ParamsError> {
        let decoded = Self {
            buy_base: bits(word, 0, 1) == U256::from(1u8),
            amount: bits(word, 1, AMOUNT_BITS),
            mode: bits_u8(word, 113, 8),
            max_left: bits(word, 121, MAX_LEFT_BITS),
            router: bits_u8(word, 198, 8),
            tag: Tag::carried_by(word),
        };
        canonical(word, decoded, Self::encode, "take")
    }
}

/// `takeThenRest(K, list, p)`: `buyBase 0 | amount 1-112 | mode 113-120 | limitTick 121-146 | pos 147-178 | the fills'
/// tag 206-255`; the rest's probes in mode bits 4-6.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RestParams {
    /// A buy of base.
    pub buy_base: bool,
    /// The amount, base wei.
    pub amount: U256,
    /// The mode byte: WALLET, AUTO, CALLBACK and the probes 0x70.
    pub mode: u8,
    /// The rest's tick.
    pub limit_tick: Tick,
    /// The rest's position.
    pub pos: Pos,
    /// The tag of the version the fills are in.
    pub tag: Tag,
}

impl RestParams {
    /// The word.
    pub fn encode(&self) -> Result<U256, ParamsError> {
        Ok(U256::from(u8::from(self.buy_base))
            | field(self.amount, 1, AMOUNT_BITS, "amount")?
            | at(self.mode, 113)
            | field(U256::from(self.limit_tick.0), 121, TICK_BITS, "limitTick")?
            | at(self.pos.0, 147)
            | self.tag.carried()?)
    }

    /// The fields of a word.
    pub fn decode(word: U256) -> Result<Self, ParamsError> {
        let decoded = Self {
            buy_base: bits(word, 0, 1) == U256::from(1u8),
            amount: bits(word, 1, AMOUNT_BITS),
            mode: bits_u8(word, 113, 8),
            limit_tick: Tick(bits_u32(word, 121, TICK_BITS)),
            pos: Pos(bits_u32(word, 147, 32)),
            tag: Tag::carried_by(word),
        };
        canonical(word, decoded, Self::encode, "takeThenRest")
    }
}

/// `manageBatchSubs(K, p, amountWords)`'s `p`: `kind 0-3 | slot 4-19 | flags 20-27 | mask 28-31 | ticks of orders 0-3
/// (26 bits) at 32, 58, 84, 110 | sides 136-139 | tag 206-255` (a post carries no tag).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BatchParams {
    /// The operation.
    pub kind: BatchKind,
    /// The slot.
    pub slot: Slot,
    /// The settle flags.
    pub flags: u8,
    /// The indices a modify or cancel names (4 bits).
    pub mask: u8,
    /// Each order's tick.
    pub ticks: [Tick; 4],
    /// Each order's side, a bid when set.
    pub sides: [bool; 4],
    /// The slot's version's tag.
    pub tag: Tag,
}

fn batch_kind(code: u8) -> Result<BatchKind, ParamsError> {
    match code {
        0 => Ok(BatchKind::Post),
        1 => Ok(BatchKind::Replace),
        2 => Ok(BatchKind::Modify),
        3 => Ok(BatchKind::Cancel),
        4 => Ok(BatchKind::Claim),
        other => Err(ParamsError::BatchKind(other)),
    }
}

fn batch_code(kind: BatchKind) -> u8 {
    match kind {
        BatchKind::Post => 0,
        BatchKind::Replace => 1,
        BatchKind::Modify => 2,
        BatchKind::Cancel => 3,
        BatchKind::Claim => 4,
    }
}

impl BatchParams {
    /// The word.
    pub fn encode(&self) -> Result<U256, ParamsError> {
        let mut word = U256::from(batch_code(self.kind))
            | at(self.slot.0, 4)
            | at(self.flags, 20)
            | field(U256::from(self.mask), 28, 4, "mask")?
            | self.tag.carried()?;
        for (i, (tick, side)) in self.ticks.iter().zip(self.sides).enumerate() {
            // i < 4: bit offsets below 256, nothing saturates.
            let lo = 32usize.saturating_add(i.saturating_mul(TICK_BITS));
            word |= field(U256::from(tick.0), lo, TICK_BITS, "tick")?;
            word |= at(u8::from(side), 136usize.saturating_add(i));
        }
        Ok(word)
    }

    /// The fields of a word.
    pub fn decode(word: U256) -> Result<Self, ParamsError> {
        let mut ticks = [Tick(0); 4];
        let mut sides = [false; 4];
        for (i, (tick, side)) in ticks.iter_mut().zip(sides.iter_mut()).enumerate() {
            let at = 32usize.saturating_add(i.saturating_mul(TICK_BITS));
            *tick = Tick(bits_u32(word, at, TICK_BITS));
            *side = bits(word, 136usize.saturating_add(i), 1) == U256::from(1u8);
        }
        let decoded = Self {
            kind: batch_kind(bits_u8(word, 0, 4))?,
            slot: Slot(bits_u16(word, 4)),
            flags: bits_u8(word, 20, 8),
            mask: bits_u8(word, 28, 4),
            ticks,
            sides,
            tag: Tag::carried_by(word),
        };
        canonical(word, decoded, Self::encode, "manageBatchSubs")
    }
}

/// `manageBatchSubs`'s two amount words: `[amount0 0-111 | amount1 112-223, amount2 0-111 | amount3 112-223]`.
pub fn amount_words(amounts: [U256; 4]) -> Result<[U256; 2], ParamsError> {
    let [a0, a1, a2, a3] = amounts;
    Ok([
        field(a0, 0, AMOUNT_BITS, "amount0")? | field(a1, AMOUNT_BITS, AMOUNT_BITS, "amount1")?,
        field(a2, 0, AMOUNT_BITS, "amount2")? | field(a3, AMOUNT_BITS, AMOUNT_BITS, "amount3")?,
    ])
}

/// The four amounts of `manageBatchSubs`'s amount words; bits 224-255 of either are refused.
pub fn amounts_of(words: [U256; 2]) -> Result<[U256; 4], ParamsError> {
    let [w0, w1] = words;
    let amounts = [
        bits(w0, 0, AMOUNT_BITS),
        bits(w0, AMOUNT_BITS, AMOUNT_BITS),
        bits(w1, 0, AMOUNT_BITS),
        bits(w1, AMOUNT_BITS, AMOUNT_BITS),
    ];
    canonical(words, amounts, |a| amount_words(*a), "amount words")
}

#[cfg(test)]
mod tests;
