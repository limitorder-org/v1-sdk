//! EIP-2612 permits for the router's permit entries (OLO_ROUTER "Permit": the router calls `permit(msg.sender, router,
//! value, deadline, v, r, s)` on `permit.token`, then requires `allowance(msg.sender, router) >= amountIn`): the typed
//! data's EIP-712 digest and this module's own check of a permit before it is signed: what the router and EIP-2612
//! read, and bounds no document sets, a value no more than the need and a deadline no later than the swap's. Not wired
//! in v1: TRANSACTIONS 4, "No permits in v1", and 5, check 8, which refuses every permit entry. v1 builds and signs no
//! permit entry (`swapWithPermit`, `swapRouteWithPermit`); these are pure functions, tested, and wired into nothing.

use alloy_primitives::{Address, B256, U256, keccak256};
use thiserror::Error;

/// `keccak256("EIP712Domain(string name,string version,uint256 chainId,address verifyingContract)")`.
const DOMAIN_TYPEHASH: &[u8] =
    b"EIP712Domain(string name,string version,uint256 chainId,address verifyingContract)";
/// `keccak256("Permit(address owner,address spender,uint256 value,uint256 nonce,uint256 deadline)")`.
const PERMIT_TYPEHASH: &[u8] =
    b"Permit(address owner,address spender,uint256 value,uint256 nonce,uint256 deadline)";

/// A permit's typed data.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PermitData {
    /// The domain's name.
    pub name: String,
    /// The domain's version.
    pub version: String,
    /// The domain's chain id.
    pub chain_id: u64,
    /// The domain's verifyingContract: the token.
    pub verifying_contract: Address,
    /// The owner.
    pub owner: Address,
    /// The spender.
    pub spender: Address,
    /// The value.
    pub value: U256,
    /// The owner's nonce.
    pub nonce: U256,
    /// The deadline.
    pub deadline: U256,
}

fn word_of(address: Address) -> [u8; 32] {
    let mut word = [0u8; 32];
    if let Some(low) = word.get_mut(12..) {
        low.copy_from_slice(address.as_slice());
    }
    word
}

impl PermitData {
    /// The domain separator.
    pub fn domain_separator(&self) -> B256 {
        let mut data = Vec::with_capacity(160);
        data.extend_from_slice(keccak256(DOMAIN_TYPEHASH).as_slice());
        data.extend_from_slice(keccak256(self.name.as_bytes()).as_slice());
        data.extend_from_slice(keccak256(self.version.as_bytes()).as_slice());
        data.extend_from_slice(&U256::from(self.chain_id).to_be_bytes::<32>());
        data.extend_from_slice(&word_of(self.verifying_contract));
        keccak256(data)
    }

    /// The Permit message's struct hash.
    pub fn struct_hash(&self) -> B256 {
        let mut data = Vec::with_capacity(192);
        data.extend_from_slice(keccak256(PERMIT_TYPEHASH).as_slice());
        data.extend_from_slice(&word_of(self.owner));
        data.extend_from_slice(&word_of(self.spender));
        data.extend_from_slice(&self.value.to_be_bytes::<32>());
        data.extend_from_slice(&self.nonce.to_be_bytes::<32>());
        data.extend_from_slice(&self.deadline.to_be_bytes::<32>());
        keccak256(data)
    }

    /// The digest a signer signs: `keccak256(0x1901 | domainSeparator | structHash)`.
    pub fn digest(&self) -> B256 {
        let mut data = Vec::with_capacity(66);
        data.extend_from_slice(&[0x19, 0x01]);
        data.extend_from_slice(self.domain_separator().as_slice());
        data.extend_from_slice(self.struct_hash().as_slice());
        keccak256(data)
    }
}

/// What the SDK holds or reads for itself to check a permit (TRANSACTIONS 5, "never values from the response").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PermitExpected {
    /// The configured chain id.
    pub chain_id: u64,
    /// The token the intent pays.
    pub token: Address,
    /// The name the token reports.
    pub name: String,
    /// The version the token reports.
    pub version: String,
    /// The user.
    pub owner: Address,
    /// The configured router.
    pub router: Address,
    /// The allowance the swap needs.
    pub need: U256,
    /// The swap's amountIn.
    pub amount_in: U256,
    /// The token's current nonce for the owner.
    pub nonce: U256,
    /// The swap's deadline.
    pub swap_deadline: u64,
}

/// A permit check that failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum PermitFault {
    /// The domain's chain id.
    #[error("the permit's chain id")]
    Chain,
    /// The domain's verifyingContract.
    #[error("the permit's verifying contract")]
    Token,
    /// The domain's name or version.
    #[error("the permit's name or version")]
    Domain,
    /// The owner.
    #[error("the permit's owner")]
    Owner,
    /// The spender.
    #[error("the permit's spender")]
    Spender,
    /// A value above the need or below amountIn.
    #[error("the permit's value")]
    Value,
    /// A nonce other than the token's current one.
    #[error("the permit's nonce")]
    Nonce,
    /// A deadline later than the swap's.
    #[error("the permit's deadline")]
    Deadline,
}

/// This module's own check before signing a permit (OLO_ROUTER "Permit", EIP-2612, and the module's own bounds; not
/// wired in v1, TRANSACTIONS 4 and 5, check 8): the domain names the configured chain and the token, with the name and
/// version the token reports; `owner = from`, `spender = router`, `amountIn ≤ value ≤ need`, the current nonce, and a
/// deadline no later than the swap's.
pub fn check_permit(permit: &PermitData, expected: &PermitExpected) -> Result<(), PermitFault> {
    let checks = [
        (permit.chain_id == expected.chain_id, PermitFault::Chain),
        (
            permit.verifying_contract == expected.token,
            PermitFault::Token,
        ),
        (
            permit.name == expected.name && permit.version == expected.version,
            PermitFault::Domain,
        ),
        (permit.owner == expected.owner, PermitFault::Owner),
        (permit.spender == expected.router, PermitFault::Spender),
        (
            permit.value <= expected.need && permit.value >= expected.amount_in,
            PermitFault::Value,
        ),
        (permit.nonce == expected.nonce, PermitFault::Nonce),
        (
            permit.deadline <= U256::from(expected.swap_deadline),
            PermitFault::Deadline,
        ),
    ];
    checks
        .into_iter()
        .find_map(|(ok, fault)| (!ok).then_some(fault))
        .map_or(Ok(()), Err)
}

#[cfg(test)]
mod tests;
