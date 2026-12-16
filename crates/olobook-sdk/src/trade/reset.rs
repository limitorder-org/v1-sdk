//! Which tokens a thick client resets to 0 before it approves them (TRANSACTIONS 4, "Reset first": tokens that refuse
//! to change a non-zero allowance, as USDT on Ethereum does, get `approve(spender, 0)` right before their approval). The
//! client finds them on its own node: a token whose allowance is above 0 and below its need is approved as the client
//! would approve it, in an `eth_call` from the user, and a revert or a returned `false` means the token refuses. What
//! it found is kept for the client's life, never written anywhere: a token known to refuse is reset without another
//! probe, whatever the spender, since refusing is the token's; a token whose probe passed is probed again next time.

use alloy_primitives::{Address, U256};
use olobook_core::protocol::calls::{Call, encode_call};
use std::collections::BTreeSet;
use std::sync::{Mutex, PoisonError};

use crate::error::{RpcError, SdkError};
use crate::rpc::{BlockRef, Rpc};

/// The tokens a client found refuse to change a non-zero allowance, for the client's life.
#[derive(Debug, Default)]
pub struct ResetTokens(Mutex<BTreeSet<Address>>);

impl ResetTokens {
    /// None known yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether `token` is known to refuse.
    pub fn contains(&self, token: Address) -> bool {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(&token)
    }

    fn insert(&self, token: Address) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(token);
    }
}

/// Whether a token's approval needs `approve(spender, 0)` before it. None does unless its allowance is above 0 and
/// below its need (at 0 an approve changes no non-zero allowance; at or above the need there is no approval). A token
/// `known` holds does, without a probe; any other is probed once, and kept when it refuses.
pub(crate) async fn needs_reset<F>(
    known: &ResetTokens,
    token: Address,
    (allowance, need): (U256, U256),
    probe: F,
) -> Result<bool, SdkError>
where
    F: Future<Output = Result<bool, SdkError>>,
{
    if allowance.is_zero() || allowance >= need {
        return Ok(false);
    }
    if known.contains(token) {
        return Ok(true);
    }
    let refuses = probe.await?;
    if refuses {
        known.insert(token);
    }
    Ok(refuses)
}

/// Whether `token` refuses `approve(spender, amount)` from `owner`: the call simulated at the latest block on `rpc`.
pub(crate) async fn refuses(
    rpc: &Rpc,
    token: Address,
    (owner, spender): (Address, Address),
    amount: U256,
) -> Result<bool, SdkError> {
    let data = encode_call(&Call::Approve { spender, amount })
        .map_err(|_| SdkError::MissingFact("approve"))?;
    refused(
        rpc.call(Some(owner), token, &data, U256::ZERO, BlockRef::Latest)
            .await,
    )
}

/// What a simulated approve's outcome says: a revert refuses, and so does a returned `false` (a word of 0); any other
/// return, the `true` of ERC-20 or nothing at all as USDT returns, takes it. A failure of the node is no answer.
pub(crate) fn refused(outcome: Result<Vec<u8>, RpcError>) -> Result<bool, SdkError> {
    match outcome {
        Ok(data) => Ok(data.len() == 32 && data.iter().all(|b| *b == 0)),
        Err(RpcError::Rpc { .. }) => Ok(true),
        Err(other) => Err(SdkError::Rpc(other)),
    }
}

#[cfg(test)]
mod tests;
