//! Bytes written by hand, as STATE.md 8.1 lays each type out: integers big-endian at their width, `U256` and `B256` as
//! 32 bytes, an address as 20, `bool` and an `Option`'s tag as one byte, a count or a length as `u32`. The golden
//! tests build their expected encodings with this and never with the encoder they check.

use alloy_primitives::{Address, B256, U256, keccak256};

/// Bytes being written.
#[derive(Clone, Debug, Default)]
pub(super) struct Bytes(pub(super) Vec<u8>);

impl Bytes {
    pub(super) fn new() -> Self {
        Self::default()
    }
    pub(super) fn u8(mut self, v: u8) -> Self {
        self.0.push(v);
        self
    }
    pub(super) fn u16(mut self, v: u16) -> Self {
        self.0.extend(v.to_be_bytes());
        self
    }
    pub(super) fn u32(mut self, v: u32) -> Self {
        self.0.extend(v.to_be_bytes());
        self
    }
    pub(super) fn u64(mut self, v: u64) -> Self {
        self.0.extend(v.to_be_bytes());
        self
    }
    /// A `U256` of value `v`.
    pub(super) fn word(mut self, v: u128) -> Self {
        self.0.extend([0u8; 16]);
        self.0.extend(v.to_be_bytes());
        self
    }
    pub(super) fn b256(mut self, v: B256) -> Self {
        self.0.extend(v.as_slice());
        self
    }
    pub(super) fn addr(mut self, v: Address) -> Self {
        self.0.extend(v.as_slice());
        self
    }
    pub(super) fn bool(self, v: bool) -> Self {
        self.u8(u8::from(v))
    }
    /// `Option` none.
    pub(super) fn none(self) -> Self {
        self.u8(0)
    }
    /// `Option` some: its tag, the value written next.
    pub(super) fn some(self) -> Self {
        self.u8(1)
    }
    /// A `Vec`'s, a map's or an array's count.
    pub(super) fn count(self, n: u32) -> Self {
        self.u32(n)
    }
    /// An `Ordinal`: `u64, u32, u32`.
    pub(super) fn ordinal(self, block: u64, log_index: u32, sub_index: u32) -> Self {
        self.u64(block).u32(log_index).u32(sub_index)
    }
    /// Raw bytes, as they are.
    pub(super) fn raw(mut self, v: &[u8]) -> Self {
        self.0.extend(v);
        self
    }
    /// `bytes`: the length, then the bytes (an undo record's keys and rows).
    pub(super) fn bytes(self, v: &[u8]) -> Self {
        self.u32(u32::try_from(v.len()).unwrap()).raw(v)
    }
    pub(super) fn done(self) -> Vec<u8> {
        self.0
    }
}

/// A term of STATE.md 9.1: `keccak256(tag | key | value)` read as a big-endian integer.
pub(super) fn term(tag: u8, key: &[u8], value: &[u8]) -> U256 {
    let bytes = [&[tag][..], key, value].concat();
    U256::from_be_bytes(keccak256(bytes).0)
}
