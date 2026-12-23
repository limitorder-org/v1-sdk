//! Checking, simulating, signing and sending a build (TRANSACTIONS 4, 5; BACKEND_API 3.6, 4.1): the whole response
//! checked first (checks 1-8, `olobook_core::protocol::verify`, on facts the SDK read for itself); approvals sent on
//! their own, the main not simulated while one is outstanding (the client builds again once they land); then the main
//! simulated on the SDK's own node (check 9), its gas, fees and nonce read, and only then the confirmation reserved,
//! the main signed, the confirmation spent, the main sent. Only a definite refusal of the wallet releases the
//! confirmation. Every signed transaction is kept as pending from the moment it is signed, its hash that of the signed
//! bytes, so one the node did not take is still followed (BACKEND_API 4.1).
//!
//! A token's group `[approve_reset, approve]` ("Reset first") goes by the allowance the node gives at its latest block,
//! not the build's, which may trail it (BACKEND_API 1.4), and a backend gives a token it lists a reset whatever its
//! allowance: at or above the approve's amount neither is signed; at 0 the approve goes alone; between, the reset goes
//! alone, the last approval sent, and what follows it waits for the build after it lands, since the approve, estimated
//! before the reset is in a block, would revert. With no approval left to send, the main goes. The client builds again
//! only once the approvals it was given land: a build made before sends another reset, a nonce spent for nothing, or
//! an approve again that reverts once the first lands, gas spent for nothing.
//!
//! What waits comes before what cannot be undone: every read of the node is made before the confirmation is reserved
//! and the transaction's nonce taken, and nothing waits between those two steps and the wallet. A send dropped while it
//! reads has reserved nothing and taken no nonce, and can be sent again; one dropped while the wallet has the main has
//! spent the confirmation, since the wallet may have signed (TRANSACTIONS 5, "Release").
//!
//! The nonces, the SDK's own rule (no document sets one: BACKEND_API 3.6 leaves the nonce to the signing side): sends
//! through one [`PendingTxs`] never hand two transactions of one sender on one chain the same nonce. Each transaction,
//! once its reads are done, takes the lowest nonce that the `PendingTxs` does not hold at or above both the node's count
//! of the sender's transactions, its pool's included (`eth_getTransactionCount` at `pending`), and every count the
//! node gave before, so a lower count, from a node behind another at the same address, hands out no nonce again; it
//! goes to the wallet in the same step. A signer signs and never sends ([`Signer`]): a signer's outcome without a
//! signature, a refusal, an unknown outcome or the send dropped while the signer had it, leaves nothing anyone can send,
//! and gives the nonce back, the confirmation spent all the same unless the signer refused (TRANSACTIONS 5). A signed
//! transaction holds its nonce until the node counts it, but for one the node answered with a refusal (a JSON-RPC
//! error), which gives it back. One whose broadcast has no answer (a timeout, a lost connection, the send dropped)
//! holds its nonce, and no status proves it will not land ([`crate::pending::status`] tells pending from dropped only
//! once another transaction took the nonce): a caller who accepts that it may still land forgets it
//! ([`PendingTxs::forget`]) to give the nonce back, and the transaction that takes it next and this one replace each
//! other if both reach a node.
//!
//! That is all it guarantees. A transaction another wallet, process or `PendingTxs` sends for the sender is seen only
//! through the node's count, so two of them signing at once can take one nonce. And no gap is filled by itself: while
//! a nonce given back, or one a broadcast without an answer holds, lies below one handed out, the transactions above it
//! wait at the node until a transaction takes it or lands at it; if none comes they wait for good, and what to send
//! then is the caller's.

use alloy_primitives::{Address, B256, U256, keccak256};
use olobook_core::protocol::calls::{Call, Target, decode_call};
use olobook_core::protocol::intent::Intent;
use olobook_core::protocol::verify::{Facts, TxKind, UnsignedTx, Verified, verify_response};

use crate::confirm::Confirmation;
use crate::error::{RpcError, SdkError, SignError};
use crate::pending::{Entry, PendingTx, PendingTxs};
use crate::rpc::{BlockRef, Rpc};
use crate::signer::{Eip1559, Signature, Signer};

/// What a send did.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Outcome {
    /// The main was signed and sent.
    Sent(Box<PendingTx>),
    /// The approvals were signed and sent; build again once they land, and only then (TRANSACTIONS 4, "Approvals
    /// first"). A token's reset to 0 is sent alone, what follows it waiting for that build. One made before they land
    /// spends for nothing: on a reset's path another reset and a nonce, on a path that skipped the reset an approve
    /// sent again, which reverts on chain once the first lands.
    Approvals(Vec<PendingTx>),
}

/// A nonce taken for a transaction the wallet has, given back when this is dropped unless the wallet signed: a signer
/// sends nothing, so a nonce the SDK holds no signature at is sent by nobody.
struct Taken<'a> {
    pending: &'a PendingTxs,
    chain: u64,
    from: Address,
    nonce: Option<u64>,
}

impl Drop for Taken<'_> {
    fn drop(&mut self) {
        if let Some(nonce) = self.nonce {
            self.pending
                .release_nonce(self.chain, self.from, nonce, None);
        }
    }
}

/// The most gas one transaction may use on `chain_id`, where TRANSACTIONS 3, "Flips", gives it: Ethereum and Base
/// (EIP-7825), BSC (BEP-652), and Robinhood Chain (its `ArbGasInfo.getMaxTxGasLimit()`). A node refuses a transaction
/// with a limit above it, whatever the call uses.
fn most_gas(chain_id: u64) -> Option<u64> {
    match chain_id {
        1 | 56 | 8_453 => Some(16_777_216),
        4_663 => Some(32_000_000),
        _ => None,
    }
}

/// The gas limit of a transaction estimated to use `gas`: 20% over it, but no more than the chain lets one transaction
/// use, and never below the estimate itself, which a node that gave one past that is left to judge.
fn gas_limit(chain_id: u64, gas: u64) -> u64 {
    // 20% over: below u64::MAX for any block's gas, saturating otherwise.
    let over = gas.saturating_add(gas / 5);
    most_gas(chain_id).map_or(over, |most| over.min(most).max(gas))
}

/// A transaction as the node takes it: fees, a gas limit over the estimate ([`gas_limit`]), and as its nonce the node's
/// count of the sender's transactions, its pool's included, which [`signed`] raises past the nonces taken.
async fn prepared(rpc: &Rpc, from: Address, tx: &UnsignedTx) -> Result<Eip1559, SdkError> {
    let gas = rpc.estimate_gas(from, tx.to, &tx.data, tx.value).await?;
    let (price, tip) = rpc.fees().await?;
    let nonce = rpc.pending_nonce(from).await?;
    Ok(Eip1559 {
        chain_id: tx.chain_id,
        nonce,
        max_priority_fee_per_gas: tip,
        // A fee cap of twice the price: below u128::MAX for any price a node reports, saturating otherwise.
        max_fee_per_gas: price.saturating_mul(2).max(tip),
        gas_limit: gas_limit(tx.chain_id, gas),
        to: tx.to,
        value: tx.value,
        data: tx.data.clone(),
    })
}

/// `tx` handed to the wallet at the nonce `pending` takes for it, in one step: nothing waits between the two. The
/// nonce is given back unless a signature comes of it, the send dropped while the wallet has it included.
async fn signed<S: Signer>(
    signer: &S,
    pending: &PendingTxs,
    mut tx: Eip1559,
) -> Result<(Eip1559, Signature), SignError> {
    let from = signer.address();
    tx.nonce = pending.take_nonce(tx.chain_id, from, tx.nonce);
    let mut taken = Taken {
        pending,
        chain: tx.chain_id,
        from,
        nonce: Some(tx.nonce),
    };
    let sig = signer.sign_transaction(&tx).await?;
    taken.nonce = None;
    Ok((tx, sig))
}

/// A signed transaction kept as pending, then sent: kept whether or not the node takes it.
async fn keep_and_send(
    rpc: &Rpc,
    pending: &PendingTxs,
    signed: (&Eip1559, &Signature),
    record: PendingTx,
) -> Result<PendingTx, SdkError> {
    let (tx, sig) = signed;
    let raw = tx.signed(sig);
    let record = PendingTx {
        hash: keccak256(&raw),
        ..record
    };
    pending.record_signed(record.clone());
    match rpc.send_raw(&raw).await {
        Ok(_) => Ok(record),
        Err(error) => {
            if let RpcError::Rpc { .. } = error {
                // The node answered that it does not take it: its count says whether another took the nonce.
                let chain = record.intent.chain_id;
                pending.release_nonce(chain, record.from, record.nonce, Some(record.hash));
            }
            Err(SdkError::Unsent {
                hash: record.hash,
                error,
            })
        }
    }
}

/// Check 9: the main simulated at the latest block from the user (`eth_call`).
async fn simulate(rpc: &Rpc, main: &UnsignedTx) -> Result<(), SdkError> {
    match rpc
        .call(
            Some(main.from),
            main.to,
            &main.data,
            main.value,
            BlockRef::Latest,
        )
        .await
    {
        Ok(_) => Ok(()),
        Err(RpcError::Rpc { data, .. }) => Err(SdkError::Simulation(data)),
        Err(other) => Err(SdkError::Rpc(other)),
    }
}

/// A reset's group read at the latest block: the allowance the spender its calldata names holds from the sender, and
/// the amount of the approve after it (TRANSACTIONS 4, "Reset first": the reset right before its approve).
async fn group_at_latest(
    rpc: &Rpc,
    from: Address,
    reset: &UnsignedTx,
    approve: Option<&UnsignedTx>,
) -> Result<(U256, U256), SdkError> {
    let approved = |tx: &UnsignedTx| match decode_call(Target::Token, &tx.data) {
        Ok(Call::Approve { spender, amount }) => Ok((spender, amount)),
        _ => Err(SdkError::MissingFact("a reset's approve")),
    };
    let (spender, _) = approved(reset)?;
    let (_, amount) = approved(approve.ok_or(SdkError::MissingFact("a reset's approve"))?)?;
    let allowance = rpc
        .allowance(reset.to, from, spender, BlockRef::Latest)
        .await?;
    Ok((allowance, amount))
}

/// The approvals, each prepared, signed, kept and sent in turn, a token's group by its allowance at the latest block:
/// one it covers not at all, one at 0 its approve alone, one between its reset alone, the last approval sent, the rest
/// left for the build the client makes once it lands (TRANSACTIONS 4, "Reset first", "Approvals first").
async fn approvals<S: Signer>(
    rpc: &Rpc,
    signer: &S,
    pending: &PendingTxs,
    intent: &Intent,
    txs: &[&UnsignedTx],
) -> Result<Vec<PendingTx>, SdkError> {
    let from = intent.from;
    let mut sent = Vec::new();
    let mut txs = txs.iter().peekable();
    while let Some(tx) = txs.next() {
        let reset = tx.kind == TxKind::ApproveReset;
        if reset {
            let (allowance, amount) =
                group_at_latest(rpc, from, tx, txs.peek().copied().copied()).await?;
            if allowance >= amount {
                txs.next();
                continue;
            }
            if allowance.is_zero() {
                continue;
            }
        }
        let prepared = prepared(rpc, from, tx).await?;
        let (prepared, sig) = signed(signer, pending, prepared).await?;
        let record = PendingTx {
            hash: B256::ZERO,
            from,
            nonce: prepared.nonce,
            kind: tx.kind,
            entry: Entry::Other,
            intent: *intent,
            value: tx.value,
        };
        sent.push(keep_and_send(rpc, pending, (&prepared, &sig), record).await?);
        if reset {
            break;
        }
    }
    Ok(sent)
}

/// The approvals, then, when none was sent (every group covered, or none at all), the main.
async fn approvals_or_main<S: Signer>(
    rpc: &Rpc,
    signer: &S,
    pending: &PendingTxs,
    confirmation: &Confirmation,
    txs: &[UnsignedTx],
    entry: Entry,
) -> Result<Outcome, SdkError> {
    let approves: Vec<&UnsignedTx> = txs.iter().filter(|t| t.kind != TxKind::Main).collect();
    let sent = approvals(rpc, signer, pending, &confirmation.intent, &approves).await?;
    if !sent.is_empty() {
        return Ok(Outcome::Approvals(sent));
    }
    let main = txs.last().ok_or(SdkError::MissingFact("no main"))?;
    main_sent(rpc, signer, pending, confirmation, main, entry).await
}

/// The main, simulated and prepared, then under the confirmation reserved signed, kept and sent (TRANSACTIONS 5).
async fn main_sent<S: Signer>(
    rpc: &Rpc,
    signer: &S,
    pending: &PendingTxs,
    confirmation: &Confirmation,
    main: &UnsignedTx,
    entry: Entry,
) -> Result<Outcome, SdkError> {
    simulate(rpc, main).await?;
    let tx = prepared(rpc, confirmation.intent.from, main).await?;
    let reservation = confirmation.reserve()?;
    let (tx, sig) = match signed(signer, pending, tx).await {
        Ok(signed) => signed,
        Err(e) => {
            reservation.settle(&e);
            return Err(SdkError::Sign(e));
        }
    };
    reservation.spend();
    let record = PendingTx {
        hash: B256::ZERO,
        from: confirmation.intent.from,
        nonce: tx.nonce,
        kind: TxKind::Main,
        entry,
        intent: confirmation.intent,
        value: tx.value,
    };
    Ok(Outcome::Sent(Box::new(
        keep_and_send(rpc, pending, (&tx, &sig), record).await?,
    )))
}

/// Sends a build's transactions under a confirmation, as TRANSACTIONS 5 orders it, keeping each signed one in
/// `pending`.
pub async fn send<S: Signer>(
    rpc: &Rpc,
    signer: &S,
    confirmation: &Confirmation,
    facts: &Facts,
    txs: &[UnsignedTx],
    pending: &PendingTxs,
) -> Result<Outcome, SdkError> {
    let verified: Verified =
        verify_response(&confirmation.intent, &confirmation.bounds, facts, txs)?;
    if signer.address() != confirmation.intent.from {
        return Err(SdkError::MissingFact(
            "the signer is not the intent's sender",
        ));
    }
    let entry = Entry::of(&verified.main);
    approvals_or_main(rpc, signer, pending, confirmation, txs, entry).await
}

#[cfg(test)]
mod tests;
