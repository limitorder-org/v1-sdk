//! The APIs' JSON conventions (IS API 1.2; BACKEND_API 1.2).

use serde_json::json;

use super::*;

/// Spec: IS API 1.2 (token amounts as decimal strings, no sign, no leading zeros; addresses lowercase 0x + 40 hex;
/// hashes 0x + 64 hex; unknown is null)
#[test]
fn values_are_read_as_the_api_writes_them() {
    let v = json!({ "a": "1500000", "z": "0", "lead": "01", "neg": "-1", "addr": "0x00000000000000000000000000000000000000aa", "up": "0x00000000000000000000000000000000000000AA", "n": null });
    assert_eq!(amount(&v, "a").unwrap(), U256::from(1_500_000u64));
    assert_eq!(amount(&v, "z").unwrap(), U256::ZERO);
    assert!(amount(&v, "lead").is_err());
    assert!(amount(&v, "neg").is_err());
    assert_eq!(address(&v, "addr").unwrap(), Address::with_last_byte(0xaa));
    assert!(address(&v, "up").is_err());
    assert_eq!(address_or_null(&v, "n").unwrap(), None);
    assert!(field(&v, "missing").is_err());
    assert_eq!(write_amount(U256::from(7u8)), "7");
}
