//! The canonical encoding (STATE.md 8.1): every value has exactly one encoding, and the decoder refuses bytes that
//! are not the encoding of a value (trailing bytes, a `bool` or `Option` tag other than 0 or 1, a `BigUint` with a
//! leading zero byte, an enum code that names nothing).

#[cfg(test)]
mod container_tests;

/// A struct as its fields, in the order STATE.md 2 declares them (STATE.md 8.1). The list below each type is that
/// order.
macro_rules! fields {
    ($name:ident { $($field:ident),+ $(,)? }) => {
        impl $crate::state::encoding::Encode for $name {
            fn encode_to(&self, out: &mut Vec<u8>) {
                $($crate::state::encoding::Encode::encode_to(&self.$field, out);)+
            }
        }

        impl $crate::state::encoding::Decode for $name {
            fn decode_from(
                input: &mut $crate::state::encoding::Reader<'_>,
            ) -> Result<Self, $crate::state::error::CanonicalError> {
                Ok(Self { $($field: $crate::state::encoding::Decode::decode_from(input)?,)+ })
            }
        }
    };
}

pub(crate) use fields;

mod primitives;
pub(crate) use primitives::{count, read_count};
mod records;
#[cfg(test)]
mod tests;

use crate::state::error::CanonicalError;

/// A value with a canonical encoding.
pub trait Encode {
    /// Appends the value's encoding to `out`.
    fn encode_to(&self, out: &mut Vec<u8>);
}

/// A value decoded from its canonical encoding.
pub trait Decode: Sized {
    /// Reads one value, refusing anything that is not its encoding.
    fn decode_from(input: &mut Reader<'_>) -> Result<Self, CanonicalError>;
}

/// The canonical encoding of `value`.
pub fn encode<T: Encode + ?Sized>(value: &T) -> Vec<u8> {
    let mut out = Vec::new();
    value.encode_to(&mut out);
    out
}

/// The value `bytes` encode. Bytes left over are an error.
pub fn decode<T: Decode>(bytes: &[u8]) -> Result<T, CanonicalError> {
    let mut input = Reader::new(bytes);
    let value = T::decode_from(&mut input)?;
    if input.at < bytes.len() {
        return Err(CanonicalError::TrailingBytes { at: input.at });
    }
    Ok(value)
}

/// A cursor over the bytes being decoded.
#[derive(Debug)]
pub struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    /// A reader at the start of `bytes`.
    pub fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }

    /// The offset of the next byte.
    pub fn position(&self) -> usize {
        self.at
    }

    /// The next `n` bytes.
    pub fn take(&mut self, n: usize) -> Result<&'a [u8], CanonicalError> {
        let end = self
            .at
            .checked_add(n)
            .ok_or(CanonicalError::LengthTooLarge { at: self.at })?;
        let bytes = self
            .bytes
            .get(self.at..end)
            .ok_or(CanonicalError::UnexpectedEnd { at: self.at })?;
        self.at = end;
        Ok(bytes)
    }

    /// The next `N` bytes as an array.
    pub fn array<const N: usize>(&mut self) -> Result<[u8; N], CanonicalError> {
        let at = self.at;
        <[u8; N]>::try_from(self.take(N)?).map_err(|_| CanonicalError::UnexpectedEnd { at })
    }
}
