//! The ABI's head-and-tail encoding of the entries' argument lists (OLO_INDEXING 3; OLO_ROUTER Interface; IBROKER):
//! every argument a static word (a `uint256`, an `address`, a `uint8`, each element of a `uint256[2]` and each field
//! of the router's static `Permit` tuple) or a `bytes` value, whose head word is the offset of its length word in the
//! tail, followed by the bytes padded with zeros to a whole word. A call's data is read strictly: it must be exactly
//! the canonical encoding of the arguments it is read as.

use alloy_primitives::U256;

/// An ABI word's bytes.
const WORD: usize = 32;

/// One argument.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Arg {
    /// A static word.
    Word(U256),
    /// A `bytes` value.
    Bytes(Vec<u8>),
}

/// An argument's kind, as a signature lists it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Word,
    Bytes,
}

/// The canonical encoding of `args` after `selector`.
pub(crate) fn encode(selector: [u8; 4], args: &[Arg]) -> Vec<u8> {
    // Sizes of data held in memory: a handful of arguments and byte strings far below usize::MAX, so no sum or
    // product below saturates.
    let head_bytes = args.len().saturating_mul(WORD);
    let mut head = Vec::with_capacity(head_bytes.saturating_add(4));
    head.extend_from_slice(&selector);
    let mut tail = Vec::new();
    for arg in args {
        match arg {
            Arg::Word(word) => head.extend_from_slice(&word.to_be_bytes::<32>()),
            Arg::Bytes(bytes) => {
                // In-memory sizes, far below usize::MAX: neither saturates.
                let offset = head_bytes.saturating_add(tail.len());
                head.extend_from_slice(&U256::from(offset).to_be_bytes::<32>());
                tail.extend_from_slice(&U256::from(bytes.len()).to_be_bytes::<32>());
                tail.extend_from_slice(bytes);
                let pad = bytes
                    .len()
                    .next_multiple_of(WORD)
                    .saturating_sub(bytes.len());
                // Below 32 bytes of padding on an in-memory length: no saturation.
                tail.resize(tail.len().saturating_add(pad), 0);
            }
        }
    }
    head.extend_from_slice(&tail);
    head
}

fn word_at(data: &[u8], at: usize) -> Option<U256> {
    data.get(at..at.checked_add(WORD)?).map(U256::from_be_slice)
}

/// The arguments of `data` (the selector stripped) read as `kinds`, or `None` when `data` is not their canonical
/// encoding: a short head, an offset or a length past the data, nonzero padding, trailing bytes.
pub(crate) fn decode(selector: [u8; 4], data: &[u8], kinds: &[Kind]) -> Option<Vec<Arg>> {
    let body = data.strip_prefix(&selector)?;
    let mut args = Vec::with_capacity(kinds.len());
    for (index, kind) in kinds.iter().enumerate() {
        let word = word_at(body, index.checked_mul(WORD)?)?;
        args.push(match kind {
            Kind::Word => Arg::Word(word),
            Kind::Bytes => {
                let offset = usize::try_from(word).ok()?;
                let len = usize::try_from(word_at(body, offset)?).ok()?;
                let start = offset.checked_add(WORD)?;
                Arg::Bytes(body.get(start..start.checked_add(len)?)?.to_vec())
            }
        });
    }
    (encode(selector, &args) == data).then_some(args)
}
