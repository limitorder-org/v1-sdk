//! A Broker's bulk op stream (IBROKER `runBulk`, BROKER_HOSTING "Bulk"): 1 to 64 operations, each a header byte (its
//! `OpKind` in bits 0-6, SAME_KEY in bit 7 when its market key is the operation before's), the key K (32 bytes, unless
//! SAME_KEY; the first operation's SAME_KEY is BadOps), the params word, a Batch's two amount words, a Take's or a
//! TakeAndRest's list as a 3-byte length and its bytes. The decoder reads either form of a repeated key; the encoder
//! writes SAME_KEY whenever the key repeats.

use alloy_primitives::U256;
use thiserror::Error;

use crate::protocol::market_op::MarketOp;
use crate::protocol::packed::Packed;
use crate::protocol::params::{
    BatchParams, ModifyParams, ParamsError, PlaceParams, RestParams, SettleParams, TakeParams,
    amounts_of,
};
use crate::protocol::take_list::{TakeList, TakeListError};

/// The most operations a bulk holds (IBROKER: BulkTooLarge above).
pub const BULK_MAX: usize = 64;
/// Header bit 7: the key is the operation before's.
const SAME_KEY: u8 = 0x80;
/// The longest list a 3-byte length names.
const LIST_MAX: usize = (1 << 24) - 1;

/// A stream that is no bulk.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum BulkError {
    /// No operation (EmptyBulk).
    #[error("an empty bulk")]
    Empty,
    /// More than 64 operations (BulkTooLarge).
    #[error("a bulk of {ops} operations")]
    TooLarge {
        /// The operations.
        ops: usize,
    },
    /// A header byte of no kind (BadOps).
    #[error("operation at byte {at}: kind {kind}")]
    Kind {
        /// The operation's offset.
        at: usize,
        /// Bits 0-6 of its header.
        kind: u8,
    },
    /// The first operation with SAME_KEY (BadOps).
    #[error("the first operation names no key")]
    FirstSameKey,
    /// A stream that ends inside an operation (BadOps).
    #[error("operation at byte {at} cut short")]
    Truncated {
        /// The operation's offset.
        at: usize,
    },
    /// A list longer than a 3-byte length names.
    #[error("a list of {len} bytes")]
    ListLength {
        /// Its length.
        len: usize,
    },
    /// A params word that is no params word of its kind.
    #[error("operation {op}: {source}")]
    Params {
        /// The operation's index.
        op: usize,
        /// Why.
        source: ParamsError,
    },
    /// A list that is no take list.
    #[error("operation {op}: {source}")]
    List {
        /// The operation's index.
        op: usize,
        /// Why.
        source: TakeListError,
    },
}

fn kind_code(op: &MarketOp) -> u8 {
    match op {
        MarketOp::Place { .. } => 0,
        MarketOp::Modify { .. } => 1,
        MarketOp::Cancel { .. } => 2,
        MarketOp::Claim { .. } => 3,
        MarketOp::Take { .. } => 4,
        MarketOp::TakeThenRest { .. } => 5,
        MarketOp::Batch { .. } => 6,
    }
}

/// The stream of `ops`.
pub fn encode_bulk(ops: &[MarketOp]) -> Result<Vec<u8>, BulkError> {
    count(ops.len())?;
    let mut out = Vec::new();
    let mut before: Option<U256> = None;
    for (index, op) in ops.iter().enumerate() {
        let params = |e| BulkError::Params {
            op: index,
            source: e,
        };
        let k = op.k();
        let same = before == Some(k);
        out.push(kind_code(op) | if same { SAME_KEY } else { 0 });
        if !same {
            out.extend_from_slice(&k.to_be_bytes::<32>());
        }
        out.extend_from_slice(&op.params().map_err(params)?.to_be_bytes::<32>());
        if let Some(words) = op.amount_words().map_err(params)? {
            for word in words {
                out.extend_from_slice(&word.to_be_bytes::<32>());
            }
        }
        if let Some(list) = op.list() {
            let bytes = list.encode().map_err(|e| BulkError::List {
                op: index,
                source: e,
            })?;
            if bytes.len() > LIST_MAX {
                return Err(BulkError::ListLength { len: bytes.len() });
            }
            let [_, a, b, c] = u32::try_from(bytes.len()).unwrap_or(u32::MAX).to_be_bytes();
            out.extend_from_slice(&[a, b, c]);
            out.extend_from_slice(&bytes);
        }
        before = Some(k);
    }
    Ok(out)
}

fn count(ops: usize) -> Result<(), BulkError> {
    match ops {
        0 => Err(BulkError::Empty),
        n if n > BULK_MAX => Err(BulkError::TooLarge { ops: n }),
        _ => Ok(()),
    }
}

/// The operations of a stream, every params word and list read strictly.
pub fn decode_bulk(bytes: &[u8]) -> Result<Vec<MarketOp>, BulkError> {
    let mut input = Packed::new(bytes);
    let mut ops = Vec::new();
    let mut before: Option<U256> = None;
    while !input.is_done() {
        let at = input.at();
        let short = BulkError::Truncated { at };
        let index = ops.len();
        let header = input.u8().ok_or(short)?;
        let kind = header & !SAME_KEY;
        if kind > 6 {
            return Err(BulkError::Kind { at, kind });
        }
        let k = if header & SAME_KEY == 0 {
            input.uint(32).ok_or(short)?
        } else {
            before.ok_or(BulkError::FirstSameKey)?
        };
        let p = input.uint(32).ok_or(short)?;
        let params = |e| BulkError::Params {
            op: index,
            source: e,
        };
        let op = match kind {
            0 => MarketOp::Place {
                k,
                p: PlaceParams::decode(p).map_err(params)?,
            },
            1 => MarketOp::Modify {
                k,
                p: ModifyParams::decode(p).map_err(params)?,
            },
            2 => MarketOp::Cancel {
                k,
                p: SettleParams::decode(p).map_err(params)?,
            },
            3 => MarketOp::Claim {
                k,
                p: SettleParams::decode(p).map_err(params)?,
            },
            4 | 5 => {
                let len = input.u24().ok_or(short)?;
                let raw = input
                    .take(usize::try_from(len).unwrap_or(usize::MAX))
                    .ok_or(short)?;
                let list = TakeList::decode(raw).map_err(|e| BulkError::List {
                    op: index,
                    source: e,
                })?;
                if kind == 4 {
                    MarketOp::Take {
                        k,
                        list,
                        p: TakeParams::decode(p).map_err(params)?,
                    }
                } else {
                    MarketOp::TakeThenRest {
                        k,
                        list,
                        p: RestParams::decode(p).map_err(params)?,
                    }
                }
            }
            _ => {
                let words = [input.uint(32).ok_or(short)?, input.uint(32).ok_or(short)?];
                MarketOp::Batch {
                    k,
                    p: BatchParams::decode(p).map_err(params)?,
                    amounts: amounts_of(words).map_err(params)?,
                }
            }
        };
        ops.push(op);
        before = Some(k);
    }
    count(ops.len())?;
    Ok(ops)
}

#[cfg(test)]
mod tests;
