//! Signing (TRANSACTIONS 5, "Spend" and "Release"): an EIP-1559 transaction, its signing hash and its signed encoding;
//! a [`Signer`] the application provides (a wallet, a key in a KMS, a hardware key), handed the whole transaction,
//! whose outcome is classified as the confirmation needs it: a definite refusal (the user's 4001, a refusal before
//! signing) or anything else; and a local key for development and tests, signing with the `secp256k1` crate
//! (bitcoin-core's libsecp256k1). With the `alloy` feature, [`alloy::AlloySigner`] makes any alloy transaction signer
//! one: AWS or GCP KMS, a Ledger, a Trezor.

use alloy_primitives::{Address, B256, U256, keccak256};
use alloy_rlp::{Encodable, Header};
use secp256k1::{Message, PublicKey, Secp256k1, SecretKey};

use crate::error::SignError;

/// An EIP-1559 (type 2) transaction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Eip1559 {
    /// The chain.
    pub chain_id: u64,
    /// The sender's nonce.
    pub nonce: u64,
    /// The priority fee per gas.
    pub max_priority_fee_per_gas: u128,
    /// The fee cap per gas.
    pub max_fee_per_gas: u128,
    /// The gas limit.
    pub gas_limit: u64,
    /// The target.
    pub to: Address,
    /// The value.
    pub value: U256,
    /// The calldata.
    pub data: Vec<u8>,
}

/// A secp256k1 signature, y parity and (r, s).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Signature {
    /// The y parity.
    pub y_parity: bool,
    /// r.
    pub r: U256,
    /// s.
    pub s: U256,
}

impl Eip1559 {
    fn fields_length(&self) -> usize {
        let access_list: [u8; 0] = [];
        self.chain_id.length()
            + self.nonce.length()
            + self.max_priority_fee_per_gas.length()
            + self.max_fee_per_gas.length()
            + self.gas_limit.length()
            + self.to.length()
            + self.value.length()
            + self.data.as_slice().length()
            + Header {
                list: true,
                payload_length: access_list.len(),
            }
            .length()
    }

    fn encode_fields(&self, out: &mut Vec<u8>) {
        self.chain_id.encode(out);
        self.nonce.encode(out);
        self.max_priority_fee_per_gas.encode(out);
        self.max_fee_per_gas.encode(out);
        self.gas_limit.encode(out);
        self.to.encode(out);
        self.value.encode(out);
        self.data.as_slice().encode(out);
        // An empty access list.
        Header {
            list: true,
            payload_length: 0,
        }
        .encode(out);
    }

    /// The signing hash: `keccak256(0x02 || rlp([chainId, nonce, tip, feeCap, gas, to, value, data, accessList]))`.
    pub fn signing_hash(&self) -> B256 {
        let mut out = vec![2u8];
        Header {
            list: true,
            payload_length: self.fields_length(),
        }
        .encode(&mut out);
        self.encode_fields(&mut out);
        keccak256(out)
    }

    /// The signed transaction: `0x02 || rlp([... , yParity, r, s])`.
    pub fn signed(&self, sig: &Signature) -> Vec<u8> {
        let tail = u8::from(sig.y_parity).length() + sig.r.length() + sig.s.length();
        let mut out = vec![2u8];
        Header {
            list: true,
            payload_length: self.fields_length().saturating_add(tail),
        }
        .encode(&mut out);
        self.encode_fields(&mut out);
        u8::from(sig.y_parity).encode(&mut out);
        sig.r.encode(&mut out);
        sig.s.encode(&mut out);
        out
    }
}

/// A signer: the application's wallet or key. It is handed the whole transaction, which a hardware wallet shows on
/// its screen before it signs, and a KMS or a local key signs by its signing hash.
pub trait Signer: Send + Sync {
    /// The address it signs for.
    fn address(&self) -> Address;

    /// Signs `tx`: a signature over [`Eip1559::signing_hash`] by [`Signer::address`]. A user's refusal is
    /// [`SignError::Rejected`], a refusal before signing [`SignError::RefusedBeforeSigning`]; any other failure
    /// [`SignError::Unknown`] (the transaction may have been signed).
    fn sign_transaction(
        &self,
        tx: &Eip1559,
    ) -> impl std::future::Future<Output = Result<Signature, SignError>> + Send;
}

/// The address of a public key: the last 20 bytes of the keccak-256 of its uncompressed coordinates.
pub(crate) fn address_of(public: &PublicKey) -> Address {
    let uncompressed = public.serialize_uncompressed();
    let hash = keccak256(uncompressed.get(1..).unwrap_or(&[]));
    Address::from_slice(hash.get(12..).unwrap_or(&[0; 20]))
}

/// A local secp256k1 key, for development and tests (anvil's published accounts): no long-lived key belongs here. It
/// signs with the `secp256k1` crate, never with an alloy signer.
pub struct LocalSigner {
    key: SecretKey,
    address: Address,
}

impl LocalSigner {
    /// A signer of a 32-byte private key.
    pub fn from_bytes(bytes: [u8; 32]) -> Result<Self, SignError> {
        let key = SecretKey::from_byte_array(bytes)
            .map_err(|e| SignError::RefusedBeforeSigning(e.to_string()))?;
        let secp = Secp256k1::signing_only();
        let address = address_of(&key.public_key(&secp));
        Ok(Self { key, address })
    }
}

impl Signer for LocalSigner {
    fn address(&self) -> Address {
        self.address
    }

    async fn sign_transaction(&self, tx: &Eip1559) -> Result<Signature, SignError> {
        let secp = Secp256k1::signing_only();
        let hash = tx.signing_hash();
        let sig = secp.sign_ecdsa_recoverable(Message::from_digest(hash.0), &self.key);
        let (id, compact) = sig.serialize_compact();
        let r = U256::from_be_slice(compact.get(..32).unwrap_or(&[]));
        let s = U256::from_be_slice(compact.get(32..).unwrap_or(&[]));
        Ok(Signature {
            y_parity: i32::from(id) == 1,
            r,
            s,
        })
    }
}

#[cfg(feature = "alloy")]
pub mod alloy;

#[cfg(test)]
mod tests;
