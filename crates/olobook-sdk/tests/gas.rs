//! What gas costs a thick client's takes, end to end (TRANSACTIONS 3, "Picking orders": "What gas costs", "Without a
//! gas price", "Which takes"): the price the client's node gives, in the quote token of devnet-full's market 11, and
//! what a quote and a build make of it. The node is a mock on 127.0.0.1; the state is followed from a mock indexing
//! service.
//!
//! Market 11's asks, which `tests/quote.rs` holds to the records: 100,000 at P = 1, 600,000 at 1.001 and 1,000,000 at
//! 1.003. A buy of 300,000 takes the first two by price, for 100,000 + 200,200 = 300,200. At 1 wei of the quote token a
//! unit of gas an order costs 6,200 more (TRANSACTIONS 3, the table of an order's gas), so the second alone, for
//! 300,300 and one order's gas, is cheaper than the two.

#![cfg(test)]

#[expect(
    dead_code,
    reason = "these tests follow the mock without a fault; its faults are the indexer tests'"
)]
mod support;

use alloy_primitives::{Address, U256};
use axum::Router;
use axum::routing::post;
use olobook_conformance::meta;
use olobook_core::derived::usd::UsdSettings;
use olobook_core::engine::gas::GasPrice;
use olobook_core::engine::quote::TakeRequest;
use olobook_core::protocol::calls::{Call, Target, decode_call};
use olobook_core::protocol::ids::{MarketId, Tick, TokenId, VersionNo};
use olobook_core::protocol::intent::{
    Action, Amount, ConfirmedBounds, Fixed, Funding, Intent, OrderType, Side, TimeInForce,
};
use olobook_core::protocol::take_list::ListItem;
use olobook_core::state::OrderKey;
use olobook_sdk::facts::ChainConfig;
use olobook_sdk::indexer::IndexerSource;
use olobook_sdk::rpc::Rpc;
use olobook_sdk::trade::{
    Client, EngineQuote, Mode, Quote, QuoteMaker, Seed, ThickOptions, usd_settings,
};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use support::mock_indexer::{Fault, Mock, follow};

const MARKET: MarketId = MarketId(11);
/// Market 11's base and quote tokens, both registered in block 543.
const BASE: TokenId = TokenId(6);
const QUOTE: TokenId = TokenId(7);
const REGISTERED: u64 = 543;
/// The ticks of its two best asks, P = 1 and P = 1.001 (OLO_INDEXING 1.2).
const FIRST: u32 = 34_200_000;
const SECOND: u32 = 34_200_100;

/// A node that answers `eth_gasPrice` with `price`, or with an error when there is none, and every `eth_call` with the
/// largest word (an allowance no approval need raise); the methods it was asked, in order.
async fn node(price: Option<u128>) -> (Rpc, Arc<Mutex<Vec<String>>>) {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let kept = Arc::clone(&asked);
    let app = Router::new().route(
        "/",
        post(move |axum::Json(request): axum::Json<Value>| {
            let kept = Arc::clone(&kept);
            async move {
                let method = request["method"].as_str().unwrap().to_owned();
                let mut answer = json!({ "jsonrpc": "2.0", "id": request["id"] });
                match (method.as_str(), price) {
                    ("eth_gasPrice", Some(wei)) => answer["result"] = json!(format!("{wei:#x}")),
                    ("eth_call", _) => answer["result"] = json!(format!("{:#066x}", U256::MAX)),
                    _ => answer["error"] = json!({ "code": -32_601, "message": "no such method" }),
                }
                kept.lock().unwrap().push(method);
                axum::Json(answer)
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.ok() });
    let url = url::Url::parse(&format!("http://{addr}")).unwrap();
    (Rpc::new(url).unwrap(), asked)
}

/// A thick client of `source` on `rpc` whose router's WETH is `weth`.
fn client(
    source: &Arc<IndexerSource>,
    rpc: Rpc,
    weth: Option<TokenId>,
    usd: Option<UsdSettings>,
) -> Client {
    let meta = meta("devnet-full").unwrap();
    let mode = Mode::Thick {
        source: Arc::clone(source),
        options: ThickOptions {
            seed: Seed::Fixed(1),
            usd,
        },
    };
    let config = ChainConfig {
        chain_id: 31_337,
        book: meta.book,
        router: meta.config.router.unwrap(),
        broker_factory: None,
        flip_factory: None,
        weth,
        fee_on_transfer: BTreeSet::new(),
    };
    Client::new(mode, rpc, config)
}

/// A FOK buy of 300,000 base (BACKEND_API 3.2: an exact output is FOK).
fn buy() -> TakeRequest {
    TakeRequest::new(MARKET, Fixed::BaseOut(U256::from(300_000u32)), None)
}

async fn quoted(client: &Client) -> EngineQuote {
    let taker = client.taker();
    match taker.quote(&buy(), None, Funding::Wallet, None, None).await {
        Ok(Quote::Engine(q)) => *q,
        other => panic!("a thick client's quote: {other:?}"),
    }
}

/// The ticks a quote fills, and its quote amount before the fee.
fn filled(source: &IndexerSource, quote: &EngineQuote) -> (Vec<u32>, U256) {
    let ticks = source.read(|s| {
        let tick = |order: &OrderKey| match order {
            OrderKey::Pool(key) => s.book().position(*key).unwrap().tick.0,
            OrderKey::Batch(..) => panic!("market 11 has no sub-order ask"),
        };
        let fills = &quote.take.outcome.fills;
        fills.iter().map(|f| tick(&f.order)).collect()
    });
    (ticks.unwrap(), quote.take.outcome.quote)
}

async fn source() -> Arc<IndexerSource> {
    Arc::new(follow(Mock::devnet(300, 400, Fault::None)).await)
}

/// Spec: TRANSACTIONS 3 ("What gas costs": the gas × the chain's gas price, a WETH quote needing no USD price; "Without
/// a gas price": by price alone); BACKEND_API 3.4 (the quote is of the take as it would be sent)
#[tokio::test]
async fn a_quote_counts_gas_at_the_nodes_price_and_says_when_it_has_none() {
    let source = source().await;
    let by_price = (vec![FIRST, SECOND], U256::from(300_200u32));
    let (rpc, asked) = node(Some(1)).await;
    let quote = quoted(&client(&source, rpc.clone(), Some(QUOTE), None)).await;
    assert_eq!(
        quote.gas_price,
        GasPrice::new(U256::from(1u8), U256::from(1u8))
    );
    assert_eq!(
        filled(&source, &quote),
        (vec![SECOND], U256::from(300_300u32))
    );
    assert_eq!(*asked.lock().unwrap(), ["eth_gasPrice"]);
    // A node that gives no price.
    let (silent, _) = node(None).await;
    let quote = quoted(&client(&source, silent, Some(QUOTE), None)).await;
    assert_eq!(quote.gas_price, None);
    assert_eq!(filled(&source, &quote), by_price);
    // A router without a WETH, and a quote token that is no WETH and has no USD price.
    for weth in [None, Some(BASE)] {
        let quote = quoted(&client(&source, rpc.clone(), weth, None)).await;
        assert_eq!(quote.gas_price, None);
        assert_eq!(filled(&source, &quote), by_price);
    }
}

/// Spec: TRANSACTIONS 3 ("What gas costs": the gas price × the native token's USD price ÷ the quote token's); IS
/// ALGORITHMS 4 (step 1: a stablecoin is 1 USD a whole token); CONFIG 4.1 (the chain's list, or the operator's)
#[tokio::test]
async fn gas_is_priced_by_the_usd_settings_of_the_client() {
    let first = source().await;
    let address = |id| first.read(|s| s.book().token(id).unwrap().address).unwrap();
    let (base, quote) = (address(BASE), address(QUOTE));
    let token = |id: TokenId, address: Address, decimals: u8| {
        json!({ "tokenId": id.0, "address": format!("{address:#x}"), "symbol": null, "name": null,
                "decimals": decimals, "metadataBlock": REGISTERED })
    };
    let tokens = json!([token(BASE, base, 18), token(QUOTE, quote, 6)]);
    // `/events` serves the block, where the mock writes the tokens.
    let mock = Mock::devnet(300, 440, Fault::None);
    mock.tokens.lock().unwrap().insert(REGISTERED, tokens);
    let source = Arc::new(follow(mock).await);
    // Both tokens at 1 USD a whole token, the native one (WETH, the base token here) of 18 decimals and the quote token
    // of 6: a wei of native is 10^-12 of a wei of the quote token, and 10^12 wei a unit of gas is 1.
    let (rpc, _) = node(Some(1_000_000_000_000)).await;
    let usd = UsdSettings {
        stablecoins: [base, quote].into(),
        ..usd_settings(31_337)
    };
    let priced = quoted(&client(&source, rpc.clone(), Some(BASE), Some(usd))).await;
    assert_eq!(
        priced.gas_price,
        GasPrice::new(U256::from(1u8), U256::from(1u8))
    );
    assert_eq!(filled(&source, &priced).0, [SECOND]);
    // The chain's own list, which has neither, prices neither.
    let unpriced = quoted(&client(&source, rpc, Some(BASE), None)).await;
    assert_eq!(unpriced.gas_price, None);
    assert_eq!(filled(&source, &unpriced).0, [FIRST, SECOND]);
}

/// The positions a main names on the router.
fn listed(data: &[u8]) -> Vec<u32> {
    let Ok(Call::Router(router)) = decode_call(Target::Router, data) else {
        panic!("a router call")
    };
    let take = router.one_take().unwrap();
    let position = |item| match item {
        ListItem::Pool(entry) => entry.pos.0,
        ListItem::Batch(_) => panic!("market 11 has no sub-order ask"),
    };
    take.list.items().map(position).collect()
}

/// Spec: TRANSACTIONS 3 ("Which takes": every IOC and FOK take is picked with gas counted, a `LIMIT GTC` by price
/// alone); BACKEND_API 3.6 (a build)
#[tokio::test]
async fn a_build_reads_the_gas_price_where_its_take_weighs_gas() {
    let source = source().await;
    let (rpc, asked) = node(Some(1)).await;
    let client = client(&source, rpc, Some(QUOTE), None);
    let maker = QuoteMaker {
        from: Address::repeat_byte(0xaa),
        via: None,
    };
    let version = VersionNo(1);
    let market = client.taker().market(maker, &buy(), Funding::Wallet);
    let bounds = ConfirmedBounds {
        limit_tick: Some(Tick(SECOND)),
        version: Some(version),
        max_in: Some(U256::from(310_000u32)),
        min_out: Some(U256::from(300_000u32)),
        max_extra_out: Some(U256::ZERO),
        ..ConfirmedBounds::default()
    };
    let txs = client.prepare(&market, &bounds, None).await.unwrap();
    // The second ask is the first the call names: the first one, by price, is not worth its gas.
    let at = |pos: u32| {
        let find = source.read(|s| {
            let mut all = s.book().positions();
            all.find(|((m, _, p), r)| *m == MARKET && p.0 == pos && !r.open.is_zero())
                .map(|(_, r)| r.tick.0)
        });
        find.unwrap().unwrap()
    };
    assert_eq!(at(listed(&txs.last().unwrap().data)[0]), SECOND);
    let calls = |asked: &Mutex<Vec<String>>| {
        let asked = asked.lock().unwrap();
        asked.iter().filter(|m| *m == "eth_gasPrice").count()
    };
    assert_eq!(calls(&asked), 1);
    let rest = Intent {
        action: Action::Order {
            side: Side::Buy,
            order_type: OrderType::Limit,
            time_in_force: Some(TimeInForce::Gtc),
            amount: Amount::Quantity(U256::from(300_000u32)),
        },
        max_flips: None,
        ..market
    };
    let bounds = ConfirmedBounds {
        limit_tick: Some(Tick(SECOND)),
        version: Some(version),
        ..ConfirmedBounds::default()
    };
    client.prepare(&rest, &bounds, None).await.unwrap();
    assert_eq!(calls(&asked), 1);
}
