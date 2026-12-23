//! The settings USD prices are computed with when a client gives none, held to CONFIG.md 4 and 4.1's own text; what
//! they make of a followed state is in `tests/gas.rs`.

use alloy_primitives::Address;
use std::collections::BTreeSet;

use super::*;

/// Spec: CONFIG 4 (`usd_band_bps` 200, `usd_depth_floor_usd` 1,000, `include_proprietary` false), 4.1 (the chains'
/// default stablecoins: Ethereum's USDC and USDT, BSC's USDT and USDC, Robinhood Chain's USDG, Base's USDC; no list for
/// another chain)
#[test]
fn the_usd_settings_are_the_documented_defaults() {
    let coins = |chain_id: u64| {
        let settings = usd_settings(chain_id);
        assert_eq!(
            (settings.band_bps, settings.depth_floor_usd),
            (200, 1_000),
            "{chain_id}"
        );
        assert!(!settings.include_proprietary);
        settings.stablecoins
    };
    let set = |addresses: &[&str]| -> BTreeSet<Address> {
        addresses.iter().map(|a| a.parse().unwrap()).collect()
    };
    assert_eq!(
        coins(1),
        set(&[
            "0xA0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48",
            "0xdAC17F958D2ee523a2206206994597C13D831ec7"
        ])
    );
    assert_eq!(
        coins(56),
        set(&[
            "0x55d398326f99059fF775485246999027B3197955",
            "0x8AC76a51cc950d9822D68b83fE1Ad97B32Cd580d"
        ])
    );
    assert_eq!(
        coins(4_663),
        set(&["0x5fc5360D0400a0Fd4f2af552ADD042D716F1d168"])
    );
    assert_eq!(
        coins(8_453),
        set(&["0x833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"])
    );
    assert!(coins(31_337).is_empty());
}
