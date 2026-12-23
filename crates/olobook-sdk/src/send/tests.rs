//! A send against its cancellation and against other sends (TRANSACTIONS 5, "One confirmation, one main transaction";
//! the module's nonces, the SDK's own rule): a node that mines nothing, whose answers a test can hold, and a wallet that
//! keeps what it is handed and answers as the test says, held too when the test says.

mod node;
mod resets;

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use alloy_primitives::{Address, U256};
use olobook_core::protocol::ids::MarketId;
use olobook_core::protocol::intent::{
    Action, Amount, ApprovalMode, ConfirmedBounds, Funding, OrderType, Side,
};
use tokio::sync::{Semaphore, watch};
use tokio::task::JoinHandle;

use olobook_core::protocol::calls::{Call, encode_call};

use super::*;
use crate::confirm::State;
use crate::signer::LocalSigner;
use node::{COUNTED, Node};

/// The longest a test waits for anything.
const WAIT: Duration = Duration::from_secs(10);

/// What the wallet answers.
#[derive(Clone, Copy, Debug)]
enum Answer {
    Sign,
    Reject,
    Refuse,
    Unknown,
}

/// A wallet of a local key: it keeps every transaction it is handed, waits for the test while it is held, then
/// answers the next of its answers (a signature once none is left).
struct Wallet {
    key: LocalSigner,
    answers: Mutex<VecDeque<Answer>>,
    gate: Semaphore,
    handed: watch::Sender<Vec<Eip1559>>,
}

impl Wallet {
    fn new(key: u8, held: bool, answers: &[Answer]) -> Arc<Self> {
        Arc::new(Self {
            key: LocalSigner::from_bytes([key; 32]).unwrap(),
            answers: Mutex::new(answers.iter().copied().collect()),
            gate: Semaphore::new(if held { 0 } else { Semaphore::MAX_PERMITS }),
            handed: watch::Sender::new(Vec::new()),
        })
    }

    fn open(&self) {
        self.gate.add_permits(Semaphore::MAX_PERMITS / 2);
    }

    /// Lets `n` more transactions through, holding the ones after.
    fn pass(&self, n: usize) {
        self.gate.add_permits(n);
    }

    /// The nonces of the transactions it was handed, in order.
    fn nonces(&self) -> Vec<u64> {
        self.handed.borrow().iter().map(|tx| tx.nonce).collect()
    }

    /// Once it has been handed `n` transactions, within [`WAIT`].
    async fn handed(&self, n: usize) {
        let mut handed = self.handed.subscribe();
        let reached = handed.wait_for(|txs| txs.len() >= n);
        tokio::time::timeout(WAIT, reached).await.unwrap().unwrap();
    }
}

impl Signer for Wallet {
    fn address(&self) -> Address {
        self.key.address()
    }

    async fn sign_transaction(&self, tx: &Eip1559) -> Result<Signature, SignError> {
        self.handed.send_modify(|txs| txs.push(tx.clone()));
        self.gate.acquire().await.unwrap().forget();
        let answer = self.answers.lock().unwrap().pop_front();
        match answer.unwrap_or(Answer::Sign) {
            Answer::Sign => self.key.sign_transaction(tx).await,
            Answer::Reject => Err(SignError::Rejected),
            Answer::Refuse => Err(SignError::RefusedBeforeSigning("locked".into())),
            Answer::Unknown => Err(SignError::Unknown("no answer".into())),
        }
    }
}

fn intent(chain_id: u64, from: Address) -> Intent {
    Intent {
        chain_id,
        from,
        market: MarketId(1),
        action: Action::Order {
            side: Side::Buy,
            order_type: OrderType::Market,
            time_in_force: None,
            amount: Amount::Quantity(U256::from(1u8)),
        },
        funding: Funding::Wallet,
        via: None,
        release: None,
        approval: ApprovalMode::Exact,
        native_in: false,
        native_out: false,
        recipient: None,
        max_flips: None,
    }
}

/// A confirmation of its own for `wallet`'s main on `chain_id`.
fn confirmed(chain_id: u64, wallet: &Wallet) -> Confirmation {
    Confirmation::new(
        intent(chain_id, wallet.address()),
        ConfirmedBounds::default(),
    )
}

fn unsigned(kind: TxKind, intent: &Intent) -> UnsignedTx {
    UnsignedTx {
        kind,
        chain_id: intent.chain_id,
        from: intent.from,
        to: Address::repeat_byte(0xb0),
        value: U256::ZERO,
        data: vec![0x01],
    }
}

type Sending = JoinHandle<Result<Outcome, SdkError>>;

/// The node, a client of it, and the transactions the sends keep.
struct Ctx {
    node: Node,
    rpc: Rpc,
    pending: Arc<PendingTxs>,
}

impl Ctx {
    async fn new() -> Self {
        let node = Node::start().await;
        let rpc = Rpc::new(node.url.clone()).unwrap();
        Self {
            node,
            rpc,
            pending: Arc::new(PendingTxs::new()),
        }
    }

    /// `confirmation`'s main sent by `wallet` in a task of its own.
    fn main(&self, wallet: &Arc<Wallet>, confirmation: &Confirmation) -> Sending {
        let (rpc, pending) = (self.rpc.clone(), Arc::clone(&self.pending));
        let (wallet, confirmation) = (Arc::clone(wallet), confirmation.clone());
        tokio::spawn(async move {
            let main = unsigned(TxKind::Main, &confirmation.intent);
            main_sent(&rpc, &*wallet, &pending, &confirmation, &main, Entry::Other).await
        })
    }

    /// Two approves of `wallet`'s on `chain_id`, the base token's and the quote token's, sent in a task of their own.
    fn approvals(&self, wallet: &Arc<Wallet>, chain_id: u64) -> Sending {
        let (rpc, pending, wallet) = (
            self.rpc.clone(),
            Arc::clone(&self.pending),
            Arc::clone(wallet),
        );
        tokio::spawn(async move {
            let intent = intent(chain_id, wallet.address());
            let base = unsigned(TxKind::Approve, &intent);
            let quote = unsigned(TxKind::Approve, &intent);
            approvals(&rpc, &*wallet, &pending, &intent, &[&base, &quote])
                .await
                .map(Outcome::Approvals)
        })
    }

    /// `txs`, approvals of `wallet`'s on chain 1, sent.
    async fn approved(&self, wallet: &Wallet, txs: &[UnsignedTx]) -> Vec<(TxKind, u64)> {
        let intent = intent(1, wallet.address());
        let txs: Vec<&UnsignedTx> = txs.iter().collect();
        match approvals(&self.rpc, wallet, &self.pending, &intent, &txs).await {
            Ok(sent) => sent.iter().map(|tx| (tx.kind, tx.nonce)).collect(),
            other => panic!("approvals: {other:?}"),
        }
    }
}

/// What a send ended with, within [`WAIT`].
async fn ended(sending: Sending) -> Result<Outcome, SdkError> {
    tokio::time::timeout(WAIT, sending).await.unwrap().unwrap()
}

/// The nonces of what a send sent.
async fn sent(sending: Sending) -> Vec<u64> {
    match ended(sending).await.unwrap() {
        Outcome::Sent(tx) => vec![tx.nonce],
        Outcome::Approvals(txs) => txs.iter().map(|tx| tx.nonce).collect(),
    }
}

/// A send dropped where it waits.
async fn dropped(sending: Sending) {
    sending.abort();
    assert!(sending.await.unwrap_err().is_cancelled());
}

/// Spec: the module's nonces (the lowest at or above the node's count that the `PendingTxs` holds for no other; held
/// while the node does not count it); the node counts COUNTED whatever it is sent
#[tokio::test]
async fn independent_sends_of_one_sender_take_the_next_nonces_in_turn() {
    let ctx = Ctx::new().await;
    let wallet = Wallet::new(0x11, false, &[]);
    assert_eq!(
        sent(ctx.main(&wallet, &confirmed(1, &wallet))).await,
        [COUNTED]
    );
    assert_eq!(
        sent(ctx.main(&wallet, &confirmed(1, &wallet))).await,
        [COUNTED + 1]
    );
    assert_eq!(
        sent(ctx.approvals(&wallet, 1)).await,
        [COUNTED + 2, COUNTED + 3]
    );
    let kept: Vec<u64> = ctx.pending.all().iter().map(|tx| tx.nonce).collect();
    assert_eq!(kept, [COUNTED, COUNTED + 1, COUNTED + 2, COUNTED + 3]);
}

/// Spec: the module's nonces (the node's count of the sender's transactions, its pool's included, at `pending`: a
/// transaction another wallet put in the pool is counted, though no block holds it)
#[tokio::test]
async fn a_transaction_another_wallet_pooled_is_counted() {
    let ctx = Ctx::new().await;
    let wallet = Wallet::new(0x11, false, &[]);
    ctx.node.pool(1);
    assert_eq!(
        sent(ctx.main(&wallet, &confirmed(1, &wallet))).await,
        [COUNTED + 1]
    );
    assert_eq!(
        sent(ctx.approvals(&wallet, 1)).await,
        [COUNTED + 2, COUNTED + 3]
    );
}

/// Spec: the module's nonces (a held nonce the node counts is let go; the next is the lowest not held at or above the
/// node's count): the node comes to count the first of two held nonces, and the next send takes the one after both
#[tokio::test]
async fn a_held_nonce_the_node_counts_is_let_go() {
    let ctx = Ctx::new().await;
    let wallet = Wallet::new(0x11, false, &[]);
    let waiting = Wallet::new(0x11, true, &[]);
    assert_eq!(
        sent(ctx.main(&wallet, &confirmed(1, &wallet))).await,
        [COUNTED]
    );
    let second = ctx.main(&waiting, &confirmed(1, &waiting));
    waiting.handed(1).await;
    ctx.node.pool(1);
    assert_eq!(
        sent(ctx.main(&wallet, &confirmed(1, &wallet))).await,
        [COUNTED + 2]
    );
    waiting.open();
    assert_eq!(sent(second).await, [COUNTED + 1]);
}

/// Spec: the module's nonces (sends through one `PendingTxs` never hand two transactions of one sender on one chain
/// the same nonce; an approval takes its nonce as it goes to the wallet, after the one before it); each round holds the
/// three sends' first estimates until all three wait there, then lets them race to their nonces
#[tokio::test(flavor = "multi_thread")]
async fn independent_sends_at_once_take_distinct_nonces() {
    for round in 0..50 {
        let ctx = Ctx::new().await;
        let wallet = Wallet::new(0x11, false, &[]);
        ctx.node.hold("eth_estimateGas", 0);
        let a = ctx.main(&wallet, &confirmed(1, &wallet));
        let b = ctx.main(&wallet, &confirmed(1, &wallet));
        let group = ctx.approvals(&wallet, 1);
        ctx.node.arrived("eth_estimateGas", 3).await;
        ctx.node.release("eth_estimateGas");
        let (a, b, group) = (sent(a).await, sent(b).await, sent(group).await);
        assert!(group[0] < group[1], "round {round}: {group:?}");
        let mut all = [a, b, group].concat();
        all.sort_unstable();
        assert_eq!(
            all,
            [COUNTED, COUNTED + 1, COUNTED + 2, COUNTED + 3],
            "round {round}"
        );
    }
}

/// Spec: the module's nonces (by chain and sender; no lock is held while a wallet has a transaction): while one main
/// of a sender waits in its wallet, another sender, the same sender on another chain, and the same sender's next main
/// each go through to their node's count or the next nonce
#[tokio::test(flavor = "multi_thread")]
async fn senders_and_chains_take_their_own_nonces_without_waiting() {
    let ctx = Ctx::new().await;
    let waiting = Wallet::new(0x11, true, &[]);
    let same_sender = Wallet::new(0x11, false, &[]);
    let other = Wallet::new(0x22, false, &[]);
    let first = ctx.main(&waiting, &confirmed(1, &waiting));
    waiting.handed(1).await;
    assert_eq!(
        sent(ctx.main(&other, &confirmed(1, &other))).await,
        [COUNTED]
    );
    assert_eq!(
        sent(ctx.main(&same_sender, &confirmed(2, &same_sender))).await,
        [COUNTED]
    );
    assert_eq!(
        sent(ctx.main(&same_sender, &confirmed(1, &same_sender))).await,
        [COUNTED + 1]
    );
    waiting.open();
    assert_eq!(sent(first).await, [COUNTED]);
}

/// Spec: TRANSACTIONS 5 ("Release": only a definite refusal returns the confirmation to unspent, the user's 4001 or a
/// refusal before signing); the module's nonces (a definite refusal gives the nonce back)
#[tokio::test]
async fn a_definite_refusal_gives_back_the_confirmation_and_the_nonce() {
    for refusal in [Answer::Reject, Answer::Refuse] {
        let ctx = Ctx::new().await;
        let wallet = Wallet::new(0x11, false, &[refusal]);
        let confirmation = confirmed(1, &wallet);
        let refused = ended(ctx.main(&wallet, &confirmation)).await;
        assert!(
            matches!(refused, Err(SdkError::Sign(e)) if e.is_refusal()),
            "{refusal:?}"
        );
        assert_eq!(confirmation.state(), State::Unspent);
        assert_eq!(sent(ctx.main(&wallet, &confirmation)).await, [COUNTED]);
        assert_eq!(wallet.nonces(), [COUNTED, COUNTED]);
    }
}

/// Spec: the module's nonces (an approval's nonce is taken as it goes to the wallet; a definite refusal gives it back,
/// the ones signed before it stay taken)
#[tokio::test]
async fn an_approval_refused_gives_back_its_nonce_alone() {
    let ctx = Ctx::new().await;
    let wallet = Wallet::new(0x11, false, &[Answer::Sign, Answer::Reject]);
    let refused = ended(ctx.approvals(&wallet, 1)).await;
    assert!(matches!(refused, Err(SdkError::Sign(SignError::Rejected))));
    assert_eq!(ctx.pending.all().len(), 1);
    assert_eq!(
        sent(ctx.approvals(&wallet, 1)).await,
        [COUNTED + 1, COUNTED + 2]
    );
    assert_eq!(
        wallet.nonces(),
        [COUNTED, COUNTED + 1, COUNTED + 1, COUNTED + 2]
    );
}

/// Spec: TRANSACTIONS 5 ("Release": any other outcome makes the confirmation spent, the wallet may have signed); the
/// module's nonces (an outcome of the signer without a signature gives the nonce back: the SDK sends what is signed,
/// never the signer, and holds no signature to send)
#[tokio::test]
async fn an_unknown_outcome_spends_the_confirmation_and_gives_the_nonce_back() {
    let ctx = Ctx::new().await;
    let wallet = Wallet::new(0x11, false, &[Answer::Unknown]);
    let confirmation = confirmed(1, &wallet);
    let unknown = ended(ctx.main(&wallet, &confirmation)).await;
    assert!(matches!(
        unknown,
        Err(SdkError::Sign(SignError::Unknown(_)))
    ));
    assert_eq!(confirmation.state(), State::Spent);
    let again = ended(ctx.main(&wallet, &confirmation)).await;
    assert!(matches!(again, Err(SdkError::Confirmation("spent"))));
    assert_eq!(
        sent(ctx.main(&wallet, &confirmed(1, &wallet))).await,
        [COUNTED]
    );
    assert_eq!(wallet.nonces(), [COUNTED, COUNTED]);
}

/// Spec: BACKEND_API 4.1 (a signed transaction is kept as pending whether or not the node took it); the module's
/// nonces (a node's answer refusing a transaction gives its nonce back; forgetting the transaction later lets go of
/// nothing another holds)
#[tokio::test]
async fn a_transaction_the_node_refused_gives_its_nonce_back() {
    let ctx = Ctx::new().await;
    let wallet = Wallet::new(0x11, false, &[]);
    ctx.node.refuse_transactions(true);
    let confirmation = confirmed(1, &wallet);
    let refused = ended(ctx.main(&wallet, &confirmation)).await;
    let Err(SdkError::Unsent {
        hash,
        error: RpcError::Rpc { .. },
    }) = refused
    else {
        panic!("a send the node refused: {refused:?}");
    };
    assert_eq!(confirmation.state(), State::Spent);
    assert_eq!(ctx.pending.all()[0].hash, hash);
    ctx.node.refuse_transactions(false);
    // Another transaction, not the same bytes signed again, takes the nonce given back.
    ctx.node.allow(0);
    let other = [approve(TxKind::Approve, &confirmation.intent, 10)];
    assert_eq!(
        ctx.approved(&wallet, &other).await,
        [(TxKind::Approve, COUNTED)]
    );
    ctx.pending.forget(hash);
    assert_eq!(
        sent(ctx.main(&wallet, &confirmed(1, &wallet))).await,
        [COUNTED + 1]
    );
}

/// Spec: BACKEND_API 4.1 (a signed transaction is kept as pending whether or not the node took it); the module's
/// nonces (a broadcast whose outcome is unknown keeps its nonce, which no status proves free; forgetting the transaction
/// lets it go, and a later transaction at it and this one replace each other if both reach a node)
#[tokio::test]
async fn a_broadcast_that_timed_out_keeps_its_nonce_until_it_is_forgotten() {
    let ctx = Ctx::new().await;
    let wallet = Wallet::new(0x11, false, &[]);
    ctx.node.hold("eth_sendRawTransaction", 0);
    let timeouts = crate::rpc::Timeouts {
        request: Duration::from_millis(300),
        ..crate::rpc::Timeouts::default()
    };
    let rpc = ctx.rpc.with_timeouts(timeouts).unwrap();
    let late = confirmed(1, &wallet);
    let main = unsigned(TxKind::Main, &late.intent);
    let unsent = main_sent(&rpc, &*wallet, &ctx.pending, &late, &main, Entry::Other).await;
    let Err(SdkError::Unsent {
        hash,
        error: RpcError::Timeout { .. },
    }) = unsent
    else {
        panic!("a send past the request's limit: {unsent:?}");
    };
    ctx.node.release("eth_sendRawTransaction");
    assert_eq!(
        sent(ctx.main(&wallet, &confirmed(1, &wallet))).await,
        [COUNTED + 1]
    );
    ctx.pending.forget(hash);
    assert_eq!(
        sent(ctx.main(&wallet, &confirmed(1, &wallet))).await,
        [COUNTED]
    );
    assert_eq!(
        sent(ctx.main(&wallet, &confirmed(1, &wallet))).await,
        [COUNTED + 2]
    );
}

/// Spec: TRANSACTIONS 5 ("Reserve": after every check and before the main is handed to the wallet; a build whose main
/// was never handed to the wallet leaves the confirmation as it was); the module's order (every read of the node before
/// the reservation and the nonce): a send dropped while the node holds its simulation, its estimate, its fees or its
/// nonce count
#[tokio::test]
async fn a_send_dropped_before_the_wallet_reserved_nothing_and_took_no_nonce() {
    for method in [
        "eth_call",
        "eth_estimateGas",
        "eth_gasPrice",
        "eth_getTransactionCount",
    ] {
        let ctx = Ctx::new().await;
        let wallet = Wallet::new(0x11, false, &[]);
        let confirmation = confirmed(1, &wallet);
        ctx.node.hold(method, 0);
        let sending = ctx.main(&wallet, &confirmation);
        ctx.node.arrived(method, 1).await;
        dropped(sending).await;
        assert_eq!(confirmation.state(), State::Unspent, "{method}");
        assert!(wallet.nonces().is_empty(), "{method}");
        ctx.node.release(method);
        assert_eq!(
            sent(ctx.main(&wallet, &confirmation)).await,
            [COUNTED],
            "{method}"
        );
        assert_eq!(wallet.nonces(), [COUNTED], "{method}");
    }
}

/// Spec: TRANSACTIONS 5 ("Release": any other outcome makes it spent, the wallet may have signed); the module's order
/// (nothing waits between the reservation and the wallet, so the first point a send can be dropped at after the
/// reservation is the wallet's) and nonces (a send dropped while the signer has it holds no signature: its nonce is
/// given back): a send dropped while the wallet has its main
#[tokio::test]
async fn a_send_dropped_while_the_wallet_has_the_main_spends_the_confirmation_and_gives_the_nonce_back()
 {
    let ctx = Ctx::new().await;
    let wallet = Wallet::new(0x11, true, &[]);
    let confirmation = confirmed(1, &wallet);
    let sending = ctx.main(&wallet, &confirmation);
    wallet.handed(1).await;
    dropped(sending).await;
    assert_eq!(confirmation.state(), State::Spent);
    wallet.open();
    let again = ended(ctx.main(&wallet, &confirmation)).await;
    assert!(matches!(again, Err(SdkError::Confirmation("spent"))));
    assert_eq!(
        sent(ctx.main(&wallet, &confirmed(1, &wallet))).await,
        [COUNTED]
    );
    assert_eq!(wallet.nonces(), [COUNTED, COUNTED]);
}

/// Spec: TRANSACTIONS 5 ("Spend": a signature spends the confirmation); BACKEND_API 4.1 (a signed transaction is kept
/// from the moment it is signed, whether or not the node took it): a send dropped while the node holds its signed main,
/// and one whose node does not answer within the request's limit
#[tokio::test]
async fn a_signed_main_is_kept_and_spent_whether_or_not_it_was_sent() {
    let ctx = Ctx::new().await;
    let wallet = Wallet::new(0x11, false, &[]);
    ctx.node.hold("eth_sendRawTransaction", 0);
    let dropped_one = confirmed(1, &wallet);
    let sending = ctx.main(&wallet, &dropped_one);
    ctx.node.arrived("eth_sendRawTransaction", 1).await;
    dropped(sending).await;
    let timeouts = crate::rpc::Timeouts {
        request: Duration::from_millis(300),
        ..crate::rpc::Timeouts::default()
    };
    let rpc = ctx.rpc.with_timeouts(timeouts).unwrap();
    let timed_out = confirmed(1, &wallet);
    let main = unsigned(TxKind::Main, &timed_out.intent);
    let unsent = main_sent(
        &rpc,
        &*wallet,
        &ctx.pending,
        &timed_out,
        &main,
        Entry::Other,
    )
    .await;
    let Err(SdkError::Unsent {
        hash,
        error: RpcError::Timeout { .. },
    }) = unsent
    else {
        panic!("a send past the request's limit: {unsent:?}");
    };
    for confirmation in [&dropped_one, &timed_out] {
        assert_eq!(confirmation.state(), State::Spent);
        let again = ended(ctx.main(&wallet, confirmation)).await;
        assert!(matches!(again, Err(SdkError::Confirmation("spent"))));
    }
    let kept: Vec<(u64, B256)> = ctx
        .pending
        .all()
        .iter()
        .map(|tx| (tx.nonce, tx.hash))
        .collect();
    assert_eq!(kept[1], (COUNTED + 1, hash));
    assert_eq!(
        kept.iter().map(|k| k.0).collect::<Vec<_>>(),
        [COUNTED, COUNTED + 1]
    );
    assert_eq!(wallet.nonces(), [COUNTED, COUNTED + 1]);
}

/// Spec: TRANSACTIONS 5 ("at most one main per confirmation ever reaches a signature, however many builds run at
/// once"; "Reserve": a main that finds it reserved or spent is refused); each round holds both sends' estimates until
/// both wait there, then lets them race to the reservation
#[tokio::test(flavor = "multi_thread")]
async fn one_confirmation_sent_twice_at_once_reaches_the_wallet_once() {
    for round in 0..50 {
        let ctx = Ctx::new().await;
        let wallet = Wallet::new(0x11, false, &[]);
        let confirmation = confirmed(1, &wallet);
        ctx.node.hold("eth_estimateGas", 0);
        let (a, b) = (
            ctx.main(&wallet, &confirmation),
            ctx.main(&wallet, &confirmation),
        );
        ctx.node.arrived("eth_estimateGas", 2).await;
        ctx.node.release("eth_estimateGas");
        let (a, b) = (ended(a).await, ended(b).await);
        let refused = |r: &Result<Outcome, SdkError>| matches!(r, Err(SdkError::Confirmation(_)));
        assert!(
            matches!((&a, &b), (Ok(Outcome::Sent(_)), r) | (r, Ok(Outcome::Sent(_))) if refused(r)),
            "round {round}: {a:?} {b:?}"
        );
        assert_eq!(wallet.nonces(), [COUNTED], "round {round}");
    }
}

/// Spec: the module's order and nonces for approvals (each read of the node before its nonce is taken; a drop while
/// the signer has one holds no signature, and gives its nonce back): a send dropped while the node holds its second
/// approval's estimate, and one dropped while the wallet has its first approval
#[tokio::test]
async fn an_approval_dropped_before_or_in_its_wallet_gives_its_nonce_back() {
    let ctx = Ctx::new().await;
    let wallet = Wallet::new(0x11, false, &[]);
    ctx.node.hold("eth_estimateGas", 1);
    let sending = ctx.approvals(&wallet, 1);
    ctx.node.arrived("eth_estimateGas", 2).await;
    dropped(sending).await;
    assert_eq!(wallet.nonces(), [COUNTED]);
    ctx.node.release("eth_estimateGas");
    let waiting = Wallet::new(0x11, true, &[]);
    let sending = ctx.approvals(&waiting, 1);
    waiting.handed(1).await;
    dropped(sending).await;
    assert_eq!(waiting.nonces(), [COUNTED + 1]);
    assert_eq!(
        sent(ctx.approvals(&wallet, 1)).await,
        [COUNTED + 1, COUNTED + 2]
    );
}

/// Spec: the module's nonces (each transaction takes its nonce as it goes to the wallet, after the one before it):
/// A's approvals, B's main while A's approve is with the wallet, then A's main; each intent's approvals take nonces
/// below its own main, and no two transactions one
#[tokio::test]
async fn interleaved_intents_of_one_sender_keep_each_approval_below_its_main() {
    let ctx = Ctx::new().await;
    let a = Wallet::new(0x11, true, &[]);
    let b = Wallet::new(0x11, false, &[]);
    a.pass(1);
    let a_approvals = ctx.approvals(&a, 1);
    a.handed(2).await;
    let b_main = sent(ctx.main(&b, &confirmed(1, &b))).await;
    a.open();
    let a_approvals = sent(a_approvals).await;
    let a_main = sent(ctx.main(&a, &confirmed(1, &a))).await;
    assert_eq!(
        (a_approvals.clone(), b_main.clone(), a_main.clone()),
        (
            vec![COUNTED, COUNTED + 1],
            vec![COUNTED + 2],
            vec![COUNTED + 3]
        )
    );
    assert!(a_approvals.iter().all(|n| *n < a_main[0]));
}

/// Spec: the module's nonces (a definite refusal gives the nonce back, and the sender's next transaction takes it; no
/// gap is filled by itself): A's approve is refused while B's main holds the nonce above it, and the next main takes
/// the gap, the one after it the nonce above B's
#[tokio::test]
async fn the_gap_a_refused_approval_leaves_is_taken_by_the_next_transaction() {
    let ctx = Ctx::new().await;
    let a = Wallet::new(0x11, true, &[Answer::Sign, Answer::Reject]);
    let b = Wallet::new(0x11, false, &[]);
    a.pass(1);
    let a_approvals = ctx.approvals(&a, 1);
    a.handed(2).await;
    assert_eq!(sent(ctx.main(&b, &confirmed(1, &b))).await, [COUNTED + 2]);
    a.open();
    let refused = ended(a_approvals).await;
    assert!(matches!(refused, Err(SdkError::Sign(SignError::Rejected))));
    assert_eq!(a.nonces(), [COUNTED, COUNTED + 1]);
    assert_eq!(sent(ctx.main(&b, &confirmed(1, &b))).await, [COUNTED + 1]);
    assert_eq!(sent(ctx.main(&b, &confirmed(1, &b))).await, [COUNTED + 3]);
}

/// Spec: the module's nonces (no nonce below the highest count the node gave is handed out, though a later count is
/// lower, a node behind the one before at the same address): counts of 5, 6, then 5 again
#[tokio::test]
async fn a_lower_count_from_the_node_hands_out_no_nonce_below_the_highest() {
    let ctx = Ctx::new().await;
    let wallet = Wallet::new(0x11, false, &[]);
    assert_eq!(
        sent(ctx.main(&wallet, &confirmed(1, &wallet))).await,
        [COUNTED]
    );
    ctx.node.pool(1);
    assert_eq!(
        sent(ctx.main(&wallet, &confirmed(1, &wallet))).await,
        [COUNTED + 1]
    );
    ctx.node.pool(0);
    assert_eq!(
        sent(ctx.main(&wallet, &confirmed(1, &wallet))).await,
        [COUNTED + 2]
    );
    assert_eq!(wallet.nonces(), [COUNTED, COUNTED + 1, COUNTED + 2]);
}

/// The spender the reset tests' approvals name.
const SPENDER: Address = Address::repeat_byte(0x5e);

/// An `approve(SPENDER, amount)` of `kind` from `intent`'s sender.
fn approve(kind: TxKind, intent: &Intent, amount: u64) -> UnsignedTx {
    let call = Call::Approve {
        spender: SPENDER,
        amount: U256::from(amount),
    };
    UnsignedTx {
        data: encode_call(&call).unwrap(),
        ..unsigned(kind, intent)
    }
}

/// Spec: TRANSACTIONS 3, "Flips" (the most gas one transaction may use: 16,777,216 on Ethereum, Base and BSC,
/// 32,000,000 on Robinhood Chain); the module's limit, 20% over the estimate: held to the chain's most, never under the
/// estimate, and without a most on a chain the document names none for
#[test]
fn a_gas_limit_stays_within_what_the_chain_takes() {
    for (chain_id, most) in [
        (1, 16_777_216),
        (8_453, 16_777_216),
        (56, 16_777_216),
        (4_663, 32_000_000),
    ] {
        assert_eq!(gas_limit(chain_id, 100_000), 120_000, "{chain_id}");
        assert_eq!(gas_limit(chain_id, most), most, "{chain_id}");
        assert_eq!(gas_limit(chain_id, most - 1), most, "{chain_id}");
        // An estimate past the most: the node's own to refuse, not cut to a call that runs out of gas.
        assert_eq!(gas_limit(chain_id, most + 7), most + 7, "{chain_id}");
    }
    // 20% over: one under the most, the most itself, and 8 past it, which Robinhood Chain still takes.
    assert_eq!(gas_limit(1, 13_981_013), 16_777_215);
    assert_eq!(gas_limit(1, 13_981_014), 16_777_216);
    assert_eq!(gas_limit(1, 13_981_020), 16_777_216);
    assert_eq!(gas_limit(4_663, 13_981_020), 16_777_224);
    assert_eq!(gas_limit(31_337, 30_000_000), 36_000_000);
    assert_eq!(gas_limit(31_337, u64::MAX), u64::MAX);
}
