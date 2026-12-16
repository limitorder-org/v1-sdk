//! An alloy transaction signer as the SDK's (TRANSACTIONS 5, "Spend" and "Release"): alloy's own local signer signs what
//! Foundry's `cast mktx` signs, alloy's encoding of a transaction is the SDK's, and an alloy signer's failures are
//! classified as the confirmation needs them.

use alloy_primitives::{U256, address, b256, hex};
use alloy_signer_local::PrivateKeySigner;
use async_trait::async_trait;

use super::*;

/// anvil's published accounts 0 and 1.
const KEY: B256 = b256!("ac0974bec39a17e36ba4a6b4d238ff944bacb478cbed5efcae784d7bf4f2ff80");
const OTHER: B256 = b256!("59c6995e998f97a5a0044966f0945389dc9e86dae88c7a8412f4603b6b78690d");
/// Account 0's address.
const ADDRESS: Address = address!("f39Fd6e51aad88F6F4ce6aB8827279cffFb92266");

/// The transaction of the local key's test (`signer/tests.rs`), which Foundry signed.
fn foundrys() -> Eip1559 {
    Eip1559 {
        chain_id: 31_337,
        nonce: 7,
        max_priority_fee_per_gas: 1_000_000_000,
        max_fee_per_gas: 3_000_000_000,
        gas_limit: 50_000,
        to: address!("00000000000000000000000000000000000000aa"),
        value: U256::from(5u8),
        data: hex!("12345678").to_vec(),
    }
}

/// Spec: TRANSACTIONS 5 ("Only then does the SDK sign"); EIP-1559 (type 2); the expected bytes from Foundry 1.8.5
/// `cast mktx --chain 31337 --nonce 7 --gas-limit 50000 --priority-gas-price 1000000000 --gas-price 3000000000 0x…aa
/// 0x12345678 --value 5`, the local key's test's: alloy's local signer, as the SDK's, signs the same bytes (RFC 6979)
#[tokio::test]
async fn an_alloy_signers_transaction_is_foundrys() {
    let signer = AlloySigner::new(PrivateKeySigner::from_bytes(&KEY).unwrap());
    assert_eq!(signer.address(), ADDRESS);
    let tx = foundrys();
    let sig = signer.sign_transaction(&tx).await.unwrap();
    let expected = hex!(
        "02f870827a6907843b9aca0084b2d05e0082c3509400000000000000000000000000000000000000aa058412345678c080a04bb81427547d6112b55f0e44729afa9ad42646db09ac080c7accaec913020b66a07bcb70fcb64e06c800cf06690f4a3faf74bc69ff31db1770171732ffb36a5d73"
    );
    assert_eq!(tx.signed(&sig), expected.to_vec());
}

/// Spec: EIP-1559 (the signing hash is keccak256(0x02 || rlp([chainId, nonce, tip, feeCap, gas, to, value, data,
/// accessList]))); TRANSACTIONS 5: alloy's signing hash of a transaction is the SDK's own, on the chains OloBook runs on
/// and anvil's, with a value and data or neither, and at the largest nonce, gas and fees
#[test]
fn alloys_encoding_is_the_sdks() {
    let base = foundrys();
    let variants = [
        Eip1559 {
            chain_id: 1,
            value: U256::ZERO,
            data: Vec::new(),
            ..base.clone()
        },
        Eip1559 {
            chain_id: 4_663,
            value: U256::MAX,
            data: vec![0; 1_000],
            ..base.clone()
        },
        Eip1559 {
            chain_id: 8_453,
            nonce: u64::MAX,
            gas_limit: u64::MAX,
            max_fee_per_gas: u128::MAX,
            max_priority_fee_per_gas: u128::MAX,
            ..base.clone()
        },
        base,
    ];
    for tx in variants {
        assert_eq!(alloy_tx(&tx).signature_hash(), tx.signing_hash(), "{tx:?}");
    }
}

/// What a test signer does.
enum Outcome {
    /// Refuses the operation.
    Unsupported,
    /// Refuses the transaction's chain id.
    OtherChain,
    /// Fails as a device whose user denied the request does: alloy reports it as another error.
    Denied,
    /// Signs with this key.
    Signs(PrivateKeySigner),
}

/// A test signer of alloy's trait that claims `address` and does what `outcome` says.
struct Test {
    address: Address,
    outcome: Outcome,
}

#[async_trait]
impl TxSigner<alloy_primitives::Signature> for Test {
    fn address(&self) -> Address {
        self.address
    }

    async fn sign_transaction(
        &self,
        tx: &mut dyn SignableTransaction<alloy_primitives::Signature>,
    ) -> alloy_signer::Result<alloy_primitives::Signature> {
        match &self.outcome {
            Outcome::Unsupported => Err(alloy_signer::Error::UnsupportedOperation(
                alloy_signer::UnsupportedSignerOperation::SignTransaction,
            )),
            Outcome::OtherChain => Err(alloy_signer::Error::TransactionChainIdMismatch {
                signer: 1,
                tx: 31_337,
            }),
            Outcome::Denied => Err(alloy_signer::Error::other(
                "the user denied the request on the device",
            )),
            Outcome::Signs(key) => key.sign_transaction(tx).await,
        }
    }
}

/// Spec: TRANSACTIONS 5 ("Release": only a definite refusal, the user's or the wallet's before signing, returns the
/// confirmation to unspent; any other outcome, an error the SDK cannot place among them, spends it): an operation the
/// signer does not support and a chain id it refuses are refusals before signing; a device's denial, which alloy reports
/// as another error, and a signature that is not the claimed address's are not
#[tokio::test]
async fn an_alloy_signers_failures_are_classified_as_the_confirmation_needs() {
    let signed = |outcome| async move {
        let signer = AlloySigner::new(Test {
            address: ADDRESS,
            outcome,
        });
        signer.sign_transaction(&foundrys()).await
    };
    assert!(matches!(
        signed(Outcome::Unsupported).await,
        Err(SignError::RefusedBeforeSigning(_))
    ));
    assert!(matches!(
        signed(Outcome::OtherChain).await,
        Err(SignError::RefusedBeforeSigning(_))
    ));
    assert!(matches!(
        signed(Outcome::Denied).await,
        Err(SignError::Unknown(_))
    ));
    let other = PrivateKeySigner::from_bytes(&OTHER).unwrap();
    assert!(matches!(
        signed(Outcome::Signs(other)).await,
        Err(SignError::Unknown(_))
    ));
    let own = PrivateKeySigner::from_bytes(&KEY).unwrap();
    assert!(signed(Outcome::Signs(own)).await.is_ok());
}
