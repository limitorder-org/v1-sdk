//! A token's `[approve_reset, approve]` group sent by its allowance at the node's latest block (TRANSACTIONS 4, "Reset
//! first", "No simulation yet"; BACKEND_API 1.4, 3.6): covered, neither signed; at 0, the approve alone; between, the
//! reset alone and what follows it left for the next build.

use super::*;

/// Spec: TRANSACTIONS 4 ("Reset first": `approve(spender, 0)` right before the approval of a token that refuses to
/// change a non-zero allowance; "No simulation yet": the client builds again once its approvals land); the module's
/// order (a reset of a non-zero allowance is sent alone): the approve after it, whose estimate reverts until the reset
/// is in a block, is neither estimated nor signed; a build again before the reset lands sends another reset, at the
/// next nonce, and one after it the approve alone
#[tokio::test]
async fn a_reset_is_sent_alone_and_its_approve_neither_estimated_nor_signed() {
    let ctx = Ctx::new().await;
    let wallet = Wallet::new(0x11, false, &[]);
    let i = intent(1, wallet.address());
    let group = [
        approve(TxKind::ApproveReset, &i, 0),
        approve(TxKind::Approve, &i, 10),
    ];
    assert_eq!(
        ctx.approved(&wallet, &group).await,
        [(TxKind::ApproveReset, COUNTED)]
    );
    assert_eq!(ctx.node.count("eth_estimateGas"), 1);
    assert_eq!(
        ctx.approved(&wallet, &group).await,
        [(TxKind::ApproveReset, COUNTED + 1)]
    );
    ctx.node.mine();
    assert_eq!(
        ctx.approved(&wallet, &group).await,
        [(TxKind::Approve, COUNTED + 2)]
    );
    assert_eq!(wallet.nonces(), [COUNTED, COUNTED + 1, COUNTED + 2]);
}

/// Spec: TRANSACTIONS 4 ("Reset first": the reset is for an allowance above 0; at 0 an approve changes no non-zero
/// allowance), the backend's group `[approve_reset, approve]` of a listed token whatever its allowance (BACKEND_API
/// 3.6); the module's order: at an allowance of 0 the reset is skipped, neither estimated nor signed, and the approve
/// sent; `[approve]` and the main go as ever
#[tokio::test]
async fn a_reset_of_an_allowance_already_at_zero_is_skipped_and_the_approve_sent() {
    let ctx = Ctx::new().await;
    let wallet = Wallet::new(0x11, false, &[]);
    let i = intent(1, wallet.address());
    ctx.node.mine();
    let group = [
        approve(TxKind::ApproveReset, &i, 0),
        approve(TxKind::Approve, &i, 10),
    ];
    assert_eq!(
        ctx.approved(&wallet, &group).await,
        [(TxKind::Approve, COUNTED)]
    );
    assert_eq!(ctx.node.count("eth_estimateGas"), 1);
    let alone = [approve(TxKind::Approve, &i, 10)];
    assert_eq!(
        ctx.approved(&wallet, &alone).await,
        [(TxKind::Approve, COUNTED + 1)]
    );
    assert_eq!(
        sent(ctx.main(&wallet, &confirmed(1, &wallet))).await,
        [COUNTED + 2]
    );
    assert_eq!(wallet.nonces(), [COUNTED, COUNTED + 1, COUNTED + 2]);
}

/// Spec: TRANSACTIONS 4 (the base token's group first; "No simulation yet"); the module's order (a reset of a non-zero
/// allowance is sent alone, what follows it with the next build): the base token's approve, then the quote token's
/// reset, and its approve neither estimated nor signed
#[tokio::test]
async fn what_follows_a_reset_waits_for_the_next_build() {
    let ctx = Ctx::new().await;
    let wallet = Wallet::new(0x11, false, &[]);
    let i = intent(1, wallet.address());
    let txs = [
        unsigned(TxKind::Approve, &i),
        approve(TxKind::ApproveReset, &i, 0),
        approve(TxKind::Approve, &i, 10),
    ];
    let sent = ctx.approved(&wallet, &txs).await;
    assert_eq!(
        sent,
        [
            (TxKind::Approve, COUNTED),
            (TxKind::ApproveReset, COUNTED + 1)
        ]
    );
    assert_eq!(ctx.node.count("eth_estimateGas"), 2);
    assert_eq!(wallet.nonces(), [COUNTED, COUNTED + 1]);
}

/// Spec: TRANSACTIONS 4 ("Below the need": an allowance that covers the need has no group); BACKEND_API 1.4 (a build is
/// of the backend's view, which may trail the node); the module's order (by the latest allowance: at or above the
/// approve's amount neither the reset nor the approve is signed; with no approval left to send, the main goes)
#[tokio::test]
async fn a_group_the_latest_allowance_covers_is_not_signed() {
    let ctx = Ctx::new().await;
    let wallet = Wallet::new(0x11, false, &[]);
    let i = intent(1, wallet.address());
    let group = [
        approve(TxKind::ApproveReset, &i, 0),
        approve(TxKind::Approve, &i, 10),
    ];
    for allowance in [10, 11] {
        ctx.node.allow(allowance);
        assert_eq!(ctx.approved(&wallet, &group).await, [], "{allowance}");
    }
    assert!(wallet.nonces().is_empty());
    assert_eq!(ctx.node.count("eth_estimateGas"), 0);
    let confirmation = confirmed(1, &wallet);
    let response = [
        group[0].clone(),
        group[1].clone(),
        unsigned(TxKind::Main, &i),
    ];
    let main = approvals_or_main(
        &ctx.rpc,
        &*wallet,
        &ctx.pending,
        &confirmation,
        &response,
        Entry::Other,
    )
    .await;
    let Ok(Outcome::Sent(main)) = main else {
        panic!("the main: {main:?}");
    };
    assert_eq!((main.kind, main.nonce), (TxKind::Main, COUNTED));
    assert_eq!(wallet.nonces(), [COUNTED]);
}
