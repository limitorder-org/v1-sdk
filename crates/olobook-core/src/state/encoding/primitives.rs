//! The canonical encoding of the primitive types (STATE.md 8.1): big-endian integers, 32-byte words, 20-byte
//! addresses, length-prefixed big integers and strings, tagged options, counted sequences and maps, and tuples.

use alloy_primitives::{Address, B256, U256};
use num_bigint::BigUint;
use std::collections::{BTreeMap, VecDeque};

use crate::state::encoding::{Decode, Encode, Reader};
use crate::state::error::CanonicalError;

impl Encode for bool {
    fn encode_to(&self, out: &mut Vec<u8>) {
        out.push(u8::from(*self));
    }
}

impl Decode for bool {
    fn decode_from(input: &mut Reader<'_>) -> Result<Self, CanonicalError> {
        let at = input.position();
        match u8::decode_from(input)? {
            0 => Ok(false),
            1 => Ok(true),
            byte => Err(CanonicalError::BadBool { at, byte }),
        }
    }
}

macro_rules! big_endian_integer {
    ($($t:ty),*) => {$(
        impl Encode for $t {
            fn encode_to(&self, out: &mut Vec<u8>) {
                out.extend_from_slice(&self.to_be_bytes());
            }
        }

        impl Decode for $t {
            fn decode_from(input: &mut Reader<'_>) -> Result<Self, CanonicalError> {
                Ok(<$t>::from_be_bytes(input.array()?))
            }
        }
    )*};
}

big_endian_integer!(u8, u16, u32, u64);

impl Encode for U256 {
    fn encode_to(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.to_be_bytes::<32>());
    }
}

impl Decode for U256 {
    fn decode_from(input: &mut Reader<'_>) -> Result<Self, CanonicalError> {
        Ok(U256::from_be_bytes(input.array::<32>()?))
    }
}

impl Encode for B256 {
    fn encode_to(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(self.as_slice());
    }
}

impl Decode for B256 {
    fn decode_from(input: &mut Reader<'_>) -> Result<Self, CanonicalError> {
        Ok(B256::from(input.array::<32>()?))
    }
}

impl Encode for Address {
    fn encode_to(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(self.as_slice());
    }
}

impl Decode for Address {
    fn decode_from(input: &mut Reader<'_>) -> Result<Self, CanonicalError> {
        Ok(Address::from(input.array::<20>()?))
    }
}

/// `u32` byte length, then the big-endian bytes without leading zeros; 0 is length 0.
impl Encode for BigUint {
    fn encode_to(&self, out: &mut Vec<u8>) {
        if *self == BigUint::ZERO {
            0u32.encode_to(out);
            return;
        }
        let bytes = self.to_bytes_be();
        count(bytes.len(), out);
        out.extend_from_slice(&bytes);
    }
}

impl Decode for BigUint {
    fn decode_from(input: &mut Reader<'_>) -> Result<Self, CanonicalError> {
        let at = input.position();
        let len = usize::try_from(u32::decode_from(input)?)
            .map_err(|_| CanonicalError::LengthTooLarge { at })?;
        let bytes = input.take(len)?;
        if bytes.first() == Some(&0) {
            return Err(CanonicalError::NonMinimalBigUint { at });
        }
        Ok(BigUint::from_bytes_be(bytes))
    }
}

/// `u8` 0 for none, or 1 then the value.
impl<T: Encode> Encode for Option<T> {
    fn encode_to(&self, out: &mut Vec<u8>) {
        match self {
            None => out.push(0),
            Some(value) => {
                out.push(1);
                value.encode_to(out);
            }
        }
    }
}

impl<T: Decode> Decode for Option<T> {
    fn decode_from(input: &mut Reader<'_>) -> Result<Self, CanonicalError> {
        let at = input.position();
        match u8::decode_from(input)? {
            0 => Ok(None),
            1 => Ok(Some(T::decode_from(input)?)),
            tag => Err(CanonicalError::BadOptionTag { at, tag }),
        }
    }
}

macro_rules! tuple {
    ($($name:ident $field:tt),+) => {
        /// Each element in order, nothing before or between them.
        impl<$($name: Encode),+> Encode for ($($name,)+) {
            fn encode_to(&self, out: &mut Vec<u8>) {
                $(self.$field.encode_to(out);)+
            }
        }

        impl<$($name: Decode),+> Decode for ($($name,)+) {
            fn decode_from(input: &mut Reader<'_>) -> Result<Self, CanonicalError> {
                Ok(($($name::decode_from(input)?,)+))
            }
        }
    };
}

/// The unit: 0 bytes, the key of an entity with none (STATE.md 6.2, 9.1).
impl Encode for () {
    fn encode_to(&self, _: &mut Vec<u8>) {}
}

impl Decode for () {
    fn decode_from(_: &mut Reader<'_>) -> Result<Self, CanonicalError> {
        Ok(())
    }
}

tuple!(A 0, B 1);
tuple!(A 0, B 1, C 2);
tuple!(A 0, B 1, C 2, D 3);
tuple!(A 0, B 1, C 2, D 3, E 4);
tuple!(A 0, B 1, C 2, D 3, E 4, F 5);
tuple!(A 0, B 1, C 2, D 3, E 4, F 5, G 6);

/// A count or a byte length as `u32`. A state holds nothing near 2^32 elements; a larger one saturates rather than
/// wraps, and its encoding then fails to decode.
pub(crate) fn count(len: usize, out: &mut Vec<u8>) {
    u32::try_from(len).unwrap_or(u32::MAX).encode_to(out);
}

/// Reads a `u32` count or byte length.
pub(crate) fn read_count(input: &mut Reader<'_>) -> Result<usize, CanonicalError> {
    let at = input.position();
    usize::try_from(u32::decode_from(input)?).map_err(|_| CanonicalError::LengthTooLarge { at })
}

/// `u32` byte length, then UTF-8.
impl Encode for String {
    fn encode_to(&self, out: &mut Vec<u8>) {
        count(self.len(), out);
        out.extend_from_slice(self.as_bytes());
    }
}

impl Decode for String {
    fn decode_from(input: &mut Reader<'_>) -> Result<Self, CanonicalError> {
        let at = input.position();
        let len = read_count(input)?;
        let bytes = input.take(len)?;
        String::from_utf8(bytes.to_vec()).map_err(|_| CanonicalError::InvalidUtf8 { at })
    }
}

/// `u32` count, then each element.
impl<T: Encode> Encode for [T] {
    fn encode_to(&self, out: &mut Vec<u8>) {
        count(self.len(), out);
        for value in self {
            value.encode_to(out);
        }
    }
}

impl<T: Encode> Encode for Vec<T> {
    fn encode_to(&self, out: &mut Vec<u8>) {
        self.as_slice().encode_to(out);
    }
}

impl<T: Decode> Decode for Vec<T> {
    fn decode_from(input: &mut Reader<'_>) -> Result<Self, CanonicalError> {
        let len = read_count(input)?;
        // The capacity grows with what is read, never from the count, which the bytes might not back.
        let mut values = Vec::new();
        for _ in 0..len {
            values.push(T::decode_from(input)?);
        }
        Ok(values)
    }
}

impl<T: Encode> Encode for VecDeque<T> {
    fn encode_to(&self, out: &mut Vec<u8>) {
        count(self.len(), out);
        for value in self {
            value.encode_to(out);
        }
    }
}

impl<T: Decode> Decode for VecDeque<T> {
    fn decode_from(input: &mut Reader<'_>) -> Result<Self, CanonicalError> {
        Vec::decode_from(input).map(VecDeque::from)
    }
}

/// An array: `u32` count, then each element; a count other than its length is refused (STATE.md 8.1).
impl<T: Encode, const N: usize> Encode for [T; N] {
    fn encode_to(&self, out: &mut Vec<u8>) {
        self.as_slice().encode_to(out);
    }
}

impl<T: Decode, const N: usize> Decode for [T; N] {
    fn decode_from(input: &mut Reader<'_>) -> Result<Self, CanonicalError> {
        let at = input.position();
        let values = Vec::<T>::decode_from(input)?;
        let found = values.len();
        <[T; N]>::try_from(values).map_err(|_| CanonicalError::ArrayLength {
            at,
            expected: N,
            found,
        })
    }
}

/// `u32` count, then each `(key, value)` in ascending key order; keys that do not strictly ascend are refused.
impl<K: Encode, V: Encode> Encode for BTreeMap<K, V> {
    fn encode_to(&self, out: &mut Vec<u8>) {
        count(self.len(), out);
        for (key, value) in self {
            key.encode_to(out);
            value.encode_to(out);
        }
    }
}

impl<K: Decode + Ord, V: Decode> Decode for BTreeMap<K, V> {
    fn decode_from(input: &mut Reader<'_>) -> Result<Self, CanonicalError> {
        let len = read_count(input)?;
        let mut map = BTreeMap::new();
        for _ in 0..len {
            let at = input.position();
            let key = K::decode_from(input)?;
            if map.last_key_value().is_some_and(|(last, _)| *last >= key) {
                return Err(CanonicalError::KeysNotAscending { at });
            }
            let value = V::decode_from(input)?;
            map.insert(key, value);
        }
        Ok(map)
    }
}
