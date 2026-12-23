//! Pending transactions, on the client (BACKEND_API 4.1: PENDING_TX, FAILED, MINED, DROPPED): every transaction the
//! wallet signed is kept from the moment it is signed, its hash, nonce and the build's intent, whether or not the node
//! took it; the nonces handed to a wallet, held until the node counts them or they are given back (`crate::send`, the
//! nonces); and a transaction's result per entry (4.2, [`outcome`], and [`result`] with the facts it reads on the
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

/// The transactions this SDK signed and still follows, and the nonces it handed to a wallet: the sends through one
/// `PendingTxs` never hand two transactions of one sender on one chain the same nonce (`crate::send`, the nonces).
#[derive(Debug, Default)]
pub struct PendingTxs {
    inner: Mutex<Vec<PendingTx>>,
    nonces: Mutex<BTreeMap<(u64, Address), Nonces>>,
}

/// A sender's nonces on a chain: the highest count of its transactions the node gave, below which none is handed out,
/// and those handed out at or above it, each held by its signed transaction's hash, or by none while the wallet has it.
#[derive(Debug, Default)]
struct Nonces {
    floor: u64,
    held: BTreeMap<u64, Option<B256>>,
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

    /// Forgets a transaction (its result read, or the user dismissed it) and gives back the nonce it holds. No status
    /// proves that a transaction the node did not say it took will not land: forgotten, its nonce goes to a later
    /// transaction of its sender, and the two replace each other if both reach a node.
    pub fn forget(&self, hash: B256) {
        let mut txs = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        for tx in txs.iter().filter(|tx| tx.hash == hash) {
            self.release_nonce(tx.intent.chain_id, tx.from, tx.nonce, Some(hash));
        }
        txs.retain(|tx| tx.hash != hash);
    }

    /// The nonce a transaction of `from` on `chain` goes to the wallet at, held from now on by none: the lowest at or
    /// above both `counted`, the node's count of the sender's transactions (its pool's included), and every count the
    /// node gave before, that is not held. Those below are let go: the node counted them.
    pub(crate) fn take_nonce(&self, chain: u64, from: Address, counted: u64) -> u64 {
        let mut nonces = self.nonces.lock().unwrap_or_else(PoisonError::into_inner);
        let sender = nonces.entry((chain, from)).or_default();
        sender.floor = sender.floor.max(counted);
        sender.held = sender.held.split_off(&sender.floor);
        let mut nonce = sender.floor;
        for taken in sender.held.keys() {
            if *taken != nonce {
                break;
            }
            // One nonce a transaction: below u64::MAX for any account.
            nonce = nonce.saturating_add(1);
        }
        sender.held.insert(nonce, None);
        nonce
    }

    /// A transaction signed at a nonce taken for it: kept until forgotten, and its nonce held by its hash.
    pub(crate) fn record_signed(&self, tx: PendingTx) {
        let mut nonces = self.nonces.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(holder) = nonces
            .get_mut(&(tx.intent.chain_id, tx.from))
            .and_then(|sender| sender.held.get_mut(&tx.nonce))
        {
            *holder = Some(tx.hash);
        }
        drop(nonces);
        self.record(tx);
    }

    /// Gives back a nonce, if `holder` still holds it: the hash of the signed transaction that does, or none for one
    /// the wallet signed nothing at.
    pub(crate) fn release_nonce(
        &self,
        chain: u64,
        from: Address,
        nonce: u64,
        holder: Option<B256>,
    ) {
        let mut nonces = self.nonces.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(sender) = nonces.get_mut(&(chain, from))
            && sender.held.get(&nonce) == Some(&holder)
        {
            sender.held.remove(&nonce);
        }
    }
}

/// Where a transaction stands (BACKEND_API 4.1).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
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
