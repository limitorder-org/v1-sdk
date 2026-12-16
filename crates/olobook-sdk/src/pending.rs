//! Pending transactions, on the client (BACKEND_API 4.1: PENDING_TX, FAILED, MINED, DROPPED): every transaction the
//! wallet signed is kept from the moment it is signed, its hash, nonce and the build's intent, whether or not the node
//! took it; and a transaction's result per entry (4.2, [`outcome`], and [`result`] with the facts it reads on the
//! node).

mod outcome;

pub use outcome::{
    Entry, Order, OrderId, OrderStatus, Outcome, SubResult, TakeAmount, TakeFills, deposit_ids,
    outcome, outcome_with,
};

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use alloy_primitives::{Address, B256, U256};
use olobook_core::protocol::intent::Intent;
use olobook_core::protocol::verify::TxKind;

use crate::error::RpcError;
use crate::rpc::{BlockRef, Receipt, Rpc};

/// A signed transaction, kept on the device (BACKEND_API 4.1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingTx {
    /// Its hash: keccak256 of the signed bytes.
    pub hash: B256,
    /// Its sender.
    pub from: Address,
    /// Its nonce.
    pub nonce: u64,
    /// An approval or the main.
    pub kind: TxKind,
    /// The entry it called (`Other` for an approval).
    pub entry: Entry,
    /// The build's intent.
    pub intent: Intent,
    /// Its value.
    pub value: U256,
}

/// The transactions this SDK signed and still follows.
#[derive(Debug, Default)]
pub struct PendingTxs {
    inner: Mutex<Vec<PendingTx>>,
}

impl PendingTxs {
    /// None yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// A transaction signed: kept until forgotten.
    pub fn record(&self, tx: PendingTx) {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(tx);
    }

    /// Every transaction kept, in signing order.
    pub fn all(&self) -> Vec<PendingTx> {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Forgets a transaction (its result read, or the user dismissed it).
    pub fn forget(&self, hash: B256) {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|tx| tx.hash != hash);
    }
}

/// Where a transaction stands (BACKEND_API 4.1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    /// No receipt yet.
    Pending,
    /// A receipt with status 0.
    Failed(Receipt),
    /// A receipt with status 1.
    Mined(Receipt),
    /// No receipt, and the sender's nonce at the head is past it: it can never land.
    Dropped,
}

fn of_receipt(r: Receipt) -> Status {
    if r.success {
        Status::Mined(r)
    } else {
        Status::Failed(r)
    }
}

/// The transaction's status now (a receipt a reorg removed reads as pending again). A nonce past the transaction's is
/// read before its receipt is read again: a transaction mined between the two reads is mined, not dropped.
pub async fn status(rpc: &Rpc, tx: &PendingTx) -> Result<Status, RpcError> {
    if let Some(r) = rpc.receipt(tx.hash).await? {
        return Ok(of_receipt(r));
    }
    if rpc.nonce(tx.from, BlockRef::Latest).await? <= tx.nonce {
        return Ok(Status::Pending);
    }
    Ok(match rpc.receipt(tx.hash).await? {
        Some(r) => of_receipt(r),
        None => Status::Dropped,
    })
}

/// A mined transaction's result (BACKEND_API 4.2), the token ids a deposit through a clone names read on the SDK's own
/// node: the book's `tokenAddr(id)` at the receipt's block, by its hash ([`outcome_with`]).
pub async fn result(
    rpc: &Rpc,
    tx: &PendingTx,
    book: Address,
    router: Address,
    receipt: &Receipt,
) -> Result<Outcome, RpcError> {
    let mut tokens = BTreeMap::new();
    for id in deposit_ids(tx, book, receipt) {
        let at = BlockRef::Hash(receipt.block_hash);
        tokens.insert(id, rpc.token_addr(book, id.0, at).await?);
    }
    Ok(outcome_with(tx, book, router, receipt, &tokens))
}
