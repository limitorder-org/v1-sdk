//! Big-endian packed fields (EVENTS.md 1.1: a layout `a u32 | b u8` is big-endian and packed), as the Ops stream
//! (EVENTS.md 3.1.3) and a Take's fills (EVENTS.md 3.1.4) hold them. Every read past the end is `None`.

use alloy_primitives::{Address, U256};

/// A cursor over packed bytes.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Packed<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Packed<'a> {
    pub(crate) fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }

    /// The offset of the next byte.
    pub(crate) fn at(&self) -> usize {
        self.at
    }

    /// The bytes left.
    pub(crate) fn remaining(&self) -> usize {
        self.bytes.get(self.at..).map_or(0, <[u8]>::len)
    }

    pub(crate) fn is_done(&self) -> bool {
        self.remaining() == 0
    }

    /// The next `n` bytes.
    pub(crate) fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(n)?;
        let bytes = self.bytes.get(self.at..end)?;
        self.at = end;
        Some(bytes)
    }

    /// An unsigned integer of `n ≤ 32` bytes.
    pub(crate) fn uint(&mut self, n: usize) -> Option<U256> {
        if n > 32 {
            return None;
        }
        self.take(n).map(U256::from_be_slice)
    }

    pub(crate) fn u8(&mut self) -> Option<u8> {
        self.take(1)?.first().copied()
    }

    pub(crate) fn u16(&mut self) -> Option<u16> {
        self.take(2)?.try_into().ok().map(u16::from_be_bytes)
    }

    /// A 3-byte unsigned integer.
    pub(crate) fn u24(&mut self) -> Option<u32> {
        let [a, b, c] = <[u8; 3]>::try_from(self.take(3)?).ok()?;
        Some(u32::from_be_bytes([0, a, b, c]))
    }

    pub(crate) fn u32(&mut self) -> Option<u32> {
        self.take(4)?.try_into().ok().map(u32::from_be_bytes)
    }

    pub(crate) fn address(&mut self) -> Option<Address> {
        Address::try_from(self.take(20)?).ok()
    }
}
