//! The `Ops` stream (EVENTS.md 3.1.3; OLO_INDEXING 3.2): `nM u8 | nM × word u256 | op*`. Header words are kept as
//! logged: which market version each names (a K its market's current one at the op, a C its own) is the state's to
//! resolve, op by op. TAKE ops (0x07, v1-core 8ae05c4; EVENTS.md 3.1.3, and OLO_INDEXING 3.2)
//! lead the stream, a TAKE after any other op being a decode error; their lists are kept as logged, neither parsed nor
//! matched against the `Take` and `Placed` each TAKE logged before the stream's `Ops`.

use alloy_primitives::U256;
use thiserror::Error;

use crate::protocol::error::OpsError;
use crate::protocol::ids::{Pos, Tick, TokenId};
use crate::protocol::packed::Packed;

/// A parsed stream: its header words and its ops, in order (an op's index is its `sub_index`, EVENTS.md 1.2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpsStream {
    /// The market words, K or C, as logged.
    pub header: Vec<U256>,
    /// The ops.
    pub ops: Vec<Op>,
}

/// One op of the stream; `word` is the index of the header word it names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op {
    /// 0x01 `c u8 | tick u32 | side u8 | amount u112 | pos u32`: an order rested at `pos` (where it landed).
    Place {
        /// The header word.
        word: u8,
        /// The tick.
        tick: Tick,
        /// Side byte bit 0.
        is_bid: bool,
        /// The amount as given; the order stores `toUnits` of it.
        amount: U256,
        /// The position it landed in.
        pos: Pos,
        /// Side byte bits 4-7: how many positions after `pos` the book tries when it is busy (OLO_INDEXING 3.2). The
        /// reducer does not read them: a logged PLACE's pos is where it landed.
        probes: u8,
    },
    /// 0x02 `c u8 | pos u32`.
    Cancel {
        /// The header word.
        word: u8,
        /// The position.
        pos: Pos,
    },
    /// 0x03 `c u8 | pos u32`.
    Claim {
        /// The header word.
        word: u8,
        /// The position.
        pos: Pos,
    },
    /// 0x04 `c u8 | pos u32 | newTick u32 | newAmount u112`.
    Modify {
        /// The header word.
        word: u8,
        /// The position.
        pos: Pos,
        /// The new tick.
        new_tick: Tick,
        /// The new amount as given; the order stores `toUnits` of it.
        new_amount: U256,
    },
    /// 0x05 `tokenId u32 | amount u128`.
    Deposit {
        /// The token.
        token_id: TokenId,
        /// The amount.
        amount: U256,
    },
    /// 0x06 `tokenId u32 | amount u128`.
    Withdraw {
        /// The token.
        token_id: TokenId,
        /// The amount.
        amount: U256,
    },
    /// 0x07 `c u8 | flags u8 | amount u112 | maxLeft u80 | len u16 | list`: a `take` over `list`, or with REST a
    /// `takeThenRest`. It logs its own `Take` (when it filled) and a REST its `Placed` (when it rested), before the
    /// stream's `Ops` (OLO_INDEXING 3.2, 4.3).
    Take(TakeOp),
}

/// A TAKE op (OLO_INDEXING 3.2): its fields as logged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TakeOp {
    /// The header word: the version its fills are in (a K the market's current one).
    pub word: u8,
    /// Flags bit 0.
    pub buy_base: bool,
    /// The amount, u112.
    pub amount: U256,
    /// A take, or with REST a takeThenRest.
    pub mode: TakeOpMode,
    /// The take list (OLO_INDEXING 3.1), as logged and not parsed.
    pub list: Vec<u8>,
}

/// What a TAKE op's flags and its maxLeft bytes say beyond its side (OLO_INDEXING 3.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TakeOpMode {
    /// No REST: flags 0x02 quote mode and 0x80 fill-or-kill, with maxLeft (u80) its tolerance.
    Take {
        /// Flags 0x02.
        quote_mode: bool,
        /// Flags 0x80.
        fill_or_kill: bool,
        /// maxLeft, u80, as logged.
        max_left: U256,
    },
    /// REST (flags 0x04): `takeThenRest`, its probes at flag bits 4-6 and, in maxLeft's ten bytes, the limit tick (op
    /// bytes 17-20) and the rest's position (21-24); the last two (25-26) are not read by the book and are kept as
    /// logged.
    Rest {
        /// Flag bits 4-6.
        probes: u8,
        /// The limit tick.
        limit: Tick,
        /// The rest's position.
        rest_pos: Pos,
        /// Op bytes 25-26.
        unread: u16,
    },
}

/// Flags 0x04: REST.
const TAKE_REST: u8 = 0x04;

/// The flag bits a TAKE op without REST may set: buyBase, quote mode, fill-or-kill (OLO_INDEXING 3.2).
const TAKE_FLAGS: u8 = 0x01 | 0x02 | 0x80;

/// The flag bits a TAKE op with REST may set: buyBase, REST, the probes.
const REST_FLAGS: u8 = 0x01 | TAKE_REST | 0x70;

/// Parses a stream (EVENTS.md 3.1.3). Errors: a header past the data, a code of 0 or above 7, an op cut short
/// (trailing bytes that are not a whole op, a TAKE's list running past the stream), `c ≥ nM`, a side byte with bits
/// 1-3 set (bits 4-7, the probes, are kept and change nothing the reducer does), a TAKE after any other op, a TAKE's
/// flags outside its set (OLO_INDEXING 3.2).
pub fn parse_ops(bytes: &[u8]) -> Result<OpsStream, OpsError> {
    let mut input = Packed::new(bytes);
    let words = input.u8().ok_or(OpsError::HeaderPastEnd { words: 0 })?;
    let mut header = Vec::with_capacity(usize::from(words));
    for _ in 0..words {
        header.push(input.uint(32).ok_or(OpsError::HeaderPastEnd { words })?);
    }
    let mut ops = Vec::new();
    let mut leading = true;
    while !input.is_done() {
        let op = op(&mut input, words, leading)?;
        leading &= matches!(op, Op::Take(_));
        ops.push(op);
    }
    Ok(OpsStream { header, ops })
}

/// The next op: its code, then its fields; a stream that ends inside it is cut short. `leading`: every op before it
/// is a TAKE, as a TAKE's must be.
fn op(input: &mut Packed<'_>, words: u8, leading: bool) -> Result<Op, OpsError> {
    let at = input.at();
    let code = input.u8().ok_or(OpsError::Truncated { at, code: 0 })?;
    let short = OpsError::Truncated { at, code };
    let word = |c: u8| {
        if c < words {
            Ok(c)
        } else {
            Err(OpsError::WordIndex { at, c, words })
        }
    };
    match code {
        1 => {
            let c = input.u8().ok_or(short)?;
            let tick = Tick(input.u32().ok_or(short)?);
            let side = input.u8().ok_or(short)?;
            let amount = input.uint(14).ok_or(short)?;
            let pos = Pos(input.u32().ok_or(short)?);
            if side & 0x0e != 0 {
                return Err(OpsError::SideBits { at, side });
            }
            Ok(Op::Place {
                word: word(c)?,
                tick,
                is_bid: side & 1 == 1,
                amount,
                pos,
                probes: side >> 4,
            })
        }
        2 | 3 => {
            let c = input.u8().ok_or(short)?;
            let pos = Pos(input.u32().ok_or(short)?);
            let word = word(c)?;
            Ok(if code == 2 {
                Op::Cancel { word, pos }
            } else {
                Op::Claim { word, pos }
            })
        }
        4 => {
            let c = input.u8().ok_or(short)?;
            let pos = Pos(input.u32().ok_or(short)?);
            let new_tick = Tick(input.u32().ok_or(short)?);
            let new_amount = input.uint(14).ok_or(short)?;
            Ok(Op::Modify {
                word: word(c)?,
                pos,
                new_tick,
                new_amount,
            })
        }
        5 | 6 => {
            let token_id = TokenId(input.u32().ok_or(short)?);
            let amount = input.uint(16).ok_or(short)?;
            Ok(if code == 5 {
                Op::Deposit { token_id, amount }
            } else {
                Op::Withdraw { token_id, amount }
            })
        }
        7 if leading => take_op(input, at, words),
        7 => Err(OpsError::TakeAfterOp { at }),
        _ => Err(OpsError::UnknownCode { at, code }),
    }
}

/// A TAKE op's fields after its code at `at`; its list past the stream cuts it short.
fn take_op(input: &mut Packed<'_>, at: usize, words: u8) -> Result<Op, OpsError> {
    let short = OpsError::Truncated { at, code: 7 };
    let c = input.u8().ok_or(short)?;
    let flags = input.u8().ok_or(short)?;
    let amount = input.uint(14).ok_or(short)?;
    let left = input.take(10).ok_or(short)?;
    let len = input.u16().ok_or(short)?;
    let list = input.take(usize::from(len)).ok_or(short)?.to_vec();
    if c >= words {
        return Err(OpsError::WordIndex { at, c, words });
    }
    let mode = take_mode(flags, left).ok_or(OpsError::TakeFlags { at, flags })?;
    Ok(Op::Take(TakeOp {
        word: c,
        buy_base: flags & 1 == 1,
        amount,
        mode,
        list,
    }))
}

/// A TAKE op's mode from its flags and its ten maxLeft bytes; none for flags outside the set of its kind (no REST:
/// buyBase, quote mode, fill-or-kill; REST: buyBase, REST, the probes).
fn take_mode(flags: u8, left: &[u8]) -> Option<TakeOpMode> {
    let mut left = Packed::new(left);
    if flags & TAKE_REST == 0 {
        (flags & !TAKE_FLAGS == 0).then_some(())?;
        Some(TakeOpMode::Take {
            quote_mode: flags & 0x02 != 0,
            fill_or_kill: flags & 0x80 != 0,
            max_left: left.uint(10)?,
        })
    } else {
        (flags & !REST_FLAGS == 0).then_some(())?;
        Some(TakeOpMode::Rest {
            probes: (flags >> 4) & 0x07,
            limit: Tick(left.u32()?),
            rest_pos: Pos(left.u32()?),
            unread: left.u16()?,
        })
    }
}

/// A stream the encoder cannot write.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum OpsEncodeError {
    /// More than 255 header words.
    #[error("{words} header words")]
    Header {
        /// The words given.
        words: usize,
    },
    /// An op naming a word past the header.
    #[error("op {op} names word {c} of {words}")]
    WordIndex {
        /// The op's index.
        op: usize,
        /// The word it names.
        c: u8,
        /// The header's words.
        words: usize,
    },
    /// An amount past its width (112 bits for PLACE, MODIFY and TAKE, 128 for DEPOSIT and WITHDRAW), a TAKE's maxLeft
    /// past 80 bits or list past 65,535 bytes, a PLACE's probes above 15 or a TAKE's above 7.
    #[error("op {op}: {field} does not fit")]
    Width {
        /// The op's index.
        op: usize,
        /// The field.
        field: &'static str,
    },
    /// A TAKE after an op that is not one: the book refuses it (BadOp, OLO_INDEXING 3.2).
    #[error("op {op}: a TAKE after another op")]
    TakeAfterOp {
        /// The op's index.
        op: usize,
    },
}

impl OpsStream {
    /// The stream's bytes (OLO_INDEXING 3.2): `nM u8 | nM × word | ops`; a PLACE's side byte is `isBid | probes << 4`.
    pub fn encode(&self) -> Result<Vec<u8>, OpsEncodeError> {
        let words = self.header.len();
        let n = u8::try_from(words).map_err(|_| OpsEncodeError::Header { words })?;
        let mut out = vec![n];
        for word in &self.header {
            out.extend_from_slice(&word.to_be_bytes::<32>());
        }
        let mut leading = true;
        for (index, op) in self.ops.iter().enumerate() {
            let take = matches!(op, Op::Take(_));
            if take && !leading {
                return Err(OpsEncodeError::TakeAfterOp { op: index });
            }
            leading &= take;
            encode_op(&mut out, index, op, words)?;
        }
        Ok(out)
    }
}

/// The low `n` bytes of `value`, refused when it is wider.
fn be(value: U256, n: usize, op: usize, field: &'static str) -> Result<Vec<u8>, OpsEncodeError> {
    let bytes = value.to_be_bytes::<32>();
    let cut = 32usize.saturating_sub(n);
    match (bytes.get(..cut), bytes.get(cut..)) {
        (Some(high), Some(low)) if high.iter().all(|b| *b == 0) => Ok(low.to_vec()),
        _ => Err(OpsEncodeError::Width { op, field }),
    }
}

fn encode_op(out: &mut Vec<u8>, index: usize, op: &Op, words: usize) -> Result<(), OpsEncodeError> {
    let word = |c: u8| {
        if usize::from(c) < words {
            Ok(c)
        } else {
            Err(OpsEncodeError::WordIndex {
                op: index,
                c,
                words,
            })
        }
    };
    match *op {
        Op::Place {
            word: c,
            tick,
            is_bid,
            amount,
            pos,
            probes,
        } => {
            if probes > 15 {
                return Err(OpsEncodeError::Width {
                    op: index,
                    field: "probes",
                });
            }
            out.extend_from_slice(&[1, word(c)?]);
            out.extend_from_slice(&tick.0.to_be_bytes());
            // probes ≤ 15: the shift keeps every bit in the byte.
            out.push(u8::from(is_bid) | probes.wrapping_shl(4));
            out.extend_from_slice(&be(amount, 14, index, "amount")?);
            out.extend_from_slice(&pos.0.to_be_bytes());
        }
        Op::Cancel { word: c, pos } | Op::Claim { word: c, pos } => {
            let code = if matches!(op, Op::Cancel { .. }) {
                2
            } else {
                3
            };
            out.extend_from_slice(&[code, word(c)?]);
            out.extend_from_slice(&pos.0.to_be_bytes());
        }
        Op::Modify {
            word: c,
            pos,
            new_tick,
            new_amount,
        } => {
            out.extend_from_slice(&[4, word(c)?]);
            out.extend_from_slice(&pos.0.to_be_bytes());
            out.extend_from_slice(&new_tick.0.to_be_bytes());
            out.extend_from_slice(&be(new_amount, 14, index, "newAmount")?);
        }
        Op::Deposit { token_id, amount } | Op::Withdraw { token_id, amount } => {
            out.push(if matches!(op, Op::Deposit { .. }) {
                5
            } else {
                6
            });
            out.extend_from_slice(&token_id.0.to_be_bytes());
            out.extend_from_slice(&be(amount, 16, index, "amount")?);
        }
        Op::Take(ref take) => {
            let c = word(take.word)?;
            encode_take(out, index, c, take)?;
        }
    }
    Ok(())
}

/// A TAKE op's bytes (OLO_INDEXING 3.2), its header word `c` already checked: `7 | c | flags | amount u112 | maxLeft
/// u80 (with REST: limit u32 | restPos u32 | the two unread bytes) | len u16 | list`.
fn encode_take(
    out: &mut Vec<u8>,
    index: usize,
    c: u8,
    take: &TakeOp,
) -> Result<(), OpsEncodeError> {
    let width = |field| OpsEncodeError::Width { op: index, field };
    let len = u16::try_from(take.list.len()).map_err(|_| width("list"))?;
    let side = u8::from(take.buy_base);
    let (flags, left) = match take.mode {
        TakeOpMode::Take {
            quote_mode,
            fill_or_kill,
            max_left,
        } => (
            side | u8::from(quote_mode) << 1 | u8::from(fill_or_kill) << 7,
            be(max_left, 10, index, "maxLeft")?,
        ),
        TakeOpMode::Rest {
            probes,
            limit,
            rest_pos,
            unread,
        } => {
            if probes > 7 {
                return Err(width("probes"));
            }
            let left = [
                &limit.0.to_be_bytes()[..],
                &rest_pos.0.to_be_bytes(),
                &unread.to_be_bytes(),
            ]
            .concat();
            // probes ≤ 7: the shift keeps every bit in the byte.
            (side | TAKE_REST | probes.wrapping_shl(4), left)
        }
    };
    out.extend_from_slice(&[7, c, flags]);
    out.extend_from_slice(&be(take.amount, 14, index, "amount")?);
    out.extend_from_slice(&left);
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(&take.list);
    Ok(())
}

#[cfg(test)]
mod tests;
