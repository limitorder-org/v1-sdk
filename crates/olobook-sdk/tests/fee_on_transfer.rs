//! The output tokens a caller knows to take a fee on transfer, `ChainConfig::fee_on_transfer` (TRANSACTIONS 2, "Output
//! tokens that take a fee on transfer"; 5, "the SDK's own configuration", check 6): the one list a client's checks
//! before signing read, on the facts it reads on its own node, and a thick client's builder reads. A thin client's
//! checks refuse a router swap a mock backend built with a hard `minOut` on a listed output token, the market's base
//! for a buy and its quote for a sell, and sign it otherwise. A thick client, following the mock indexing service over
//! devnet-full, refuses the same request in its builder and in its checks alike. The node is a mock on 127.0.0.1
//! (CONTRIBUTING.md R28) that answers what those reads ask: its chain, the book's `configOf` and `tokenAddr`, and a
//! token's `allowance`.

#![cfg(test)]

#[path = "support/mock_backend.rs"]
mod mock_backend;
#[expect(
    dead_code,
    reason = "these tests follow the mock without a fault; its faults are the indexer tests'"
)]
mod support;

use alloy_primitives::{Address, U256, address, hex, keccak256};
use axum::extract::State;
use axum::routing::post;
use axum::{Json, Router};
use mock_backend::{Backend, CHAIN};
use olobook_conformance::meta;
use olobook_core::engine::build::BuildError;
use olobook_core::engine::overlay::Overlay;
use olobook_core::engine::quote::TakeRequest;
use olobook_core::protocol::calls::{Call, RouterCall, Swap, Target, decode_call, encode_call};
use olobook_core::protocol::ids::{MarketId, Pos, Tick, TokenId, VersionNo};
use olobook_core::protocol::intent::{ConfirmedBounds, Fixed, Funding};
use olobook_core::protocol::params::{Tag, TakeParams, mode};
use olobook_core::protocol::router_words::{Amounts, Dest};
use olobook_core::protocol::take_list::{PoolEntry, TakeList};
use olobook_core::protocol::verify::{Facts, Need, Refusal, Verified, verify_response};
use olobook_sdk::backend::BackendSource;
use olobook_sdk::error::SdkError;
use olobook_sdk::facts::{ChainConfig, read};
use olobook_sdk::indexer::IndexerSource;
use olobook_sdk::rpc::{BlockRef, Rpc};
use olobook_sdk::trade::{Client, Mode, QuoteMaker, Seed, ThickOptions};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use support::mock_indexer::{Fault, Mock, follow};

fn u(v: u64) -> U256 {
    U256::from(v)
}

/// The wallet that takes.
const FROM: Address = address!("000000000000000000000000000000000000000c");
/// The same wallet as a take's maker, through no clone.
const MAKER: QuoteMaker = QuoteMaker {
    from: FROM,
    via: None,
};
/// The SDK's clock: the routers' deadlines are after it.
const NOW: u64 = 1_000;

/// What the mock node holds of its chain: the chain's id, the book, each market's C and each token's address.
struct Chain {
    id: u64,
    book: Address,
    configs: BTreeMap<u32, U256>,
    tokens: BTreeMap<u32, Address>,
}

/// An entry's selector: the first four bytes of the keccak-256 of its signature (the Solidity ABI).
fn selector(signature: &str) -> [u8; 4] {
    let hash = keccak256(signature.as_bytes());
    [hash[0], hash[1], hash[2], hash[3]]
}

/// The word a call of `data` on `to` returns: the book's `configOf(marketId)`, the market's C, and `tokenAddr(id)`,
/// the token's address (OLO_INDEXING 1.1, 1.3; v1-core `IOloBook`, `IOloBookBase`); any token's `allowance(owner,
/// spender)`, all ones, which covers any need (TRANSACTIONS 4: no approval). None for any other call.
fn word(chain: &Chain, to: Address, data: &[u8]) -> Option<U256> {
    let head = data.get(..4)?;
    let id = || u32::try_from(U256::from_be_slice(data.get(4..36)?)).ok();
    if to == chain.book && head == selector("configOf(uint32)") {
        chain.configs.get(&id()?).copied()
    } else if to == chain.book && head == selector("tokenAddr(uint256)") {
        let token = chain.tokens.get(&id()?)?;
        Some(U256::from_be_slice(token.as_slice()))
    } else if head == selector("allowance(address,address)") {
        Some(U256::MAX)
    } else {
        None
    }
}

async fn answer(State(chain): State<Arc<Chain>>, Json(body): Json<Value>) -> Json<Value> {
    let result = match body["method"].as_str() {
        Some("eth_chainId") => Some(json!(format!("{:#x}", chain.id))),
        Some("eth_call") => {
            let call = &body["params"][0];
            let to = call["to"].as_str().and_then(|a| a.parse::<Address>().ok());
            let data = call["data"].as_str().and_then(|d| hex::decode(d).ok());
            to.zip(data)
                .and_then(|(to, data)| word(&chain, to, &data))
                .map(|w| json!(format!("0x{}", hex::encode(w.to_be_bytes::<32>()))))
        }
        _ => None,
    };
    Json(match result {
        Some(result) => json!({ "jsonrpc": "2.0", "id": body["id"], "result": result }),
        None => {
            json!({ "jsonrpc": "2.0", "id": body["id"], "error": { "code": -32601, "message": "not answered" } })
        }
    })
}

/// The mock node of `chain`, served until the test's runtime ends.
async fn node(chain: Chain) -> Rpc {
    let app = Router::new()
        .route("/", post(answer))
        .with_state(Arc::new(chain));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.ok() });
    Rpc::new(url::Url::parse(&format!("http://{addr}")).unwrap()).unwrap()
}

/// The thin client's book and router.
const BOOK: Address = Address::repeat_byte(0xb0);
const ROUTER: Address = Address::repeat_byte(0xa0);
/// Market 1 of the thin chain, its base token 1 and its quote token 2, each with its address.
const MARKET: MarketId = MarketId(1);
const BASE: (TokenId, Address) = (TokenId(1), Address::repeat_byte(0x0a));
const QUOTE: (TokenId, Address) = (TokenId(2), Address::repeat_byte(0x0b));
/// The ask a buy takes and the bid a sell takes, each a pool order of the market's current version.
const ASK: u32 = 34_334_567;
const BID: u32 = 34_334_500;

/// Market 1's C, as `configOf(1)` gives it (OLO_INDEXING 1.1): baseId 1 | quoteId 2 << 32 | spacing 1 << 64 |
/// minQuote 1 << 74 | makerBps 5,000 << 174 | feePpm 50 << 188 | version 1 << 208 | marketId 1 << 224.
fn c() -> U256 {
    u(1) | (u(2) << 32)
        | (u(1) << 64)
        | (u(1) << 74)
        | (u(5_000) << 174)
        | (u(50) << 188)
        | (u(1) << 208)
        | (u(1) << 224)
}

/// A router swap on market 1's current version (TRANSACTIONS 2's first row): its take word, amounts and list; to
/// the user (recipient 0), its deadline 2,000, nothing unwrapped.
fn swap(take: TakeParams, amounts: Amounts, entry: PoolEntry) -> Swap {
    Swap {
        c: c(),
        take,
        amounts,
        dest: Dest {
            recipient: Address::ZERO,
            deadline: 2_000,
            unwrap: false,
        },
        list: TakeList::pool([entry]).unwrap(),
    }
}

/// A buy of exactly 1,111,000 base, FOK (BACKEND_API 3.2: an exact output), OLO_ROUTER's exact-out recipe: A
/// 1,120,000 with maxLeft 9,000 at the ask, amountIn 2,700,000, amountOut the target, 1,111,000 (BACKEND_API 3.5).
fn buy() -> (Fixed, Swap) {
    let take = TakeParams {
        buy_base: true,
        amount: u(1_120_000),
        mode: mode::FOK,
        max_left: u(9_000),
        router: 0,
        tag: Tag::default(),
    };
    let amounts = Amounts {
        amount_in: u(2_700_000),
        amount_out: u(1_111_000),
    };
    let entry = PoolEntry {
        pos: Pos(1),
        tick: ASK,
    };
    (Fixed::BaseOut(u(1_111_000)), swap(take, amounts, entry))
}

/// The bounds of the buy (TRANSACTIONS 1: a router swap's limitTick, maxIn, minOut and its rounding bound; the
/// version), its `minOut` given: what the recipe holds, within 9,000 of extra output (BACKEND_API 3.5).
fn buy_bounds(min_out: U256) -> ConfirmedBounds {
    ConfirmedBounds {
        limit_tick: Some(Tick(ASK)),
        version: Some(VersionNo(1)),
        max_in: Some(u(2_700_000)),
        min_out: Some(min_out),
        max_extra_out: Some(u(9_000)),
        deadline: Some(5_000),
        ..ConfirmedBounds::default()
    }
}

/// A sell of exactly 1,000,000 base, IOC (BACKEND_API 3.2: an exact input): A 1,000,000 at the bid, no maxLeft,
/// amountIn 1,000,000 and amountOut the request's `minOut` (TRANSACTIONS 2: the router enforces `amountOut`).
fn sell(min_out: U256) -> (Fixed, Swap) {
    let take = TakeParams {
        buy_base: false,
        amount: u(1_000_000),
        mode: 0,
        max_left: U256::ZERO,
        router: 0,
        tag: Tag::default(),
    };
    let amounts = Amounts {
        amount_in: u(1_000_000),
        amount_out: min_out,
    };
    let entry = PoolEntry {
        pos: Pos(2),
        tick: BID,
    };
    (Fixed::BaseIn(u(1_000_000)), swap(take, amounts, entry))
}

/// The bounds of the sell, its `minOut` given: all of it sold (`maxUnsold` 0, BACKEND_API 3.5).
fn sell_bounds(min_out: U256) -> ConfirmedBounds {
    ConfirmedBounds {
        limit_tick: Some(Tick(BID)),
        version: Some(VersionNo(1)),
        max_in: Some(u(1_000_000)),
        min_out: Some(min_out),
        max_unsold: Some(U256::ZERO),
        deadline: Some(5_000),
        ..ConfirmedBounds::default()
    }
}

/// A thin client's checks of `swap` as a mock backend builds it for the market take of `fixed` under `bounds`, the
/// client's list `listed`: the build's transactions, the facts read on the client's node, then TRANSACTIONS 5's
/// checks, the reads and the checks `Client::submit` makes before it signs.
async fn thin_checks(
    (fixed, swap): (Fixed, Swap),
    bounds: &ConfirmedBounds,
    listed: &[TokenId],
) -> Result<Verified, Refusal> {
    let data = encode_call(&Call::Router(RouterCall::Swap(swap))).unwrap();
    let backend = Arc::new(Backend::default());
    *backend.transactions.lock().unwrap() = Some(json!([{
        "kind": "main", "chainId": CHAIN, "from": format!("{FROM:#x}"), "to": format!("{ROUTER:#x}"),
        "value": "0", "data": format!("0x{}", hex::encode(&data)),
    }]));
    let url = mock_backend::serve(backend).await;
    let api = BackendSource::new(url, CHAIN.to_string()).unwrap();
    let rpc = node(Chain {
        id: CHAIN,
        book: BOOK,
        configs: BTreeMap::from([(MARKET.0, c())]),
        tokens: BTreeMap::from([(BASE.0.0, BASE.1), (QUOTE.0.0, QUOTE.1)]),
    })
    .await;
    let config = ChainConfig {
        chain_id: CHAIN,
        book: BOOK,
        router: ROUTER,
        broker_factory: None,
        flip_factory: None,
        weth: None,
        fee_on_transfer: listed.iter().copied().collect(),
    };
    let client = Client::new(Mode::Thin { backend: api }, rpc, config);
    let req = TakeRequest::new(MARKET, fixed, None);
    let intent = client.taker().market(MAKER, &req, Funding::Wallet);
    let txs = client.prepare(&intent, bounds, None).await.unwrap();
    let facts = read(
        client.rpc(),
        client.config(),
        &intent,
        &txs,
        BlockRef::Latest,
        NOW,
    )
    .await
    .unwrap();
    verify_response(&intent, bounds, &facts, &txs)
}

/// The checks' answer to a swap they sign (TRANSACTIONS 5): the main decoded, and what it pulls from the wallet, its
/// input token, `input`, up to its amountIn, from the router (check 8; TRANSACTIONS 4).
fn signed(swap: &Swap, input: Address, router: Address) -> Result<Verified, Refusal> {
    Ok(Verified {
        main: Call::Router(RouterCall::Swap(swap.clone())),
        needs: vec![Need {
            token: input,
            spender: router,
            amount: swap.amounts.amount_in,
        }],
    })
}

const MIN_OUT: Refusal = Refusal::Bound { which: "minOut" };

/// Spec: TRANSACTIONS 5 (the SDK's own configuration lists the output tokens its caller knows to take a fee on
/// transfer, empty unless the caller gives one; check 6: on a router call, a `minOut` above 0 on such an output token
/// is refused; check 8, what the main pulls), 2 ("Output tokens that take a fee on transfer"; the router row: a buy
/// pays quote for base); BACKEND_API 3.6 (a build's transactions): a thin client's checks of a backend's buy refuse its
/// hard `minOut` when the client lists the base, its output, and sign it when the list is empty, when it lists only
/// the quote, the buy's input, and when the `minOut` is 0
#[tokio::test]
async fn a_thin_buys_hard_min_out_on_a_listed_base_is_refused() {
    let hard = buy_bounds(u(1_111_000));
    assert_eq!(thin_checks(buy(), &hard, &[BASE.0]).await, Err(MIN_OUT));
    let (_, swap) = buy();
    let signed = signed(&swap, QUOTE.1, ROUTER);
    assert_eq!(thin_checks(buy(), &hard, &[]).await, signed);
    assert_eq!(thin_checks(buy(), &hard, &[QUOTE.0]).await, signed);
    let none_held = buy_bounds(U256::ZERO);
    assert_eq!(thin_checks(buy(), &none_held, &[BASE.0]).await, signed);
}

/// Spec: TRANSACTIONS 5 (the SDK's own configuration lists the output tokens its caller knows to take a fee on
/// transfer; check 6: on a router call, a `minOut` above 0 on such an output token is refused; check 8, what the main
/// pulls), 2 ("Output tokens that take a fee on transfer"; the router row: a sell pays base for quote);
/// BACKEND_API 3.6: a thin client's checks of a backend's sell refuse its hard `minOut` when the client lists the
/// quote, its output, and sign it when the list is empty, when it lists only the base, the sell's input, and when the
/// `minOut` is 0
#[tokio::test]
async fn a_thin_sells_hard_min_out_on_a_listed_quote_is_refused() {
    let min_out = u(2_300_000);
    let hard = sell_bounds(min_out);
    assert_eq!(
        thin_checks(sell(min_out), &hard, &[QUOTE.0]).await,
        Err(MIN_OUT)
    );
    let (_, swap) = sell(min_out);
    let signed_hard = signed(&swap, BASE.1, ROUTER);
    assert_eq!(thin_checks(sell(min_out), &hard, &[]).await, signed_hard);
    assert_eq!(
        thin_checks(sell(min_out), &hard, &[BASE.0]).await,
        signed_hard
    );
    let (_, none_held) = sell(U256::ZERO);
    assert_eq!(
        thin_checks(sell(U256::ZERO), &sell_bounds(U256::ZERO), &[QUOTE.0]).await,
        signed(&none_held, BASE.1, ROUTER)
    );
}

/// devnet-full's market 11 (testdata/streams/devnet-full), its one version 1 at spacing 1: within tick 34,200,100,
/// pool asks of 100,000 base at 34,200,000 and 600,000 at 34,200,100, which a buy takes.
const ASKS_MARKET: MarketId = MarketId(11);
/// devnet-full's market 8, its one version 1 at spacing 1: a pool bid of 3,000,000 base at tick 36,549,900, which a
/// sell takes.
const BIDS_MARKET: MarketId = MarketId(8);

/// A thick client on the state the source followed from the mock to devnet-full's last block, its list `market`'s base
/// when `buy`, else its quote: a buy's output and a sell's (TRANSACTIONS 2's router row). Its node answers the market's
/// C and its tokens' addresses as that state holds them; the base and the quote, each its id and address.
async fn thick(
    market: MarketId,
    buy: bool,
) -> (
    Client,
    Arc<IndexerSource>,
    (TokenId, Address),
    (TokenId, Address),
) {
    let meta = meta("devnet-full").unwrap();
    let source = Arc::new(follow(Mock::devnet(300, 400, Fault::None)).await);
    let (c, base, quote) = source
        .read(|s| {
            let m = s.book().market(market).unwrap();
            let c = Overlay::new(s)
                .config_word((market, m.current_version))
                .unwrap();
            let token = |id: TokenId| (id, s.book().token(id).unwrap().address);
            (c, token(m.base_id), token(m.quote_id))
        })
        .unwrap();
    let rpc = node(Chain {
        id: 31_337,
        book: meta.book,
        configs: BTreeMap::from([(market.0, c)]),
        tokens: BTreeMap::from([(base.0.0, base.1), (quote.0.0, quote.1)]),
    })
    .await;
    let config = ChainConfig {
        chain_id: 31_337,
        book: meta.book,
        router: meta.config.router.unwrap(),
        broker_factory: meta.config.broker_factory,
        flip_factory: meta.config.flip_factory,
        weth: None,
        fee_on_transfer: BTreeSet::from([if buy { base.0 } else { quote.0 }]),
    };
    let mode = Mode::Thick {
        source: Arc::clone(&source),
        options: ThickOptions {
            seed: Seed::Fixed(1),
            usd: None,
        },
    };
    (Client::new(mode, rpc, config), source, base, quote)
}

/// One request on `market`, a buy when `buy`, on one client's list, which holds the request's output: the thick
/// builder refuses it, and the checks before signing refuse a main that carries its `minOut`, the same request's build
/// with a `minOut` of 0, tampered to carry the hard one as its amountOut. With the list emptied, the checks sign that
/// main, pulling its input up to its amountIn.
async fn builder_and_checks_alike(
    market: MarketId,
    buy: bool,
    fixed: Fixed,
    hard: ConfirmedBounds,
) {
    let (client, source, base, quote) = thick(market, buy).await;
    let router = client.config().router;
    let req = TakeRequest::new(market, fixed, None);
    let intent = client.taker().market(MAKER, &req, Funding::Wallet);
    let built = client.prepare(&intent, &hard, None).await;
    assert!(
        matches!(
            built,
            Err(SdkError::Build(BuildError::Unenforceable {
                constraint: "minOut"
            }))
        ),
        "{built:?}"
    );
    let none_held = ConfirmedBounds {
        min_out: Some(U256::ZERO),
        ..hard
    };
    let mut txs = client.prepare(&intent, &none_held, None).await.unwrap();
    let main = txs.last_mut().unwrap();
    let Ok(Call::Router(RouterCall::Swap(mut swap))) = decode_call(Target::Router, &main.data)
    else {
        panic!("a router swap");
    };
    swap.amounts.amount_out = hard.min_out.unwrap();
    main.data = encode_call(&Call::Router(RouterCall::Swap(swap.clone()))).unwrap();
    let facts = read(
        client.rpc(),
        client.config(),
        &intent,
        &txs,
        BlockRef::Latest,
        NOW,
    )
    .await
    .unwrap();
    assert_eq!(verify_response(&intent, &hard, &facts, &txs), Err(MIN_OUT));
    let unlisted = Facts {
        fee_on_transfer: BTreeSet::new(),
        ..facts
    };
    let input = if buy { quote.1 } else { base.1 };
    assert_eq!(
        verify_response(&intent, &hard, &unlisted, &txs),
        signed(&swap, input, router)
    );
    drop(client);
    if let Ok(source) = Arc::try_unwrap(source) {
        source.shutdown().await;
    }
}

/// Spec: TRANSACTIONS 2 ("Output tokens that take a fee on transfer": a hard `minOut` on a flagged output token is
/// refused, `unenforceable`; the router row: a buy pays quote for base), 5 (the SDK's own configuration lists them;
/// check 6 refuses a hard `minOut` on one, as the builder does; check 8, what the main pulls), 1 (each refused by the
/// bound's name): a thick client listing market 11's base refuses a buy of exactly 300,000 base with a hard `minOut`
/// of 300,000 in its builder, and its checks refuse that request's main
#[tokio::test]
async fn a_thick_buys_hard_min_out_on_a_listed_base_is_refused_by_the_builder_and_the_checks() {
    let hard = ConfirmedBounds {
        limit_tick: Some(Tick(34_200_100)),
        version: Some(VersionNo(1)),
        max_in: Some(u(400_000)),
        min_out: Some(u(300_000)),
        max_extra_out: Some(U256::ZERO),
        ..ConfirmedBounds::default()
    };
    builder_and_checks_alike(ASKS_MARKET, true, Fixed::BaseOut(u(300_000)), hard).await;
}

/// Spec: TRANSACTIONS 2 ("Output tokens that take a fee on transfer": a hard `minOut` on a flagged output token is
/// refused, `unenforceable`; the router row: a sell pays base for quote), 5 (the SDK's own configuration lists them;
/// check 6 refuses a hard `minOut` on one, as the builder does; check 8, what the main pulls), 1 (each refused by the
/// bound's name): a thick client listing market 8's quote refuses a sell of exactly 1,000,000 base with a hard
/// `minOut` of 600,000,000 in its builder, and its checks refuse that request's main
#[tokio::test]
async fn a_thick_sells_hard_min_out_on_a_listed_quote_is_refused_by_the_builder_and_the_checks() {
    let hard = ConfirmedBounds {
        limit_tick: Some(Tick(36_549_900)),
        version: Some(VersionNo(1)),
        max_in: Some(u(1_000_000)),
        min_out: Some(u(600_000_000)),
        max_unsold: Some(U256::ZERO),
        ..ConfirmedBounds::default()
    };
    builder_and_checks_alike(BIDS_MARKET, false, Fixed::BaseIn(u(1_000_000)), hard).await;
}
