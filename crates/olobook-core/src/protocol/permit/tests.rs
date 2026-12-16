//! Permits: the EIP-712 digest against Foundry's `cast keccak` and `cast abi-encode` of the same typed data, and the
//! module's own check before signing field by field (OLO_ROUTER "Permit"). Not wired in v1: TRANSACTIONS 4, "No
//! permits in v1", and 5, check 8.

use alloy_primitives::{address, b256};

use super::*;

const TOKEN: Address = address!("00000000000000000000000000000000000000cc");
const OWNER: Address = address!("00000000000000000000000000000000000000aa");
const ROUTER: Address = address!("00000000000000000000000000000000000000bb");

fn permit() -> PermitData {
    PermitData {
        name: "USD Coin".into(),
        version: "2".into(),
        chain_id: 31_337,
        verifying_contract: TOKEN,
        owner: OWNER,
        spender: ROUTER,
        value: U256::from(1_000_300u64),
        nonce: U256::from(4u8),
        deadline: U256::from(1_800_000_000u64),
    }
}

/// Spec: OLO_ROUTER "Permit" (the permit is EIP-2612's, on `permit.token`); EIP-2612 and EIP-712 (the typed data, its
/// domain the chain id and the token as verifyingContract with the token's name and version); expected values from
/// Foundry 1.8.5: `cast keccak` of the type strings and of `cast abi-encode` of each struct, and `cast keccak (0x1901 |
/// separator | struct hash)`. Not wired in v1: TRANSACTIONS 4, "No permits in v1"
#[test]
fn the_digest_is_eip712s() {
    let p = permit();
    assert_eq!(
        keccak256(DOMAIN_TYPEHASH),
        b256!("8b73c3c69bb8fe3d512ecc4cf759cc79239f7b179b0ffacaa9a75d522b39400f")
    );
    assert_eq!(
        keccak256(PERMIT_TYPEHASH),
        b256!("6e71edae12b1b97f4d1f60370fef10105fa2faae0126114a169c64845d6126c9")
    );
    assert_eq!(
        p.domain_separator(),
        b256!("72a3a44c66a06074cdfd6593442107dc190a6d62a26cbf77674dfd30fc29f68f")
    );
    assert_eq!(
        p.struct_hash(),
        b256!("a52c3dfbe5b85260a8d92b4a211e0e00f85724c1e8d79bcbfbd80f5ef79ac4dd")
    );
    assert_eq!(
        p.digest(),
        b256!("c67aa37fe9500c0c32084aba7ff389192a2a75e49105d9d9d6948e7a3a49afa0")
    );
}

/// A change to a permit.
type Change = fn(&mut PermitData);

fn expected() -> PermitExpected {
    PermitExpected {
        chain_id: 31_337,
        token: TOKEN,
        name: "USD Coin".into(),
        version: "2".into(),
        owner: OWNER,
        router: ROUTER,
        need: U256::from(1_000_300u64),
        amount_in: U256::from(1_000_300u64),
        nonce: U256::from(4u8),
        swap_deadline: 1_800_000_000,
    }
}

/// Spec: OLO_ROUTER "Permit" (`permit(msg.sender, router, value, deadline, …)`, then `allowance(msg.sender, router) >=
/// amountIn`: owner = from, spender = router, a value at least amountIn); EIP-2612 (the domain's chain id, token, name
/// and version; the owner's current nonce); the module's own bounds, which no document sets (a value no more than the
/// need; a deadline no later than the swap's). Not wired in v1: TRANSACTIONS 4, "No permits in v1", and 5, check 8
#[test]
fn every_permit_field_is_checked() {
    assert_eq!(check_permit(&permit(), &expected()), Ok(()));
    let cases: [(Change, PermitFault); 9] = [
        (|p| p.chain_id = 1, PermitFault::Chain),
        (|p| p.verifying_contract = OWNER, PermitFault::Token),
        (|p| p.name = "USDC".into(), PermitFault::Domain),
        (|p| p.version = "1".into(), PermitFault::Domain),
        (|p| p.owner = ROUTER, PermitFault::Owner),
        (|p| p.spender = OWNER, PermitFault::Spender),
        (|p| p.value = U256::from(1_000_301u64), PermitFault::Value),
        (|p| p.nonce = U256::from(5u8), PermitFault::Nonce),
        (
            |p| p.deadline = U256::from(1_800_000_001u64),
            PermitFault::Deadline,
        ),
    ];
    for (change, fault) in cases {
        let mut p = permit();
        change(&mut p);
        assert_eq!(check_permit(&p, &expected()), Err(fault));
    }
    // A value below amountIn.
    let low = PermitData {
        value: U256::from(1_000_299u64),
        ..permit()
    };
    assert_eq!(check_permit(&low, &expected()), Err(PermitFault::Value));
    // An earlier deadline and a value between amountIn and the need pass.
    let roomy = PermitExpected {
        need: U256::from(2_000_000u64),
        ..expected()
    };
    let early = PermitData {
        deadline: U256::from(1_700_000_000u64),
        value: U256::from(1_500_000u64),
        ..permit()
    };
    assert_eq!(check_permit(&early, &roomy), Ok(()));
}
