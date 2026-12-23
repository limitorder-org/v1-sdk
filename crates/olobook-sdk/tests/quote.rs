//! A taker's quote for the request's maker (BACKEND_API 3.4, `from` and `via`; TRANSACTIONS 3, "Own orders";
//! OLO_INDEXING 3, 6). In thick mode, on the state an `IndexerSource` follows from a mock indexing service over
//! devnet-full, the quote leaves out the orders of the request's maker, the wallet or the clone it goes `via`, as the
//! engine's build of the same request does, and fills what that build fills; without a maker it is of every order. In
//! thin mode a mock backend sees the request's `from` and `via` in `GET quote`'s query, and a quote asked to leave out
//! any other maker is refused before a request is sent.

#![cfg(test)]

#[expect(
    dead_code,
    reason = "these tests follow the mock without a fault; its faults are the indexer tests'"
)]
mod support;

use alloy_primitives::{Address, U256};
use axum::Router;
use axum::http::Uri;
use olobook_conformance::meta;
use olobook_core::engine::EstimatedTake;
use olobook_core::engine::build::BuildContext;
use olobook_core::engine::gas::{GasPrice, GasPrices};
use olobook_core::engine::overlay::Overlay;
use olobook_core::engine::quote::{BackupPolicy, Crossing, TakeRequest, suggested_bounds};
use olobook_core::engine::walk::SimFill;
use olobook_core::protocol::ids::{MarketId, Tick, VersionNo};
use olobook_core::protocol::intent::{ConfirmedBounds, Fixed, Funding};
use olobook_core::state::{DeploymentState, OrderKey};
use olobook_sdk::backend::BackendSource;
use olobook_sdk::error::SdkError;
use olobook_sdk::facts::ChainConfig;
use olobook_sdk::indexer::IndexerSource;
use olobook_sdk::rpc::Rpc;
use olobook_sdk::trade::{
    Client, EngineQuote, Mode, Quote, QuoteMaker, Seed, ThickOptions, build_thick,
};
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use support::mock_indexer::{Fault, Mock, follow};

/// A node no test reaches: a quote reads none (the client is built with one all the same).
fn no_node() -> Rpc {
    Rpc::new(url::Url::parse("http://127.0.0.1:9").unwrap()).unwrap()
}

fn config(book: Address, router: Address) -> ChainConfig {
    ChainConfig {
        chain_id: 31_337,
        book,
        router,
        broker_factory: None,
        flip_factory: None,
        weth: None,
        fee_on_transfer: BTreeSet::new(),
    }
}

/// devnet-full's market 11 (testdata/streams/devnet-full), its one version 1 at spacing 1: three resting pool asks of
/// q 0 and no sub-order ask, `W`'s 100,000 at tick 34,200,000 (P = 1), the 600,000 of a registered clone of another
/// wallet `O` at 34,200,100 (P = 1.001) and `W`'s 1,000,000 at 34,200,300 (P = 1.003), each `P(t)` OLO_INDEXING 1.2's
/// `(100,000 + t % 900,000) × 10^(t / 900,000 − 43)`.
const MARKET: MarketId = MarketId(11);
const VERSION: VersionNo = VersionNo(1);

/// The market's wallet `W`, the clone, its owner `O`, and the version's fee in ppm, read from the records after the
/// shape above is asserted.
fn three_asks(state: &DeploymentState) -> (Address, Address, Address, u32) {
    let book = state.book();
    assert_eq!(book.market(MARKET).unwrap().current_version, VERSION);
    let mut asks: Vec<(Tick, Address, U256, u8, VersionNo)> = book
        .positions()
        .filter(|((m, _, _), r)| *m == MARKET && !r.is_bid && !r.open.is_zero())
        .map(|((_, v, _), r)| (r.tick, r.maker, r.open, r.q, *v))
        .collect();
    asks.sort();
    let subs = book.slots().any(|((m, _, _, _), s)| {
        *m == MARKET && (s.orders.iter().flatten()).any(|o| !o.is_bid && !o.open.is_zero())
    });
    assert!(!subs);
    let [
        (t0, w, o0, 0, VERSION),
        (t1, clone, o1, 0, VERSION),
        (t2, w2, o2, 0, VERSION),
    ] = asks[..]
    else {
        panic!("market 11's asks: {asks:?}");
    };
    let owner = book.broker(clone).unwrap().owner;
    assert_eq!(
        (t0.0, t1.0, t2.0, w2, o0, o1, o2),
        (
            34_200_000,
            34_200_100,
            34_200_300,
            w,
            U256::from(100_000u32),
            U256::from(600_000u32),
            U256::from(1_000_000u32)
        )
    );
    assert!(owner != w);
    let fee_ppm = book.version((MARKET, VERSION)).unwrap().fee_ppm;
    (w, clone, owner, fee_ppm)
}

/// A thick client on the state the source followed from the mock to devnet-full's last block.
async fn thick() -> (Client, Arc<IndexerSource>, BuildContext) {
    let meta = meta("devnet-full").unwrap();
    let source = Arc::new(follow(Mock::devnet(300, 400, Fault::None)).await);
    let ctx = BuildContext {
        book: meta.book,
        router: meta.config.router.unwrap(),
        weth: None,
        fee_on_transfer: BTreeSet::new(),
        seed: 1,
        gas: GasPrices::default(),
    };
    let mode = Mode::Thick {
        source: Arc::clone(&source),
        options: ThickOptions {
            seed: Seed::Fixed(ctx.seed),
            usd: None,
        },
    };
    let chain = config(meta.book, meta.config.router.unwrap());
    (Client::new(mode, no_node(), chain), source, ctx)
}

/// A FOK buy of exactly 300,000 base on the market, no limit (BACKEND_API 3.2: an exact output is FOK).
fn buy() -> TakeRequest {
    TakeRequest::new(MARKET, Fixed::BaseOut(U256::from(300_000u32)), None)
}

async fn quoted(client: &Client, maker: Option<QuoteMaker>) -> EngineQuote {
    match client
        .taker()
        .quote(&buy(), maker, Funding::Wallet, None, None)
        .await
        .unwrap()
    {
        Quote::Engine(q) => *q,
        other => panic!("thick: {other:?}"),
    }
}

/// The maker of each pool order a take fills, as the records hold it, and its units.
fn filled(state: &DeploymentState, fills: &[SimFill]) -> Vec<(Address, u32)> {
    let maker = |f: &SimFill| match f.order {
        OrderKey::Pool(key) => state.book().position(key).unwrap().maker,
        OrderKey::Batch(..) => panic!("market 11 has no sub-order ask"),
    };
    fills.iter().map(|f| (maker(f), f.units)).collect()
}

/// The take of the engine's build of the same market buy for `maker` (TRANSACTIONS 1-3), under the bounds a user
/// confirms for the quote's totals at `limit`: the version, no extra out, and on the router `maxIn` the quote and fee
/// `paid` and `minOut` 300,000 (BACKEND_API 3.5). Through a clone the take is the book's, whose `maxIn` and `minOut`
/// are optional and held to the bounds its entries' ticks give (TRANSACTIONS 1, 2): none is confirmed.
fn built(
    source: &IndexerSource,
    ctx: &BuildContext,
    client: &Client,
    maker: QuoteMaker,
    limit: u32,
    paid: U256,
) -> EstimatedTake {
    // Through a clone, its book account and then the wallet (a clone takes no wallet funding, BACKEND_API 3.1).
    let funding = if maker.via.is_some() {
        Funding::BookThenWallet
    } else {
        Funding::Wallet
    };
    let intent = client.taker().market(maker, &buy(), funding);
    let router = maker.via.is_none();
    let bounds = ConfirmedBounds {
        limit_tick: Some(Tick(limit)),
        version: Some(VERSION),
        max_in: router.then_some(paid),
        min_out: router.then_some(U256::from(300_000u32)),
        max_extra_out: Some(U256::ZERO),
        ..ConfirmedBounds::default()
    };
    let build = build_thick(source, &intent, &bounds, ctx).unwrap();
    build.estimated.unwrap()
}

/// `ceil(sum × feePpm / 10^6)` (OLO_INDEXING 3, a buy's fee on the exact sum).
fn fee(sum: u32, fee_ppm: u32) -> U256 {
    (U256::from(sum) * U256::from(fee_ppm)).div_ceil(U256::from(1_000_000u32))
}

/// Spec: BACKEND_API 3.4 (with `from` and `via`, a quote leaves out the orders of the request's maker, the clone it
/// goes via, as its build does, so that its fills are the build's at the same view); TRANSACTIONS 3 ("Own orders": the
/// wallet is another maker of a request through its clone); OLO_INDEXING 6 (best price first), 3 (a buy's quote, the
/// exact sum rounded once up, and its fee `ceil(sum × feePpm / 10^6)`)
#[tokio::test]
async fn through_a_clone_a_quote_fills_what_its_build_fills_and_none_of_the_clones_own() {
    let (client, source, ctx) = thick().await;
    let (w, clone, owner, fee_ppm) = source.read(three_asks).unwrap();
    let through = QuoteMaker {
        from: owner,
        via: Some(clone),
    };
    let quote = quoted(&client, Some(through)).await;
    let outcome = &quote.take.outcome;
    // W's 100,000 at P = 1, then 200,000 of W's at P = 1.003, the clone's ask between them left out:
    // 100,000 + 200,600 = 300,600.
    let fills = source.read(|s| filled(s, &outcome.fills)).unwrap();
    assert_eq!(fills, vec![(w, 100_000), (w, 200_000)]);
    assert_eq!(
        (outcome.base, outcome.quote, outcome.fee),
        (
            U256::from(300_000u32),
            U256::from(300_600u32),
            fee(300_600, fee_ppm)
        )
    );
    let paid = U256::from(300_600u32) + fee(300_600, fee_ppm);
    let build = built(&source, &ctx, &client, through, 34_200_300, paid);
    // The quote was asked with the wallet's funding, so it says the router call's gas; a take on the book has none.
    assert_eq!((quote.estimated.gas.is_some(), build.gas), (true, None));
    assert_eq!(build.fills, quote.estimated.fills);
    assert_eq!(
        (build.amount_in, build.fee),
        (quote.estimated.amount_in, quote.estimated.fee)
    );
}

/// Spec: BACKEND_API 3.4 (with `from` alone, a quote leaves out the wallet's own orders, as its build does; without a
/// maker it is of every order and may hold the caller's own); TRANSACTIONS 3 ("Own orders": the wallet's clones are
/// other makers); OLO_INDEXING 6, 3 (as above)
#[tokio::test]
async fn a_wallets_quote_fills_what_its_build_fills_and_none_of_its_own() {
    let (client, source, ctx) = thick().await;
    let (w, clone, _, fee_ppm) = source.read(three_asks).unwrap();
    let direct = QuoteMaker { from: w, via: None };
    let quote = quoted(&client, Some(direct)).await;
    let outcome = &quote.take.outcome;
    // W's two asks left out: 300,000 of the clone's at P = 1.001, 300,300.
    let fills = source.read(|s| filled(s, &outcome.fills)).unwrap();
    assert_eq!(fills, vec![(clone, 300_000)]);
    assert_eq!(
        (outcome.quote, outcome.fee),
        (U256::from(300_300u32), fee(300_300, fee_ppm))
    );
    let paid = U256::from(300_300u32) + fee(300_300, fee_ppm);
    let build = built(&source, &ctx, &client, direct, 34_200_100, paid);
    assert_eq!(build, quote.estimated);
    // Without a maker, every order: W's 100,000 at P = 1 and 200,000 of the clone's at 1.001, 300,200.
    let every = quoted(&client, None).await.take.outcome;
    let fills = source.read(|s| filled(s, &every.fills)).unwrap();
    assert_eq!(fills, vec![(w, 100_000), (clone, 200_000)]);
    assert_eq!(every.quote, U256::from(300_200u32));
}

/// Spec: BACKEND_API 1.4 (a view below `minBlock` is not an answer): a thick client quotes at the followed state's
/// block, and refuses a quote asked above it with the state's block
#[tokio::test]
async fn a_thick_quote_asked_above_the_followed_state_is_not_synced() {
    let (client, source, _) = thick().await;
    let last = source.read_view(|_, view| view.block).unwrap();
    let (taker, req) = (client.taker(), buy());
    let at = |min_block| taker.quote(&req, None, Funding::Wallet, None, Some(min_block));
    match at(last).await.unwrap() {
        Quote::Engine(q) => assert_eq!(q.view.block, last),
        other => panic!("thick: {other:?}"),
    }
    let refused = at(last + 1).await;
    assert!(
        matches!(refused, Err(SdkError::NotSynced { view, min_block }) if view == last && min_block == last + 1),
        "{refused:?}"
    );
}

/// A mock backend that answers every request with one quote (BACKEND_API 3.4: a buy filling nothing) and keeps each
/// one's path and query pairs.
async fn mock_backend() -> (url::Url, Arc<Mutex<Vec<(String, Vec<(String, String)>)>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let kept = Arc::clone(&seen);
    let app = Router::new().fallback(move |uri: Uri| {
        let kept = Arc::clone(&kept);
        async move {
            let query = url::form_urlencoded::parse(uri.query().unwrap_or("").as_bytes())
                .map(|(k, v)| (k.into_owned(), v.into_owned()))
                .collect();
            kept.lock().unwrap().push((uri.path().to_owned(), query));
            let view = serde_json::json!({ "generation": 1, "block": 1, "hash": format!("0x{:064x}", 1), "time": 0 });
            axum::Json(serde_json::json!({
                "view": view, "marketId": 11, "version": 1,
                "estimated": { "fills": [], "flips": [], "amountIn": "0", "amountOut": "0", "averagePrice": null,
                               "fee": "0", "gas": null },
                "suggestedBounds": { "limitTick": null, "maxIn": null, "minOut": null, "maxExtraOut": "0" },
            }))
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.ok() });
    (url::Url::parse(&format!("http://{addr}")).unwrap(), seen)
}

async fn thin() -> (Client, Arc<Mutex<Vec<(String, Vec<(String, String)>)>>>) {
    let (base, seen) = mock_backend().await;
    let backend = BackendSource::new(base, "31337").unwrap();
    let chain = config(Address::repeat_byte(0xb0), Address::repeat_byte(0x70));
    (Client::new(Mode::Thin { backend }, no_node(), chain), seen)
}

/// Spec: BACKEND_API 3.4 (`GET quote`'s parameters: the market, `side`, `quantity`, `timeInForce`, `funding`,
/// `maxFlips`, and `from` with `via`, a clone of `from`, only with it; addresses lowercase, 1.2); TRANSACTIONS 3 ("Own
/// orders": the request's maker, the wallet or the clone it goes `via`)
#[tokio::test]
async fn a_thin_quote_sends_the_wallet_and_the_clone_it_goes_via() {
    let (client, seen) = thin().await;
    let taker = client.taker();
    let (wallet, clone) = (Address::repeat_byte(0xab), Address::repeat_byte(0xcd));
    let mut req = buy();
    for via in [None, Some(clone)] {
        // The request's maker in `exclude` too: that one the backend leaves out.
        req.exclude = BTreeSet::from([via.unwrap_or(wallet)]);
        let maker = QuoteMaker { from: wallet, via };
        let got = taker.quote(&req, Some(maker), Funding::Wallet, None, None);
        assert!(matches!(got.await.unwrap(), Quote::Backend(_)));
    }
    let pairs = |p: &[(&str, &str)]| {
        let named = p.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned()));
        ("/v1/31337/quote".to_owned(), named.collect::<Vec<_>>())
    };
    let head = [
        ("marketId", "11"),
        ("side", "BUY"),
        ("quantity", "300000"),
        ("funding", "wallet"),
        ("timeInForce", "FOK"),
        ("maxFlips", "0"),
    ];
    let from = ("from", "0xabababababababababababababababababababab");
    let via = ("via", "0xcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcd");
    assert_eq!(
        *seen.lock().unwrap(),
        vec![
            pairs(&[&head[..], &[from]].concat()),
            pairs(&[&head[..], &[from, via]].concat())
        ]
    );
}

/// Spec: BACKEND_API 3.4 (a quote leaves out the request's maker alone, by `from` and `via`: no parameter names another
/// maker); TRANSACTIONS 3 ("Own orders": through a clone, the wallet is another maker)
#[tokio::test]
async fn a_thin_quote_asked_to_leave_out_another_maker_is_refused_unsent() {
    let (client, seen) = thin().await;
    let taker = client.taker();
    let (wallet, clone) = (Address::repeat_byte(0xab), Address::repeat_byte(0xcd));
    let mut req = buy();
    req.exclude = BTreeSet::from([wallet, clone]);
    let through = QuoteMaker {
        from: wallet,
        via: Some(clone),
    };
    let got = taker.quote(&req, Some(through), Funding::Wallet, None, None);
    assert!(matches!(got.await, Err(SdkError::UnsentExclude(s)) if s == BTreeSet::from([wallet])));
    let got = taker.quote(&req, None, Funding::Wallet, None, None);
    assert!(
        matches!(got.await, Err(SdkError::UnsentExclude(s)) if s == BTreeSet::from([wallet, clone]))
    );
    assert!(seen.lock().unwrap().is_empty());
}

/// A change of one field of a request.
type Change = fn(&mut TakeRequest);

/// Spec: BACKEND_API 3.4 (`GET quote`'s parameters, and no others: a quote takes no limit and no version, and one within
/// a limit or of one version is a thick SDK's to make on its own book; a thin SDK refuses one before it asks, never
/// sending a quote that would ignore them): each field of a request that no parameter says is refused by its name
#[tokio::test]
async fn a_thin_quote_of_what_no_parameter_says_is_refused_unsent() {
    let (client, seen) = thin().await;
    let taker = client.taker();
    let one = U256::from(1u8);
    let changes: [(&str, Change); 9] = [
        ("limit_tick", |r| r.limit_tick = Some(Tick(34_334_567))),
        ("version", |r| r.version = Some(VERSION)),
        ("crossing", |r| r.crossing = Crossing::Bonus),
        ("absorbers", |r| r.absorbers = None),
        ("backups", |r| {
            r.backups = BackupPolicy {
                max_orders: 0,
                ..BackupPolicy::default()
            };
        }),
        ("max_orders", |r| r.max_orders = 1),
        ("rests", |r| r.rests = true),
        ("gas", |r| {
            r.gas = GasPrice::new(U256::from(1u8), U256::from(1u8))
        }),
        ("auto", |r| r.auto = true),
    ];
    assert!(GasPrice::new(one, one).is_some());
    for (field, change) in changes {
        let mut req = buy();
        change(&mut req);
        let got = taker.quote(&req, None, Funding::Wallet, None, None).await;
        let named = format!("`{field}` of a quote");
        assert!(
            matches!(&got, Err(SdkError::MissingFact(why)) if why.starts_with(&named)),
            "{field}: {got:?}"
        );
    }
    assert!(seen.lock().unwrap().is_empty());
}

/// Spec: BACKEND_API 3.3 (`maxFlips`, read on the router's rows alone; a build is given the one its quote was given),
/// 3.4 (`suggestedBounds`: the build of the same request at the same view meets them); TRANSACTIONS 1 (a constraint
/// that a request does not read is refused)
#[tokio::test]
async fn a_takes_build_meets_its_quotes_bounds_with_no_flip_in_either() {
    let (client, source, ctx) = thick().await;
    let from = Address::repeat_byte(0x99);
    let maker = QuoteMaker { from, via: None };
    let of = |funding| client.taker().market(maker, &buy(), funding).max_flips;
    assert_eq!(of(Funding::Wallet), Some(buy().max_flips));
    assert_eq!(
        (of(Funding::BookOnly), of(Funding::BookThenWallet)),
        (None, None)
    );
    // Every market of the stream's last state, on both sides, for each amount an input can fix. No pair waits there:
    // what keeps a flip out of a build is the limit above.
    let markets: Vec<MarketId> = source
        .read(|state| state.book().markets().map(|(id, _)| *id).collect())
        .unwrap();
    let mut built = 0;
    for market in markets {
        for amount in [20_000u64, 3_000_000, 500_000_000_000] {
            for fixed in [
                Fixed::BaseIn(U256::from(amount)),
                Fixed::QuoteIn(U256::from(amount)),
            ] {
                let req = TakeRequest::new(market, fixed, None);
                let quoted = client
                    .taker()
                    .quote(&req, Some(maker), Funding::Wallet, None, None)
                    .await;
                let Ok(Quote::Engine(quoted)) = quoted else {
                    continue;
                };
                let bounds = source
                    .read(|state| {
                        let mut req = req.clone();
                        req.exclude.insert(from);
                        let view = Overlay::new(state);
                        suggested_bounds(&view, &req, &quoted.take, 0, true).unwrap()
                    })
                    .unwrap();
                let intent = client.taker().market(maker, &req, Funding::Wallet);
                let build = build_thick(&source, &intent, &bounds, &ctx).unwrap();
                assert_eq!(build.estimated, Some(quoted.estimated));
                built += 1;
            }
        }
    }
    assert_eq!(built, 57);
}
