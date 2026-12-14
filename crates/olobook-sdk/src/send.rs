//! Checking, simulating, signing and sending a build (TRANSACTIONS 4, 5; BACKEND_API 3.6, 4.1): the whole response
//! checked first (checks 1-8, `olobook_core::protocol::verify`, on facts the SDK read for itself); approvals sent on
//! their own, the main not simulated while one is outstanding (the client builds again once it lands); then the main
//! simulated on the SDK's own node (check 9), the confirmation reserved, signed, spent, sent. Only a definite refusal
//! of the wallet releases the confirmation. Every signed transaction is kept as pending from the moment it is signed,
//! its hash that of the signed bytes, so one the node did not take is still followed (BACKEND_API 4.1).

use alloy_primitives::{B256, U256, keccak256};
use olobook_core::protocol::verify::{Facts, TxKind, UnsignedTx, Verified, verify_response};

use crate::confirm::Confirmation;
use crate::error::{RpcError, SdkError};
use crate::pending::{Entry, PendingTx, PendingTxs};
use crate::rpc::{BlockRef, Rpc};
use crate::signer::{Eip1559, Signature, Signer};

/// What a send did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The main was signed and sent.
    Sent(Box<PendingTx>),
    /// The approvals were signed and sent; build again once they land (TRANSACTIONS 4, "No simulation yet").
    Approvals(Vec<PendingTx>),
}

/// A transaction as the node takes it: nonce, fees, a gas limit 20% over the estimate.
async fn prepared(
    rpc: &Rpc,
    from: alloy_primitives::Address,
    tx: &UnsignedTx,
    nonce: u64,
) -> Result<Eip1559, SdkError> {
    let gas = rpc.estimate_gas(from, tx.to, &tx.data, tx.value).await?;
    let (price, tip) = rpc.fees().await?;
    Ok(Eip1559 {
        chain_id: tx.chain_id,
        nonce,
        max_priority_fee_per_gas: tip,
        // A fee cap of twice the price: below u128::MAX for any price a node reports, saturating otherwise.
        max_fee_per_gas: price.saturating_mul(2).max(tip),
        // A gas limit 20% over the estimate: below u64::MAX for any block's gas.
        gas_limit: gas.saturating_add(gas / 5),
        to: tx.to,
        value: tx.value,
        data: tx.data.clone(),
    })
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
    pending.record(record.clone());
    match rpc.send_raw(&raw).await {
        Ok(_) => Ok(record),
        Err(error) => Err(SdkError::Unsent {
            hash: record.hash,
            error,
        }),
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

/// The approvals, each signed, kept and sent at the next nonce.
async fn approvals<S: Signer>(
    rpc: &Rpc,
    signer: &S,
    pending: &PendingTxs,
    confirmation: &Confirmation,
    txs: &[&UnsignedTx],
) -> Result<Outcome, SdkError> {
    let from = confirmation.intent.from;
    let mut nonce = rpc.nonce(from, BlockRef::Latest).await?;
    let mut sent = Vec::new();
    for tx in txs {
        let prepared = prepared(rpc, from, tx, nonce).await?;
        let sig = signer.sign_hash(prepared.signing_hash()).await?;
        let record = PendingTx {
            hash: B256::ZERO,
            from,
            nonce,
            kind: tx.kind,
            entry: Entry::Other,
            intent: confirmation.intent,
            value: tx.value,
        };
        sent.push(keep_and_send(rpc, pending, (&prepared, &sig), record).await?);
        // One nonce a transaction: below u64::MAX for any account.
        nonce = nonce.saturating_add(1);
    }
    Ok(Outcome::Approvals(sent))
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
    let from = confirmation.intent.from;
    if signer.address() != from {
        return Err(SdkError::MissingFact(
            "the signer is not the intent's sender",
        ));
    }
    let approves: Vec<&UnsignedTx> = txs.iter().filter(|t| t.kind != TxKind::Main).collect();
    if !approves.is_empty() {
        return approvals(rpc, signer, pending, confirmation, &approves).await;
    }
    let main = txs.last().ok_or(SdkError::MissingFact("no main"))?;
    simulate(rpc, main).await?;
    let nonce = rpc.nonce(from, BlockRef::Latest).await?;
    let reservation = confirmation.reserve()?;
    let tx = match prepared(rpc, from, main, nonce).await {
        Ok(tx) => tx,
        Err(e) => {
            // Nothing reached the wallet: the confirmation is as it was.
            reservation.settle(&crate::error::SignError::RefusedBeforeSigning(
                e.to_string(),
            ));
            return Err(e);
        }
    };
    let sig = match signer.sign_hash(tx.signing_hash()).await {
        Ok(sig) => sig,
        Err(e) => {
            reservation.settle(&e);
            return Err(SdkError::Sign(e));
        }
    };
    reservation.spend();
    let record = PendingTx {
        hash: B256::ZERO,
        from,
        nonce,
        kind: TxKind::Main,
        entry: Entry::of(&verified.main),
        intent: confirmation.intent,
        value: U256::ZERO.max(tx.value),
    };
    Ok(Outcome::Sent(Box::new(
        keep_and_send(rpc, pending, (&tx, &sig), record).await?,
    )))
}
