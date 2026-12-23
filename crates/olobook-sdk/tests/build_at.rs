//! Builds from a view at or above a block (BACKEND_API 1.4: any request may carry `minBlock`, a build's in its query;
//! 1.5: a view below it is `409 not_synced`, `-1007`, `details.syncedBlock`; 4.1: a client builds at or above the block
//! its transaction landed in): a thin client passes it and reads the backend's refusal as `SdkError::NotSynced`; a
//! thick client builds on its followed state only when the state is at or above it, refusing alike otherwise. A thin
//! build the backend refuses for want of its bounds (3.6, "A bound left out") is the SDK's error of that name. The thin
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

use alloy_primitives::{Address, U256, address};
use mock_backend::{Backend, CHAIN};
use olobook_conformance::meta;
use olobook_core::engine::quote::TakeRequest;
use olobook_core::protocol::ids::{MarketId, Pos, Tick, VersionNo};
use olobook_core::protocol::intent::{ConfirmedBounds, Fixed, Funding, OrderRef, Release, Side};
use olobook_core::protocol::verify::TxKind;
use olobook_sdk::backend::BackendSource;
use olobook_sdk::error::{BackendError, SdkError};
use olobook_sdk::facts::ChainConfig;
use olobook_sdk::rpc::Rpc;
use olobook_sdk::trade::{Client, Mode, QuoteMaker, Seed, ThickOptions};
use serde_json::json;
use std::collections::BTreeSet;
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
/// The same wallet as a take's maker, through no clone.
const WALLET: QuoteMaker = QuoteMaker {
    from: FROM,
    via: None,
};

/// A thin client of the mock, and the backend client it asks.
async fn thin(backend: &Arc<Backend>) -> (Client, BackendSource) {
    let url = mock_backend::serve(Arc::clone(backend)).await;
    let api = BackendSource::new(url, CHAIN.to_string()).unwrap();
    let config = ChainConfig {
        chain_id: CHAIN,
        book: Address::repeat_byte(0xb0),
        router: Address::repeat_byte(0xa0),
        broker_factory: None,
        flip_factory: None,
        weth: None,
        fee_on_transfer: BTreeSet::new(),
    };
    let mode = Mode::Thin {
        backend: api.clone(),
    };
    (Client::new(mode, no_node(), config), api)
}

/// Spec: BACKEND_API 1.4 (`minBlock` on a build, in its query; a view below it answers `409 not_synced`), 1.5 (`-1007`,
/// `details.syncedBlock`, the view's block), 3.6 (the build's transactions): a thin build asked at the mock's block is
/// built, with `minBlock` in its query; one asked above it is `NotSynced` with the view's block; a build asked at no
/// block sends none; the backend client itself gives the API's error with its details
#[tokio::test]
async fn a_thin_build_asked_at_a_block_passes_min_block_and_reads_not_synced() {
    let backend = Arc::new(Backend::default());
    let (client, api) = thin(&backend).await;
    let at = OrderRef::Pool {
        version: VersionNo(1),
        pos: Pos(1),
    };
    let cancel = client.maker().cancel(FROM, MarketId(1), at, Release::Book);
    let bounds = ConfirmedBounds::default();
    let txs = client.prepare(&cancel, &bounds, Some(BLOCK)).await.unwrap();
    assert_eq!(
        txs.iter().map(|t| t.kind).collect::<Vec<_>>(),
        [TxKind::Main]
    );
    let refused = client.prepare(&cancel, &bounds, Some(BLOCK + 1)).await;
    assert!(
        matches!(refused, Err(SdkError::NotSynced { view: BLOCK, min_block }) if min_block == BLOCK + 1),
        "{refused:?}"
    );
    client.prepare(&cancel, &bounds, None).await.unwrap();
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
    let raw = api.build(&cancel, &bounds, Some(BLOCK + 1)).await;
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

/// Spec: BACKEND_API 1.4 (`minBlock` on any request; a view below it answers `409 not_synced`), 1.5, 3.4: a thin quote
/// asked at the mock's block is answered, with `minBlock` in its query; one asked above it is `NotSynced` with the
/// view's block
#[tokio::test]
async fn a_thin_quote_asked_at_a_block_passes_min_block_and_reads_not_synced() {
    let backend = Arc::new(Backend::default());
    let (client, _) = thin(&backend).await;
    let req = TakeRequest::new(MarketId(1), Fixed::BaseOut(U256::from(1_000u64)), None);
    let taker = client.taker();
    let at = |min_block| taker.quote(&req, None, Funding::Wallet, None, Some(min_block));
    at(BLOCK).await.unwrap();
    let refused = at(BLOCK + 1).await;
    assert!(
        matches!(refused, Err(SdkError::NotSynced { view: BLOCK, min_block }) if min_block == BLOCK + 1),
        "{refused:?}"
    );
    let asked = backend.requests.lock().unwrap().clone();
    let quotes: Vec<_> = asked.iter().filter(|r| r.contains("/quote?")).collect();
    assert_eq!(quotes.len(), 2);
    assert!(
        quotes[0].ends_with(&format!("&minBlock={BLOCK}")),
        "{quotes:?}"
    );
}

/// Spec: BACKEND_API 3.6 ("A bound left out": a build without a bound its request requires is refused, `400 -1100`,
/// `details.missing` every one it lacks, in TRANSACTIONS 1's order, a buy of base's rounding `maxExtraOut`, 3.5): a
/// thin client reads the refusal as
/// `SdkError::MissingBounds`, the bounds the backend names, and has nothing to sign
#[tokio::test]
async fn a_thin_build_names_the_bounds_it_lacks() {
    let backend = Arc::new(Backend::default());
    let (client, _) = thin(&backend).await;
    let req = TakeRequest::new(MarketId(1), Fixed::BaseOut(U256::from(1_000u64)), None);
    let buy = client.taker().market(WALLET, &req, Funding::Wallet);
    let bounds = ConfirmedBounds {
        limit_tick: Some(Tick(26_250_010)),
        ..ConfirmedBounds::default()
    };
    let got = client.prepare(&buy, &bounds, None).await;
    assert!(
        matches!(&got, Err(SdkError::MissingBounds { missing })
            if missing == &["maxIn", "minOut", "maxExtraOut", "version"]),
        "{got:?}"
    );
}

/// Spec: BACKEND_API 3.6 (`version` on a LIMIT GTC whether or not it crosses; a LIMIT_MAKER refused with one, `400
/// -1100`, `details.param` `version`); TRANSACTIONS 1 (refused, never built as if it were not given): a LIMIT_MAKER's
/// body names no version of its own; one the user names all the same reaches the backend, whose refusal the client
/// gives; a LIMIT GTC's body names the one it is given
#[tokio::test]
async fn a_version_goes_with_a_limit_and_never_with_a_limit_maker() {
    let backend = Arc::new(Backend::default());
    let (client, _) = thin(&backend).await;
    let bounds = |version| ConfirmedBounds {
        limit_tick: Some(Tick(26_250_010)),
        version,
        ..ConfirmedBounds::default()
    };
    let one = Some(VersionNo(1));
    let order = |maker_only| {
        let quantity = U256::from(1_000u64);
        client
            .maker()
            .order(FROM, MarketId(1), Side::Buy, quantity, maker_only)
    };
    client
        .prepare(&order(true), &bounds(None), None)
        .await
        .unwrap();
    client
        .prepare(&order(false), &bounds(one), None)
        .await
        .unwrap();
    let refused = client.prepare(&order(true), &bounds(one), None).await;
    assert!(
        matches!(
            &refused,
            Err(SdkError::Backend(BackendError::Api { status: 400, code: -1100, details: Some(d), .. }))
                if d["param"] == "version"
        ),
        "{refused:?}"
    );
    let sent: Vec<_> = backend
        .bodies
        .lock()
        .unwrap()
        .iter()
        .map(|b| (b["type"].clone(), b.get("version").cloned()))
        .collect();
    let version = Some(json!(1));
    assert_eq!(
        sent,
        [
            (json!("LIMIT_MAKER"), None),
            (json!("LIMIT"), version.clone()),
            (json!("LIMIT_MAKER"), version),
        ]
    );
}

/// Spec: BACKEND_API 3.3 (`maxFlips`, of a quote and of its build alike), 3.6 (`recipient`; a body without what the
/// request does not name); TRANSACTIONS 5 (check 5: no more flips than the intent's `maxFlips`; check 7: the recipient
/// the intent names): the quote, the build and the intent the checks before signing hold the build to name one number
/// of flips, and the build names the intent's recipient
#[tokio::test]
async fn a_thin_quote_its_build_and_the_intent_name_the_same_flips() {
    let backend = Arc::new(Backend::default());
    let (client, _) = thin(&backend).await;
    let mut req = TakeRequest::new(MarketId(1), Fixed::BaseOut(U256::from(1_000u64)), None);
    let bounds = ConfirmedBounds {
        limit_tick: Some(Tick(26_250_030)),
        version: Some(VersionNo(1)),
        max_in: Some(U256::from(1_000_000u64)),
        min_out: Some(U256::from(1_000u64)),
        max_extra_out: Some(U256::ZERO),
        ..ConfirmedBounds::default()
    };
    for flips in [0, 3] {
        req.max_flips = flips;
        let taker = client.taker();
        taker
            .quote(&req, None, Funding::Wallet, None, None)
            .await
            .unwrap();
        let mut buy = taker.market(WALLET, &req, Funding::Wallet);
        buy.recipient = (flips > 0).then_some(address!("00000000000000000000000000000000000000dd"));
        client.prepare(&buy, &bounds, None).await.unwrap();
        assert_eq!(buy.max_flips, Some(flips));
        let quoted = backend.requests.lock().unwrap().clone();
        let quoted = quoted.iter().rfind(|r| r.contains("/quote?")).unwrap();
        assert!(quoted.contains(&format!("maxFlips={flips}")), "{quoted}");
        let body = backend.bodies.lock().unwrap().last().unwrap().clone();
        assert_eq!(body["maxFlips"], flips);
        let named = body.get("recipient").and_then(|r| r.as_str());
        let sent = "0x00000000000000000000000000000000000000dd";
        assert_eq!(named, (flips > 0).then_some(sent));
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
        flip_factory: meta.config.flip_factory,
        weth: None,
        fee_on_transfer: BTreeSet::new(),
    };
    let mode = Mode::Thick {
        source: Arc::clone(&source),
        options: ThickOptions {
            seed: Seed::Fixed(1),
            usd: None,
        },
    };
    let client = Client::new(mode, no_node(), config);
    let at = OrderRef::Pool { version, pos };
    let cancel = client.maker().cancel(owner, market, at, Release::Book);
    let bounds = ConfirmedBounds::default();
    let txs = client.prepare(&cancel, &bounds, Some(last)).await.unwrap();
    assert_eq!(
        txs.iter().map(|t| t.kind).collect::<Vec<_>>(),
        [TxKind::Main]
    );
    let refused = client.prepare(&cancel, &bounds, Some(last + 1)).await;
    assert!(
        matches!(refused, Err(SdkError::NotSynced { view, min_block }) if view == last && min_block == last + 1),
        "{refused:?}"
    );
    drop(client);
    if let Ok(source) = Arc::try_unwrap(source) {
        source.shutdown().await;
    }
}
