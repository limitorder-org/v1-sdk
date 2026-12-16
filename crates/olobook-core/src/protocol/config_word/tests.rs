//! Tests of the config word against OLO_INDEXING 1.1's examples.

use alloy_primitives::{U256, uint};

use super::*;

/// OLO_INDEXING 1.1: market 1 tBTC/tUSDC, ids 1 and 2, 200 ppm, spacing 1, minQuote 1e6, share 0, and its versions.
const V1: U256 = uint!(0x000000010001000c8000000000000000000000003d0900010000000200000001_U256);
const K1: U256 = uint!(0x00000001000000000000000000000000000000003d0900010000000200000001_U256);
const V2: U256 = uint!(0x000000010002004b0000000000000000000000003d0900010000000200000001_U256);
const V3: U256 = uint!(0x000000010003004b04e2000000000000000000003d0900010000000200000001_U256);
/// Ids 2^32 - 2 and 2^32 - 1 at 77 ppm, 5 significant figures, minQuote 123,456,789, share 0, market 2 version 1.
const HIGH: U256 = uint!(0x0000000200010004d0000000000000000000001d6f34540afffffffffffffffe_U256);

/// Spec: OI 1.1 (the examples: version 1, its K, version 2 after a fee of 1,200, version 3 after a share of 5,000)
#[test]
fn decodes_the_examples() {
    let v1 = ConfigWord::decode(V1);
    assert_eq!(
        v1,
        ConfigWord {
            raw: V1,
            base_id: TokenId(1),
            quote_id: TokenId(2),
            spacing: 1,
            min_quote: U256::from(1_000_000u32),
            proprietary: false,
            maker_bps: 0,
            fee_ppm: 200,
            version: VersionNo(1),
            market_id: MarketId(1),
        }
    );
    assert_eq!(v1.key(), K1);
    assert!(is_key(K1) && !is_key(V1));
    let v2 = ConfigWord::decode(V2);
    assert_eq!(
        (v2.fee_ppm, v2.maker_bps, v2.version, v2.key()),
        (1_200, 0, VersionNo(2), K1)
    );
    let v3 = ConfigWord::decode(V3);
    assert_eq!(
        (v3.fee_ppm, v3.maker_bps, v3.version, v3.key()),
        (1_200, 5_000, VersionNo(3), K1)
    );
    for word in [V1, V2, V3] {
        assert_eq!(ConfigWord::decode(word).check_structure(), Ok(()));
    }
    let high = ConfigWord::decode(HIGH);
    assert_eq!(
        (
            high.base_id,
            high.quote_id,
            high.spacing,
            high.min_quote,
            high.fee_ppm,
            high.market_id
        ),
        (
            TokenId(u32::MAX - 1),
            TokenId(u32::MAX),
            10,
            U256::from(123_456_789u32),
            77,
            MarketId(2)
        )
    );
    assert_eq!(high.check_structure(), Ok(()));
}

/// Spec: EVENTS 4.1 (bit 170 marks a proprietary listing; 171-173 stay zero); OI 1.1 (the structural check)
#[test]
fn structural_faults() {
    let set = |bit: usize| ConfigWord::decode(V1 | (U256::from(1u8) << bit));
    assert!(set(170).proprietary);
    assert_eq!(set(170).check_structure(), Ok(()));
    assert_eq!(set(170).key(), K1 | (U256::from(1u8) << 170));
    assert_eq!(set(171).check_structure(), Err(ConfigFault::ReservedBits));
    assert_eq!(set(173).check_structure(), Err(ConfigFault::ReservedBits));
    let with = |lo: usize, width: usize, value: u64| {
        let mask = ((U256::from(1u8) << width) - U256::from(1u8)) << lo;
        ConfigWord::decode((V1 & !mask) | (U256::from(value) << lo)).check_structure()
    };
    assert_eq!(with(64, 10, 3), Err(ConfigFault::Spacing { spacing: 3 }));
    assert_eq!(with(64, 10, 1000), Ok(()));
    assert_eq!(with(0, 32, 0), Err(ConfigFault::ZeroTokenId));
    assert_eq!(with(0, 32, 2), Err(ConfigFault::SameTokens));
    assert_eq!(
        with(188, 20, 1_000_001),
        Err(ConfigFault::FeePpm { fee_ppm: 1_000_001 })
    );
    assert_eq!(with(188, 20, 1_000_000), Ok(()));
    assert_eq!(
        with(174, 14, 10_001),
        Err(ConfigFault::MakerBps { maker_bps: 10_001 })
    );
    assert_eq!(with(208, 16, 0), Err(ConfigFault::ZeroVersion));
    assert_eq!(with(224, 32, 0), Err(ConfigFault::ZeroMarketId));
}
