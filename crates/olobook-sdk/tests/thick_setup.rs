//! A thick client's setup on its own node (IS API 2.1; OLO_ROUTER; TRANSACTIONS 4): its configuration of the chain,
//! from the deployment its source follows and the router's `weth()`; and the tokens it resets before an approve, found
//! by simulating the approve and kept for the client's life. The source follows the mock indexing service over
//! devnet-full; a fresh anvil on 127.0.0.1 holds the router's and the tokens' code, put there with `anvil_setCode`.
//! Without anvil the tests are skipped, or fail under `OLOBOOK_REQUIRE_ANVIL=1` (CONTRIBUTING.md R28).

#![cfg(test)]

#[path = "support/fresh_node.rs"]
mod fresh_node;
#[expect(
    dead_code,
    reason = "these tests follow the mock without a fault; its faults are the indexer tests'"
)]
mod support;

use alloy_primitives::{Address, U256, address, hex};
use fresh_node::{answering, rpc, set_code, start};
use olobook_conformance::meta;
use olobook_core::engine::build::BuildContext;
use olobook_core::engine::gas::GasPrices;
use olobook_core::protocol::ids::{MarketId, TokenId};
use olobook_core::protocol::intent::{Action, ApprovalMode, ConfirmedBounds, Funding, Intent};
use olobook_core::protocol::verify::{TxKind, UnsignedTx};
use olobook_sdk::error::SdkError;
use olobook_sdk::facts::ChainConfig;
use olobook_sdk::indexer::IndexerSource;
use olobook_sdk::trade::{ResetTokens, build_thick, transactions};
use std::collections::BTreeSet;
use support::mock_indexer::{Fault, Mock, follow};

/// A token whose `allowance` is 1 for every owner and spender and whose `approve` of a non-zero amount reverts, as
/// USDT's does at a non-zero allowance; `approve(_, 0)` returns true. Runtime code assembled by hand: the selector;
/// `approve` (0x095ea7b3) jumps to 0x1e, which reverts unless the amount (calldata 0x24) is zero; `allowance`
/// (0xdd62ed3e) jumps to 0x2a, which returns the word 1; anything else reverts.
const REFUSING: [u8; 53] = hex!(
    "60003560e01c8063095ea7b314601e578063dd62ed3e14602a57600080fd5b60243515602a57600080fd5b600160005260206000f3"
);
/// The same token, its `approve` jumping straight to 0x2a: it takes every approve, returning true.
const PLAIN: [u8; 53] = hex!(
    "60003560e01c8063095ea7b314602a578063dd62ed3e14602a57600080fd5b60243515602a57600080fd5b600160005260206000f3"
);
/// The FlipStrategyFactory the mock indexing service lists.
const FLIP_FACTORY: Address = address!("2279b7a0a67db372996a5fab50d91eaa73d2ebe6");
/// anvil's published account 0.
const FROM: Address = address!("f39Fd6e51aad88F6F4ce6aB8827279cffFb92266");

/// The state the source follows from the mock to devnet-full's last block, and its first registered token's address.
async fn followed() -> (IndexerSource, Address) {
    let source = follow(Mock::devnet(300, 400, Fault::None)).await;
    let token = source
        .read(|s| s.book().token(TokenId(1)).map(|t| t.address))
        .unwrap()
        .unwrap();
    (source, token)
}

/// Spec: IS API 2.1 (a deployment's `sources`: its router and its two factories); OLO_ROUTER (the router's `weth()`);
/// OLO_INDEXING 1.3 (a token's registry id): a thick client's configuration is the followed deployment's book, router,
/// Broker factory and FlipStrategyFactory, with WETH the token the router's `weth()` names, by its id; a node on
/// another chain is refused
#[tokio::test]
async fn a_thick_clients_configuration_is_the_followed_deployments() {
    let Some(node) = start(31_337) else { return };
    let rpc = rpc(&node);
    let (source, token) = followed().await;
    let deployment = source.read(|s| *s.config()).unwrap();
    let router = deployment.router.unwrap();
    set_code(&rpc, router, &answering(token)).await;
    let config = ChainConfig::from_source(&source, &rpc).await.unwrap();
    assert_eq!(
        config,
        ChainConfig {
            chain_id: 31_337,
            book: deployment.book,
            router,
            broker_factory: deployment.broker_factory,
            flip_factory: Some(FLIP_FACTORY),
            weth: Some(TokenId(1)),
            fee_on_transfer: BTreeSet::new(),
        }
    );
    let Some(other) = start(1) else { return };
    assert!(matches!(
        ChainConfig::from_source(&source, &self::rpc(&other)).await,
        Err(SdkError::MissingFact(_))
    ));
    source.shutdown().await;
}

/// Spec: TRANSACTIONS 4 ("Reset first": tokens that refuse to change a non-zero allowance, as USDT on Ethereum does,
/// get `approve(spender, 0)` right before their approval; "Below the need"), 2 (a deposit pulls its amount from the
/// wallet for the book): a deposit of a token that refuses, its allowance above 0 and below the amount, is
/// `[approve_reset, approve, main]`, and the token is kept: once it takes approves, the same client still resets it,
/// and a client that has not found it does not
#[tokio::test]
async fn a_thick_deposit_resets_a_refusing_token_first_and_keeps_it() {
    let Some(node) = start(31_337) else { return };
    let rpc = rpc(&node);
    let (source, token) = followed().await;
    let meta = meta("devnet-full").unwrap();
    let intent = Intent {
        chain_id: 31_337,
        from: FROM,
        market: MarketId(0),
        action: Action::Deposit {
            token,
            amount: U256::from(10u8),
        },
        funding: Funding::Wallet,
        via: None,
        release: None,
        approval: ApprovalMode::Exact,
        native_in: false,
        native_out: false,
        recipient: None,
        max_flips: None,
    };
    let ctx = BuildContext {
        book: meta.book,
        router: meta.config.router.unwrap(),
        weth: None,
        fee_on_transfer: BTreeSet::new(),
        seed: 1,
        gas: GasPrices::default(),
    };
    let built = build_thick(&source, &intent, &ConfirmedBounds::default(), &ctx).unwrap();
    let kinds = |txs: Vec<UnsignedTx>| txs.iter().map(|t| t.kind).collect::<Vec<_>>();
    let resets = ResetTokens::new();
    set_code(&rpc, token, &REFUSING).await;
    let txs = transactions(&rpc, &source, &intent, &built, &resets)
        .await
        .unwrap();
    assert_eq!(
        kinds(txs),
        [TxKind::ApproveReset, TxKind::Approve, TxKind::Main]
    );
    assert!(resets.contains(token));
    set_code(&rpc, token, &PLAIN).await;
    let txs = transactions(&rpc, &source, &intent, &built, &resets)
        .await
        .unwrap();
    assert_eq!(
        kinds(txs),
        [TxKind::ApproveReset, TxKind::Approve, TxKind::Main]
    );
    let fresh = ResetTokens::new();
    let txs = transactions(&rpc, &source, &intent, &built, &fresh)
        .await
        .unwrap();
    assert_eq!(kinds(txs), [TxKind::Approve, TxKind::Main]);
    assert!(!fresh.contains(token));
    source.shutdown().await;
}
