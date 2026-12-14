//! Identities: market and token ids, ticks, positions, versions, and the ordinal of a log part (EVENTS.md 1.2;
//! STATE.md 2; OLO_INDEXING 1.1, 1.3, 1.4). Each is a `#[repr(transparent)]` newtype with exactly the encoding of
//! the integer STATE.md 2 gives it (STATE.md 2, 8.1).

use alloy_primitives::U256;
use core::fmt;

macro_rules! id_newtype {
    ($(#[$doc:meta])* $name:ident($inner:ty)) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
        #[repr(transparent)]
        pub struct $name(pub $inner);

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                fmt::Display::fmt(&self.0, f)
            }
        }
    };
}

id_newtype!(
    /// A market's id: 1, 2, ... in listing order (OLO_INDEXING 1.1).
    MarketId(u32)
);
id_newtype!(
    /// A token's registry id: the n-th distinct token the listings named is id n (OLO_INDEXING 1.3).
    TokenId(u32)
);
id_newtype!(
    /// A tick of the price grid, `d × 900,000 + j` (OLO_INDEXING notation, 1.2).
    Tick(u32)
);
id_newtype!(
    /// A pool position of one version of a market (OLO_INDEXING 1.4).
    Pos(u32)
);
id_newtype!(
    /// A version of a market: 1 at the listing, one more at each fee or share change (OLO_INDEXING 1.1).
    VersionNo(u16)
);
id_newtype!(
    /// A batch slot of a maker in one version of a market (OLO_INDEXING 1.5).
    Slot(u16)
);

/// The market and version a market key names: `marketId << 16 | version`, 48 bits (OLO_INDEXING 1.1). `None` for a
/// value wider than 48 bits, which names nothing.
pub fn split_market_key(key: U256) -> Option<(MarketId, VersionNo)> {
    let key = u64::try_from(key)
        .ok()
        .filter(|key| key.checked_shr(48) == Some(0))?;
    let market = u32::try_from(key.checked_shr(16)?).ok()?;
    let version = u16::try_from(key & 0xffff).ok()?;
    Some((MarketId(market), VersionNo(version)))
}

/// The position of a part of a log (EVENTS.md 1.2): its block, the log's index in the block, and the part's index
/// in the log (a Take's fill record, an Ops op, a BatchUpdated sub-order; 0 for any other log).
///
/// The derived order is `(block, log_index, sub_index)`, the order of the number
/// `block × 2^40 + log_index × 2^16 + sub_index` that EVENTS.md 1.2 calls the ordinal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Ordinal {
    /// The block number.
    pub block: u64,
    /// The log's index in its block, as the RPC returns it.
    pub log_index: u32,
    /// The part's index in its log.
    pub sub_index: u32,
}

impl fmt::Display for Ordinal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}:{}", self.block, self.log_index, self.sub_index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Spec: OI 1.1 (the market key is `marketId << 16 | version`: version 3 of market 1 is 65,539)
    #[test]
    fn market_keys_split_into_market_and_version() {
        assert_eq!(
            split_market_key(U256::from(65_539u32)),
            Some((MarketId(1), VersionNo(3)))
        );
        let widest = U256::from((1u64 << 48) - 1);
        assert_eq!(
            split_market_key(widest),
            Some((MarketId(u32::MAX), VersionNo(u16::MAX)))
        );
        assert_eq!(split_market_key(U256::from(1u64 << 48)), None);
        assert_eq!(split_market_key(U256::MAX), None);
    }
}
