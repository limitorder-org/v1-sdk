//! EIP-1559 encoding and signing (TRANSACTIONS 5, "Spend") held to Foundry's `cast mktx` of the same transaction with
//! anvil's published account 0 (both RFC 6979: the signature is deterministic).

use alloy_primitives::{address, hex};

use super::*;

const KEY: [u8; 32] = hex!("ac0974bec39a17e36ba4a6b4d238ff944bacb478cbed5efcae784d7bf4f2ff80");

/// Spec: TRANSACTIONS 5 ("Only then does the SDK sign"); EIP-1559 (type 2: 0x02 || rlp([chainId, nonce, tip, feeCap, gas,
/// to, value, data, accessList, yParity, r, s])); the expected bytes from Foundry 1.8.5 `cast mktx --chain 31337 --nonce
/// 7 --gas-limit 50000 --priority-gas-price 1000000000 --gas-price 3000000000 0x…aa 0x12345678 --value 5`
#[tokio::test]
async fn a_signed_transaction_is_foundrys() {
    let signer = LocalSigner::from_bytes(KEY).unwrap();
    assert_eq!(
        signer.address(),
        address!("f39Fd6e51aad88F6F4ce6aB8827279cffFb92266")
    );
    let tx = Eip1559 {
        chain_id: 31_337,
        nonce: 7,
        max_priority_fee_per_gas: 1_000_000_000,
        max_fee_per_gas: 3_000_000_000,
        gas_limit: 50_000,
        to: address!("00000000000000000000000000000000000000aa"),
        value: U256::from(5u8),
        data: hex!("12345678").to_vec(),
    };
    let sig = signer.sign_hash(tx.signing_hash()).await.unwrap();
    let expected = hex!(
        "02f870827a6907843b9aca0084b2d05e0082c3509400000000000000000000000000000000000000aa058412345678c080a04bb81427547d6112b55f0e44729afa9ad42646db09ac080c7accaec913020b66a07bcb70fcb64e06c800cf06690f4a3faf74bc69ff31db1770171732ffb36a5d73"
    );
    assert_eq!(tx.signed(&sig), expected.to_vec());
}
