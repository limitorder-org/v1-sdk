//! The book's order events (EVENTS.md 3.1, 3.1.1 to 3.1.4): Placed, Modified, Cancelled, Claimed, Ops, Take and
//! BatchUpdated.

use alloy_primitives::{Address, U256};

use crate::protocol::abi::{Fields, bits, bits_u8};
use crate::protocol::batch_word::{BatchPacked, MainWord, SettlementWord};
use crate::protocol::error::{DecodeError, FieldFault};
use crate::protocol::events::{BookEvent, RawLog};
use crate::protocol::fills::{FillRecord, parse_fills};
use crate::protocol::ids::{MarketId, VersionNo, split_market_key};
use crate::protocol::maker_word::{MakerEvent, MakerWord};
use crate::protocol::ops_stream::{OpsStream, parse_ops};

/// `Placed`, `Modified` or `Cancelled`: a maker and its packed word (EVENTS.md 3.1.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MakerLog {
    /// The maker, as logged.
    pub maker: Address,
    /// The packed word.
    pub word: MakerWord,
}

/// `Claimed(address indexed maker, uint256 packed, uint256 amount)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Claimed {
    /// The maker.
    pub maker: Address,
    /// The packed word; its amount is the filled amount paid.
    pub word: MakerWord,
    /// The proceeds without the maker part: an ask's `quoteDown(filled, t)`, a bid's `filled`.
    pub amount: U256,
}

/// `Ops(address indexed maker, bytes ops)`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ops {
    /// The maker.
    pub maker: Address,
    /// The stream.
    pub stream: OpsStream,
}

/// `Take(uint48 indexed marketKey, address indexed taker, uint256 packed, uint256 baseAmount, uint256 quote, uint256
/// fee, bytes fills)`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Take {
    /// The market taken.
    pub market_id: MarketId,
    /// The version taken: every record names an order of it.
    pub version: VersionNo,
    /// The caller.
    pub taker: Address,
    /// `packed[0..7]`: a buy of base.
    pub buy_base: bool,
    /// The base filled.
    pub base_amount: U256,
    /// The exact sum rounded once, before the fee.
    pub quote: U256,
    /// The exact sum's fee, rounded up.
    pub fee: U256,
    /// The records, `packed[8..255]` of them.
    pub fills: Vec<FillRecord>,
}

/// `BatchUpdated(address indexed maker, uint256 packed, uint256 word, uint256 set)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BatchUpdated {
    /// The slot's maker.
    pub maker: Address,
    /// The packed word.
    pub packed: BatchPacked,
    /// W', the slot's main word after the call, as logged.
    pub word: U256,
    /// B', its settlement word after the call, as logged.
    pub set: U256,
    /// W' decoded.
    pub main: MainWord,
    /// B' decoded.
    pub settlement: SettlementWord,
}

fn maker_log(log: &RawLog, event: MakerEvent, name: &'static str) -> Result<MakerLog, DecodeError> {
    let fields = Fields::fixed(log, name, 2, 1)?;
    Ok(MakerLog {
        maker: fields.topic_address(1, "maker")?,
        word: MakerWord::decode(fields.word(0)?, event)?,
    })
}

pub(super) fn placed(log: &RawLog) -> Result<BookEvent, DecodeError> {
    maker_log(log, MakerEvent::Placed, "Placed").map(BookEvent::Placed)
}

pub(super) fn modified(log: &RawLog) -> Result<BookEvent, DecodeError> {
    maker_log(log, MakerEvent::Modified, "Modified").map(BookEvent::Modified)
}

pub(super) fn cancelled(log: &RawLog) -> Result<BookEvent, DecodeError> {
    maker_log(log, MakerEvent::Cancelled, "Cancelled").map(BookEvent::Cancelled)
}

pub(super) fn claimed(log: &RawLog) -> Result<BookEvent, DecodeError> {
    let fields = Fields::fixed(log, "Claimed", 2, 2)?;
    Ok(BookEvent::Claimed(Claimed {
        maker: fields.topic_address(1, "maker")?,
        word: MakerWord::decode(fields.word(0)?, MakerEvent::Claimed)?,
        amount: fields.word(1)?,
    }))
}

pub(super) fn ops(log: &RawLog) -> Result<BookEvent, DecodeError> {
    let (fields, bytes) = Fields::with_bytes(log, "Ops", 2, 1, "ops")?;
    let stream = parse_ops(bytes).map_err(|source| DecodeError::Ops {
        event: "Ops",
        source,
    })?;
    Ok(BookEvent::Ops(Ops {
        maker: fields.topic_address(1, "maker")?,
        stream,
    }))
}

pub(super) fn take(log: &RawLog) -> Result<BookEvent, DecodeError> {
    const EVENT: &str = "Take";
    let (fields, bytes) = Fields::with_bytes(log, EVENT, 3, 5, "fills")?;
    let key = fields.topic_uint(1, 48, "marketKey")?;
    let (market_id, version) = split_market_key(key).ok_or(DecodeError::UintOverflow {
        event: EVENT,
        field: "marketKey",
        bits: 48,
    })?;
    let packed = fields.word(0)?;
    let buy_base = match bits_u8(packed, 0, 8) {
        0 => false,
        1 => true,
        byte => {
            return Err(DecodeError::Field {
                event: EVENT,
                field: "packed",
                fault: FieldFault::BuyBase { byte },
            });
        }
    };
    let count = bits(packed, 8, 248);
    let fills = parse_fills(bytes, count).map_err(|source| DecodeError::Fills {
        event: EVENT,
        source,
    })?;
    Ok(BookEvent::Take(Take {
        market_id,
        version,
        taker: fields.topic_address(2, "taker")?,
        buy_base,
        base_amount: fields.word(1)?,
        quote: fields.word(2)?,
        fee: fields.word(3)?,
        fills,
    }))
}

pub(super) fn batch_updated(log: &RawLog) -> Result<BookEvent, DecodeError> {
    const EVENT: &str = "BatchUpdated";
    let fields = Fields::fixed(log, EVENT, 2, 3)?;
    let (word, set) = (fields.word(1)?, fields.word(2)?);
    Ok(BookEvent::BatchUpdated(BatchUpdated {
        maker: fields.topic_address(1, "maker")?,
        packed: BatchPacked::decode(fields.word(0)?)?,
        word,
        set,
        main: MainWord::decode(word, EVENT)?,
        settlement: SettlementWord::decode(set, EVENT)?,
    }))
}
