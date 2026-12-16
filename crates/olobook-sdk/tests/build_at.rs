//! Builds from a view at or above a block (BACKEND_API 1.4: any request may carry `minBlock`, a build's in its query;
//! 1.5: a view below it is `409 not_synced`, `-1007`, `details.syncedBlock`; 4.1: a client builds at or above the block
//! its transaction landed in): a thin client passes it and reads the backend's refusal as `SdkError::NotSynced`; a
//! thick client builds on its followed state only when the state is at or above it, refusing alike otherwise. The thin
//! client reads a mock backend, the thick one follows the mock indexing service over devnet-full; neither needs a node,
//! a cancel pulling nothing from the wallet.

#![cfg(test)]

#[path = "support/mock_backend.rs"]
mod mock_backend;
#[expect(
    dead_code,
    reason = "these tests follow the mock without a fault; its faults are the indexer tests'"
)]
mod support;

use alloy_primitives::{Address, address};
use mock_backend::{Backend, CHAIN};
use olobook_conformance::meta;
use olobook_core::protocol::ids::{MarketId, Pos, VersionNo};
use olobook_core::protocol::intent::{ConfirmedBounds, OrderRef, Release};
use olobook_core::protocol::verify::TxKind;
use olobook_sdk::backend::BackendSource;
use olobook_sdk::error::{BackendError, SdkError};
use olobook_sdk::facts::ChainConfig;
use olobook_sdk::rpc::Rpc;
use olobook_sdk::trade::{Client, Mode, Seed, ThickOptions};
use std::sync::Arc;
use support::mock_indexer::{Fault, Mock, follow};

/// A node nothing answers on: these builds read none.
fn no_node() -> Rpc {
    Rpc::new(url::Url::parse("http://127.0.0.1:9").unwrap()).unwrap()
}

/// The block the mock backend answers at.
const BLOCK: u64 = 100;
/// A wallet of no consequence: the mock backend builds whatever it is asked.
const FROM: Address = address!("000000000000000000000000000000000000000c");

/// Spec: BACKEND_API 1.4 (`minBlock` on a build, in its query; a view below it answers `409 not_synced`), 1.5 (`-1007`,
/// `details.syncedBlock`, the view's block), 3.6 (the build's transactions): a thin build asked at the mock's block is
/// built, with `minBlock` in its query; one asked above it is `NotSynced` with the view's block; a build asked at no
/// block sends none; the backend client itself gives the API's error with its details
#[tokio::test]
async fn a_thin_build_asked_at_a_block_passes_min_block_and_reads_not_synced() {
    let backend = Arc::new(Backend::default());
    let url = mock_backend::serve(Arc::clone(&backend)).await;
    let api = BackendSource::new(url, CHAIN.to_string()).unwrap();
    let config = ChainConfig {
        chain_id: CHAIN,
        book: Address::repeat_byte(0xb0),
        router: Address::repeat_byte(0xa0),
        broker_factory: None,
        weth: None,
    };
    let client = Client::new(
        Mode::Thin {
            backend: api.clone(),
        },
        no_node(),
        config,
    );
    let at = OrderRef::Pool {
        version: VersionNo(1),
        pos: Pos(1),
    };
    let cancel = client.maker().cancel(FROM, MarketId(1), at, Release::Book);
    let bounds = ConfirmedBounds::default();
    let txs = client.prepare_at(&cancel, &bounds, BLOCK).await.unwrap();
    assert_eq!(
        txs.iter().map(|t| t.kind).collect::<Vec<_>>(),
        [TxKind::Main]
    );
    let refused = client.prepare_at(&cancel, &bounds, BLOCK + 1).await;
    assert!(
        matches!(refused, Err(SdkError::NotSynced { view: BLOCK, min_block }) if min_block == BLOCK + 1),
        "{refused:?}"
    );
    client.prepare(&cancel, &bounds).await.unwrap();
    let builds: Vec<String> = backend
        .requests
        .lock()
        .unwrap()
        .iter()
        .filter(|r| r.contains("/build"))
        .cloned()
        .collect();
    assert_eq!(
        builds,
        [
            format!("/v1/{CHAIN}/order/cancel/build?minBlock={BLOCK}"),
            format!("/v1/{CHAIN}/order/cancel/build?minBlock={}", BLOCK + 1),
            format!("/v1/{CHAIN}/order/cancel/build"),
        ]
    );
    let raw = api.build_at(&cancel, &bounds, Some(BLOCK + 1)).await;
    match raw {
        Err(BackendError::Api {
            status: 409,
            code: -1007,
            details: Some(details),
            ..
        }) => assert_eq!(details["syncedBlock"], BLOCK),
        other => panic!("{other:?}"),
    }
}

/// Spec: BACKEND_API 1.4 (a client that must not see its views go back passes `minBlock`; a view below it is not an
/// answer), 4.1; TRANSACTIONS 1 (a cancel pulls nothing from the wallet: no approval): a thick client builds a cancel
/// of a resting order at the followed state's block, and refuses one asked above it with the state's block
#[tokio::test]
async fn a_thick_build_asked_above_the_followed_state_is_not_synced() {
    let mock = Mock::devnet(300, 400, Fault::None);
    let source = Arc::new(follow(mock.clone()).await);
    let (last, _, _) = mock.last();
    // A live order of the market's current version, its maker a wallet (OLO_INDEXING 1.4): the maker cancels it.
    let (market, version, pos, owner) = source
        .read(|s| {
            s.book()
                .positions()
                .find(|((m, v, _), o)| {
                    let current = s.book().market(*m).map(|m| m.current_version);
                    !o.status.is_ended() && current == Some(*v) && o.maker == o.owner
                })
                .map(|((m, v, p), o)| (*m, *v, *p, o.maker))
        })
        .unwrap()
        .unwrap();
    let meta = meta("devnet-full").unwrap();
    let config = ChainConfig {
        chain_id: 31_337,
        book: meta.book,
        router: meta.config.router.unwrap(),
        broker_factory: meta.config.broker_factory,
        weth: None,
    };
    let mode = Mode::Thick {
        source: Arc::clone(&source),
        options: ThickOptions {
            seed: Seed::Fixed(1),
            ..ThickOptions::default()
        },
    };
    let client = Client::new(mode, no_node(), config);
    let at = OrderRef::Pool { version, pos };
    let cancel = client.maker().cancel(owner, market, at, Release::Book);
    let bounds = ConfirmedBounds::default();
    let txs = client.prepare_at(&cancel, &bounds, last).await.unwrap();
    assert_eq!(
        txs.iter().map(|t| t.kind).collect::<Vec<_>>(),
        [TxKind::Main]
    );
    let refused = client.prepare_at(&cancel, &bounds, last + 1).await;
    assert!(
        matches!(refused, Err(SdkError::NotSynced { view, min_block }) if view == last && min_block == last + 1),
        "{refused:?}"
    );
    drop(client);
    if let Ok(source) = Arc::try_unwrap(source) {
        source.shutdown().await;
    }
}
