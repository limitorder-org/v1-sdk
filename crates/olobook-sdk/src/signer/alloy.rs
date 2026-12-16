//! Any alloy transaction signer as the SDK's [`Signer`] (TRANSACTIONS 5, "Spend" and "Release"; the `alloy` feature):
//! AWS or GCP KMS, a Ledger, a Trezor, each from the integrator's own `alloy-signer-*` crate at alloy 2.x, the version
//! re-exported here. It is handed the whole transaction, since a hardware wallet signs no bare hash. Before anything
//! reaches it, alloy's encoding of the transaction is held to the SDK's own (the same signing hash); after, the signature
//! is held to the signer's address with the `secp256k1` crate, so a signature over anything else is never sent.
//!
//! Its failures are classified as the confirmation needs them: only what alloy reports as happening before any
//! signature (an operation the signer does not support, a chain id it refuses) releases the confirmation. Anything else,
//! a device's "user denied" among them, which alloy reports as another error, may have been signed, and spends it.

pub use alloy_consensus;
pub use alloy_network;
pub use alloy_signer;

use alloy_consensus::{SignableTransaction, TxEip1559};
use alloy_network::TxSigner;
use alloy_primitives::{Address, B256, Bytes, TxKind};
use secp256k1::ecdsa::{RecoverableSignature, RecoveryId};
use secp256k1::{Message, Secp256k1};

use super::{Eip1559, Signature, Signer, address_of};
use crate::error::SignError;

/// An alloy transaction signer as the SDK's [`Signer`]. A signer chosen at run time is an
/// `AlloySigner<Box<dyn TxSigner<alloy_primitives::Signature> + Send + Sync>>`.
pub struct AlloySigner<S>(S);

impl<S> AlloySigner<S> {
    /// The SDK's signer of `signer`.
    pub fn new(signer: S) -> Self {
        Self(signer)
    }

    /// The alloy signer.
    pub fn inner(&self) -> &S {
        &self.0
    }
}

/// `tx` as alloy's EIP-1559 transaction, with the empty access list the SDK's own encoding has.
fn alloy_tx(tx: &Eip1559) -> TxEip1559 {
    TxEip1559 {
        chain_id: tx.chain_id,
        nonce: tx.nonce,
        gas_limit: tx.gas_limit,
        max_fee_per_gas: tx.max_fee_per_gas,
        max_priority_fee_per_gas: tx.max_priority_fee_per_gas,
        to: TxKind::Call(tx.to),
        value: tx.value,
        input: Bytes::from(tx.data.clone()),
        ..TxEip1559::default()
    }
}

/// An alloy signer's failure as the confirmation needs it (TRANSACTIONS 5, "Release").
fn classified(error: &alloy_signer::Error) -> SignError {
    match error {
        alloy_signer::Error::UnsupportedOperation(_)
        | alloy_signer::Error::TransactionChainIdMismatch { .. } => {
            SignError::RefusedBeforeSigning(error.to_string())
        }
        _ => SignError::Unknown(error.to_string()),
    }
}

/// Whether `sig` over `hash` recovers to `address`.
fn signed_by(sig: &Signature, hash: B256, address: Address) -> bool {
    let mut compact = sig.r.to_be_bytes::<32>().to_vec();
    compact.extend_from_slice(&sig.s.to_be_bytes::<32>());
    let Ok(id) = RecoveryId::try_from(i32::from(sig.y_parity)) else {
        return false;
    };
    let Ok(recoverable) = RecoverableSignature::from_compact(&compact, id) else {
        return false;
    };
    Secp256k1::verification_only()
        .recover_ecdsa(Message::from_digest(hash.0), &recoverable)
        .is_ok_and(|public| address_of(&public) == address)
}

impl<S> Signer for AlloySigner<S>
where
    S: TxSigner<alloy_primitives::Signature> + Send + Sync,
{
    fn address(&self) -> Address {
        self.0.address()
    }

    async fn sign_transaction(&self, tx: &Eip1559) -> Result<Signature, SignError> {
        let hash = tx.signing_hash();
        let mut alloy = alloy_tx(tx);
        if alloy.signature_hash() != hash {
            return Err(SignError::RefusedBeforeSigning(
                "alloy's encoding of the transaction is not the SDK's".into(),
            ));
        }
        let signed = self
            .0
            .sign_transaction(&mut alloy)
            .await
            .map_err(|e| classified(&e))?;
        let sig = Signature {
            y_parity: signed.v(),
            r: signed.r(),
            s: signed.s(),
        };
        if !signed_by(&sig, hash, self.address()) {
            return Err(SignError::Unknown(
                "the signature is not the signer's over the transaction".into(),
            ));
        }
        Ok(sig)
    }
}

#[cfg(test)]
mod tests;
