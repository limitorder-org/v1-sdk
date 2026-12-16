//! Decoding errors (EVENTS.md 1.5): a log that fails a check of its source's table is a decode error, and an
//! amount computation that would leave 256 bits is an arithmetic error (EVENTS.md 1.1: arithmetic is exact).

use alloy_primitives::{B256, U256};

/// A log that does not decode as its source's table says (EVENTS.md 1.5, 3).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum DecodeError {
    /// Topic 0 is missing or names no event of the emitter's source.
    #[error("{emitter} log with topic0 {topic0:?}, no event of that source")]
    UnknownTopic {
        /// The emitter's source (`book`, ...).
        emitter: &'static str,
        /// The log's topic 0, if it has one.
        topic0: Option<B256>,
    },
    /// The number of topics differs from the signature's (EVENTS.md 1.5, check 1).
    #[error("{event}: {got} topics, expected {expected}")]
    TopicCount {
        /// The event.
        event: &'static str,
        /// The signature's topics, topic 0 included.
        expected: usize,
        /// The log's.
        got: usize,
    },
    /// The data length differs from the signature's static size (EVENTS.md 1.5, check 2).
    #[error("{event}: {got} data bytes, expected {expected}")]
    DataLength {
        /// The event.
        event: &'static str,
        /// The signature's data length.
        expected: usize,
        /// The log's.
        got: usize,
    },
    /// An address value with a nonzero top 12 bytes (EVENTS.md 1.5, check 3).
    #[error("{event}.{field}: an address with nonzero high bytes")]
    AddressHighBits {
        /// The event.
        event: &'static str,
        /// The field.
        field: &'static str,
    },
    /// A `uintN` value, N < 256, that does not fit in N bits (EVENTS.md 1.5, check 3).
    #[error("{event}.{field}: wider than {bits} bits")]
    UintOverflow {
        /// The event.
        event: &'static str,
        /// The field.
        field: &'static str,
        /// N.
        bits: u16,
    },
    /// A `bool` value other than 0 or 1 (EVENTS.md 1.5, check 3).
    #[error("{event}.{field}: a bool other than 0 or 1")]
    Bool {
        /// The event.
        event: &'static str,
        /// The field.
        field: &'static str,
    },
    /// A `bytes` value whose ABI encoding is not the canonical one (EVENTS.md 1.5, check 2).
    #[error("{event}.{field}: {fault}")]
    BytesEncoding {
        /// The event.
        event: &'static str,
        /// The field.
        field: &'static str,
        /// What is not canonical.
        fault: BytesFault,
    },
    /// An `Ops` stream that does not parse (EVENTS.md 3.1.3).
    #[error("{event}.ops: {source}")]
    Ops {
        /// The event.
        event: &'static str,
        /// Why.
        source: OpsError,
    },
    /// A `Take`'s fills that do not parse (EVENTS.md 3.1.4).
    #[error("{event}.fills: {source}")]
    Fills {
        /// The event.
        event: &'static str,
        /// Why.
        source: FillsError,
    },
    /// Reserved bits of a packed word are set (EVENTS.md 1.5, check 4).
    #[error("{event}.{field}: reserved bits are set")]
    ReservedBits {
        /// The event.
        event: &'static str,
        /// The packed word.
        field: &'static str,
    },
    /// A field breaks one of the additional checks its section lists.
    #[error("{event}.{field}: {fault}")]
    Field {
        /// The event.
        event: &'static str,
        /// The field.
        field: &'static str,
        /// What is wrong with it.
        fault: FieldFault,
    },
}

/// A field check of EVENTS.md 3 beyond the ABI's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum FieldFault {
    /// An order's q and amount that no order can hold (EVENTS.md 3.1.1; OLO_INDEXING 1.2).
    #[error(transparent)]
    Units(#[from] UnitsError),
    /// A pair named with `token0 ≥ token1` (EVENTS.md 3.1: the pair events name it sorted).
    #[error("token0 not below token1")]
    PairOrder,
    /// A `PoolWarmed` count of 0 or of 2^64 or more (EVENTS.md 3.1).
    #[error("a warm count of 0 or of 2^64 or more")]
    WarmCount,
    /// A `Take`'s `buyBase` byte other than 0 or 1 (EVENTS.md 3.1).
    #[error("buyBase {byte}, neither 0 nor 1")]
    BuyBase {
        /// The byte.
        byte: u8,
    },
    /// A `BatchUpdated` kind above 4 (EVENTS.md 3.1.2).
    #[error("batch kind {kind} above 4")]
    BatchKind {
        /// The kind.
        kind: u8,
    },
}

/// How a `bytes` value's ABI encoding is not the canonical one (EVENTS.md 1.5, check 2): the offset is the head's
/// size, the length word is followed by exactly `ceil(len / 32)` words, and the padding bytes are zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum BytesFault {
    /// The offset is not the head's size.
    #[error("offset {offset}, expected {expected}")]
    Offset {
        /// The offset given.
        offset: U256,
        /// The head's size.
        expected: usize,
    },
    /// The data's length is not the head, the length word and the padded bytes.
    #[error("{got} data bytes for {len} bytes, expected {expected}")]
    Length {
        /// The value's length.
        len: U256,
        /// The data length that encodes it.
        expected: usize,
        /// The data length given.
        got: usize,
    },
    /// A padding byte is not zero.
    #[error("a nonzero padding byte")]
    Padding,
}

/// An `Ops` stream that does not parse (EVENTS.md 3.1.3); `at` is the byte offset in the stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum OpsError {
    /// The stream is empty, or its header runs past it.
    #[error("a header of {words} words runs past the stream")]
    HeaderPastEnd {
        /// The header's word count, nM.
        words: u8,
    },
    /// An op code of 0 or above 7.
    #[error("op code {code} at {at}")]
    UnknownCode {
        /// The offset.
        at: usize,
        /// The code.
        code: u8,
    },
    /// An op cut short by the stream's end: trailing bytes that are not a whole op.
    #[error("op code {code} at {at} cut short")]
    Truncated {
        /// The offset.
        at: usize,
        /// The code.
        code: u8,
    },
    /// An op naming a header word `c ≥ nM`.
    #[error("op at {at} names header word {c} of {words}")]
    WordIndex {
        /// The offset.
        at: usize,
        /// The index named.
        c: u8,
        /// The header's word count.
        words: u8,
    },
    /// A PLACE whose side byte has bits 1 to 3 set.
    #[error("PLACE at {at} with side byte {side:#04x}: bits 1 to 3 set")]
    SideBits {
        /// The offset.
        at: usize,
        /// The side byte.
        side: u8,
    },
    /// A TAKE after an op that is not one (EVENTS.md 3.1.3).
    #[error("TAKE at {at} after another op")]
    TakeAfterOp {
        /// The offset.
        at: usize,
    },
    /// A TAKE whose flags carry a bit its kind does not have: without REST anything but buyBase, quote mode and
    /// fill-or-kill; with REST anything but buyBase, REST and the probes (EVENTS.md 3.1.3).
    #[error("TAKE at {at} with flags {flags:#04x}")]
    TakeFlags {
        /// The offset.
        at: usize,
        /// The flags.
        flags: u8,
    },
}

/// A `Take`'s fills that do not parse (EVENTS.md 3.1.4); `at` is the byte offset in the fills.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum FillsError {
    /// A segment header (`kind u8 | len u24`) running past the fills.
    #[error("a segment header at {at} runs past the fills")]
    HeaderPastEnd {
        /// The offset.
        at: usize,
    },
    /// A segment kind other than 0 and 1.
    #[error("segment kind {kind} at {at}")]
    UnknownKind {
        /// The offset.
        at: usize,
        /// The kind.
        kind: u8,
    },
    /// A take of no record (`count` 0): a take that fills nothing logs nothing (EVENTS.md 3.1.4; OLO_INDEXING 4.3).
    #[error("a take of no fill record")]
    NoRecords,
    /// A segment of length 0: the book logs none (EVENTS.md 3.1.4; OLO_INDEXING 4.4).
    #[error("an empty segment at {at}")]
    EmptySegment {
        /// The offset.
        at: usize,
    },
    /// A segment running past the fills.
    #[error("the segment at {at} runs past the fills")]
    SegmentPastEnd {
        /// The offset.
        at: usize,
    },
    /// A pool segment whose length is not a multiple of 9.
    #[error("the pool segment at {at} has {len} bytes, not a multiple of 9")]
    PoolLength {
        /// The offset.
        at: usize,
        /// Its length.
        len: usize,
    },
    /// A batch group of no record (`n = 0`).
    #[error("an empty batch group at {at}")]
    EmptyGroup {
        /// The offset.
        at: usize,
    },
    /// A batch group running past its segment, and so past the bytes the segment's records may take.
    #[error("the batch group at {at} runs past its segment")]
    GroupPastSegment {
        /// The offset.
        at: usize,
    },
    /// A batch record's index above 3.
    #[error("batch record at {at}: index {index} above 3")]
    IndexAbove3 {
        /// The offset.
        at: usize,
        /// The index.
        index: u8,
    },
    /// A record of 0 units.
    #[error("record at {at} fills 0 units")]
    ZeroUnits {
        /// The offset.
        at: usize,
    },
    /// A record's q above 25.
    #[error("record at {at}: q {q} above 25")]
    QAbove25 {
        /// The offset.
        at: usize,
        /// The q.
        q: u8,
    },
    /// A record count different from the `Take`'s `count`.
    #[error("{records} records, count {count}")]
    CountMismatch {
        /// The packed word's count.
        count: U256,
        /// The records parsed.
        records: usize,
    },
}

/// An order amount, or a field of a position word, outside what an order holds (OLO_INDEXING 1.2, 2): an order stores
/// `units × 10^q` base wei with `q ≤ 25` and `units < 2^30`, at a tick of 26 bits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum UnitsError {
    /// q above 25.
    #[error("q {q} above 25")]
    QAbove25 {
        /// The q.
        q: u8,
    },
    /// An amount that is not a whole multiple of `10^q`.
    #[error("not a whole number of units of 10^{q}")]
    NotWholeUnits {
        /// The q.
        q: u8,
    },
    /// `2^30` units of `10^q` or more.
    #[error("2^30 units of 10^{q} or more")]
    TooManyUnits {
        /// The q.
        q: u8,
    },
    /// A tick of more than 26 bits, the width of the words' tick fields (OLO_INDEXING 2, 4.1).
    #[error("tick {tick} wider than 26 bits")]
    TickTooWide {
        /// The tick.
        tick: u32,
    },
}

/// A computation that would leave its type: an amount past 256 bits, a count past its integer. The book's values are
/// bounded far below either, so this marks a log no deployed book can emit or a defect, never a rounding (EVENTS.md
/// 1.1: arithmetic is exact).
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{op} overflows")]
pub struct ArithmeticError {
    /// The operation.
    pub op: &'static str,
}

/// A config word whose structure no version of a listed market has (OLO_INDEXING 1.1; EVENTS.md 4.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ConfigFault {
    /// Bits 171 to 173 are set (bit 170 marks a proprietary listing).
    #[error("bits 171 to 173 set")]
    ReservedBits,
    /// A spacing other than 1, 10, 100 and 1000.
    #[error("spacing {spacing}")]
    Spacing {
        /// The spacing.
        spacing: u32,
    },
    /// A token id of 0.
    #[error("a token id of 0")]
    ZeroTokenId,
    /// The same token as base and quote.
    #[error("base id equals quote id")]
    SameTokens,
    /// A fee above 1,000,000 ppm.
    #[error("fee {fee_ppm} ppm above 1,000,000")]
    FeePpm {
        /// The fee.
        fee_ppm: u32,
    },
    /// A maker share above 10,000 bps.
    #[error("maker share {maker_bps} bps above 10,000")]
    MakerBps {
        /// The share.
        maker_bps: u32,
    },
    /// Version 0.
    #[error("version 0")]
    ZeroVersion,
    /// Market id 0.
    #[error("market id 0")]
    ZeroMarketId,
}
