//! The backend client's typed reads against the mock backend on 127.0.0.1 (CONTRIBUTING.md R28; BACKEND_API 1.1, 1.3,
//! 1.4, 2, 3.4, 4.3, 5.1, 5.3): each asks its path with its section's parameters, `minBlock` when given, and reads the
//! answer into its type.

#![cfg(test)]

#[path = "support/mock_backend.rs"]
mod mock_backend;

use std::sync::Arc;

use alloy_primitives::{Address, U256};
use mock_backend::{Backend, CHAIN};
use olobook_sdk::backend::BackendSource;
use olobook_sdk::backend::types::{
    BrokerPage, DepthQuery, Interval, KlineRange, MarketPage, MyTrade, OrderKind, OrderLookup,
    OrderPage, OrderStatus, QuoteQuery, TradePage, TradesQuery,
};
use olobook_sdk::core::protocol::ids::{MarketId, Pos, Slot, Tick, TokenId, VersionNo};
use olobook_sdk::core::protocol::intent::{Amount, Side};
use olobook_sdk::error::BackendError;

/// The mock backend and a client of it.
async fn backend() -> (Arc<Backend>, BackendSource) {
    let backend = Arc::new(Backend::default());
    let url = mock_backend::serve(Arc::clone(&backend)).await;
    let client = BackendSource::new(url, CHAIN.to_string()).unwrap();
    (backend, client)
}

/// The last request the mock was asked, without the chain's prefix.
fn last(backend: &Backend) -> String {
    let requests = backend.requests.lock().unwrap();
    let prefix = format!("/v1/{CHAIN}/");
    requests
        .last()
        .unwrap()
        .trim_start_matches(&prefix)
        .to_owned()
}

/// Spec: BACKEND_API 1.1 (`GET /v1/info`, outside every chain's path: the backend's version, each chain's path,
/// `generation` and `reducerVersion`)
#[tokio::test]
async fn info_is_read_outside_the_chains_path() {
    let (backend, api) = backend().await;
    let info = api.info().await.unwrap();
    assert_eq!(last(&backend), "/v1/info");
    assert_eq!(info.version, "0.0.0-dev");
    let chain = &info.chains[0];
    assert_eq!(
        (chain.chain_id, chain.path.as_str(), chain.generation),
        (CHAIN, "1", Some(1))
    );
}

/// Spec: BACKEND_API 1.3 (`exchangeInfo`: `{ view, listing, markets, next }`; `includeProprietary`, false unless the
/// request says), 1.4 (`minBlock` on any request), 2 (`depth`: market, `limit`, `crossing`, `version`; its
/// answer's `jitBids` and `jitAsks`, levels as `bids`', without their orders unless asked)
#[tokio::test]
async fn markets_and_depth_send_their_parameters() {
    let (backend, api) = backend().await;
    let all = MarketPage::default();
    let info = api.exchange_info(false, all, Some(90)).await.unwrap();
    assert_eq!(
        last(&backend),
        "exchangeInfo?includeProprietary=false&minBlock=90"
    );
    assert_eq!(info.view.block, 100);
    assert_eq!(
        info.value
            .markets
            .iter()
            .map(|m| (m.market_id, m.symbol.as_str(), m.default, m.base.token_id))
            .collect::<Vec<_>>(),
        [(MarketId(1), "WETH-USDC", true, TokenId(1))]
    );
    let listing = info.value.listing.unwrap();
    assert_eq!((listing.fee_floor_ppm, listing.maker_bps), (100, 5_000));
    let five = DepthQuery {
        limit: Some(5),
        ..DepthQuery::default()
    };
    let depth = api.depth(MarketId(1), five, None).await.unwrap();
    assert_eq!(
        last(&backend),
        "depth?marketId=1&limit=5&crossing=false&orders=false"
    );
    assert_eq!(depth.value.bids[0].tick, Tick(26_249_990));
    assert_eq!(
        depth.value.asks[0].base,
        U256::from(2_000_000_000_000_000_000u64)
    );
    let jit = &depth.value.jit_bids[0];
    assert_eq!(
        (jit.tick, jit.base, jit.orders.as_ref()),
        (
            Tick(26_249_800),
            U256::from(200_320_256_204_963_971u64),
            None
        )
    );
    let crossing = DepthQuery {
        crossing: true,
        version: Some(VersionNo(1)),
        ..DepthQuery::default()
    };
    api.depth(MarketId(1), crossing, None).await.unwrap();
    assert_eq!(
        last(&backend),
        "depth?marketId=1&crossing=true&version=1&orders=false"
    );
}

/// Spec: BACKEND_API 1.5 (`400 -1100` names the parameter in `details.param`), 2 (`depth` has no `merged`): asked for,
/// it is sent, and the API's refusal is the caller's
#[tokio::test]
async fn a_merged_depth_is_sent_and_refused() {
    let (backend, api) = backend().await;
    let merged = DepthQuery {
        merged: true,
        ..DepthQuery::default()
    };
    let refused = api.depth(MarketId(1), merged, None).await.unwrap_err();
    assert_eq!(
        last(&backend),
        "depth?marketId=1&merged=true&crossing=false&orders=false"
    );
    let BackendError::Api {
        status,
        code,
        details,
        ..
    } = refused
    else {
        panic!("{refused:?}")
    };
    assert_eq!((status, code), (400, -1100));
    assert_eq!(details.unwrap()["param"], "merged");
}

/// Spec: BACKEND_API 2 (`depth`'s `orders`; "A level's orders": each level `[price, tick, baseAmount, orders]`, their
/// `quantity` summing to `baseAmount`; a book order's `{ marketId, version, kind, pos, slot, index, maker, owner,
/// quantity }`, pool orders first; a JIT order's `{ marketId, maker, owner, orderListId, quantity }`)
#[tokio::test]
async fn depth_with_orders_reads_each_levels_orders() {
    let (backend, api) = backend().await;
    let query = DepthQuery {
        orders: true,
        ..DepthQuery::default()
    };
    let depth = api.depth(MarketId(1), query, None).await.unwrap().value;
    assert_eq!(
        last(&backend),
        "depth?marketId=1&crossing=false&orders=true"
    );
    let ask = &depth.asks[0];
    let orders = ask.orders.as_ref().unwrap();
    let total = orders
        .iter()
        .try_fold(U256::ZERO, |sum, o| sum.checked_add(o.quantity));
    assert_eq!(total, Some(ask.base));
    let (clone, other) = (Address::with_last_byte(0x1d), Address::with_last_byte(0x1c));
    assert_eq!(
        orders
            .iter()
            .map(|o| (o.kind.clone(), o.pos, o.slot, o.index, o.maker, o.owner))
            .collect::<Vec<_>>(),
        [
            (OrderKind::Pool, Some(Pos(4)), None, None, clone, other),
            (OrderKind::Batch, None, Some(Slot(9)), Some(0), other, other),
        ]
    );
    let jit = &depth.jit_bids[0];
    let pending = &jit.orders.as_ref().unwrap()[0];
    assert_eq!(
        (pending.maker, pending.owner, pending.quantity),
        (
            Address::with_last_byte(0xe),
            Address::with_last_byte(0xc),
            jit.base
        )
    );
    assert_eq!(
        pending.order_list_id,
        "0x000000000000000000000000000000000000000e:1"
    );
}

/// Spec: BACKEND_API 2 (`trades`: market or none, `includeProprietary` (1.3), `before`, `after` or `fromBlock`,
/// `limit`, answering `{ asOfBlock, trades, next }`, each fill with its `marketId`, `takerOwner`, `maker`,
/// `makerOwner`, `rebate` and `version`; "Trades": an oldest-first page's `next` its last row's cursor, on an empty
/// page the request's own `after`, or null for `fromBlock`), 1.4 (`minBlock`)
#[tokio::test]
async fn trades_send_their_page_and_read_each_fill() {
    let (backend, api) = backend().await;
    let newest = TradesQuery {
        market: Some(MarketId(1)),
        limit: Some(5),
        ..TradesQuery::default()
    };
    let trades = api.trades(newest, Some(100)).await.unwrap();
    assert_eq!(
        last(&backend),
        "trades?marketId=1&includeProprietary=false&limit=5&minBlock=100"
    );
    assert_eq!((trades.as_of_block, trades.next), (100, None));
    let fill = &trades.trades[0];
    assert_eq!(
        (
            fill.id.as_str(),
            fill.market_id,
            fill.taker_owner,
            fill.version
        ),
        (
            "99.3.0",
            MarketId(1),
            Address::with_last_byte(0xc),
            VersionNo(1)
        )
    );
    assert_eq!(
        (fill.maker, fill.maker_owner, fill.rebate),
        (
            Address::with_last_byte(0x1d),
            Address::with_last_byte(0x1c),
            U256::from(125_005u32)
        )
    );
    let below = TradesQuery {
        market: Some(MarketId(1)),
        page: TradePage::Before("cursor-2".into()),
        ..TradesQuery::default()
    };
    api.trades(below, None).await.unwrap();
    assert_eq!(
        last(&backend),
        "trades?marketId=1&includeProprietary=false&before=cursor-2"
    );
    // Every market's fills, oldest first, followed by each page's `next`.
    let feed = |page| TradesQuery {
        include_proprietary: true,
        page,
        ..TradesQuery::default()
    };
    let first = api
        .trades(feed(TradePage::FromBlock(99)), None)
        .await
        .unwrap();
    assert_eq!(
        last(&backend),
        "trades?includeProprietary=true&fromBlock=99"
    );
    assert_eq!(
        (first.trades.len(), first.next.as_deref()),
        (1, Some("cursor-3"))
    );
    let then = TradePage::After(first.next.unwrap());
    let caught_up = api.trades(feed(then), None).await.unwrap();
    assert_eq!(
        last(&backend),
        "trades?includeProprietary=true&after=cursor-3"
    );
    assert_eq!(
        (caught_up.trades.len(), caught_up.next.as_deref()),
        (0, Some("cursor-3"))
    );
    let early = api
        .trades(feed(TradePage::FromBlock(101)), None)
        .await
        .unwrap();
    assert_eq!((early.trades.len(), early.next), (0, None));
}

/// Spec: BACKEND_API 2 (`klines`: market, `interval`, `startTime`, `endTime`, `limit`), 1.4 (`minBlock`)
#[tokio::test]
async fn klines_send_their_parameters() {
    let (backend, api) = backend().await;
    let range = KlineRange {
        start: Some(1_699_999_200_000),
        end: Some(1_700_002_799_999),
        limit: Some(2),
    };
    let klines = api
        .klines(MarketId(1), Interval::M15, range, None)
        .await
        .unwrap();
    assert_eq!(
        last(&backend),
        "klines?marketId=1&interval=15m&startTime=1699999200000&endTime=1700002799999&limit=2"
    );
    assert_eq!(klines.as_of_block, Some(100));
    assert_eq!(klines.klines[0].trades, 1);
    api.klines(MarketId(1), Interval::D1, KlineRange::default(), None)
        .await
        .unwrap();
    assert_eq!(last(&backend), "klines?marketId=1&interval=1d");
}

/// Spec: BACKEND_API 2 (`ticker/24hr` and `ticker/price`: a market's, or every market's when none is named, a
/// proprietary one only with `includeProprietary=true`), 1.4 (`minBlock`)
#[tokio::test]
async fn tickers_of_one_market_or_of_all() {
    let (backend, api) = backend().await;
    let day = api.ticker_24hr(MarketId(1), Some(100)).await.unwrap();
    assert_eq!(last(&backend), "ticker/24hr?marketId=1&minBlock=100");
    assert_eq!(day.value.best_ask_tick, Some(Tick(26_250_010)));
    assert_eq!(day.value.quote_volume_usd, None);
    assert_eq!(
        (day.value.quote_fee, day.value.base_usd_price.as_deref()),
        (U256::from(125_005u64), None)
    );
    let all = MarketPage::default();
    let days = api.tickers_24hr(false, all, None).await.unwrap();
    assert_eq!(last(&backend), "ticker/24hr?includeProprietary=false");
    assert_eq!(
        (days.value.tickers, days.value.next),
        (vec![day.value], None)
    );
    let price = api.ticker_price(MarketId(1), None).await.unwrap();
    assert_eq!(last(&backend), "ticker/price?marketId=1");
    let prices = api.ticker_prices(false, all, None).await.unwrap();
    assert_eq!(last(&backend), "ticker/price?includeProprietary=false");
    assert_eq!(
        (prices.value.tickers, prices.value.next),
        (vec![price.value], None)
    );
}

/// Spec: BACKEND_API 1.3 (`exchangeInfo` a page at a time, in market id order: up to `limit` markets, those with an id
/// above `after` when it is given; `next` the `after` of the next page, null when no market follows), 2 (`ticker/24hr`
/// and `ticker/price` without a market page as it does)
#[tokio::test]
async fn the_lists_of_markets_are_read_a_page_at_a_time() {
    let (backend, api) = backend().await;
    let first = MarketPage {
        after: None,
        limit: Some(1),
    };
    // Each list's page: its markets' ids and its `next`.
    let read = async |page: MarketPage| {
        let info = api.exchange_info(true, page, Some(100)).await.unwrap();
        let info = info.value;
        let days = api.tickers_24hr(true, page, Some(100)).await.unwrap().value;
        let prices = api
            .ticker_prices(true, page, Some(100))
            .await
            .unwrap()
            .value;
        let markets: Vec<_> = info.markets.iter().map(|m| m.market_id).collect();
        let of_days: Vec<_> = days.tickers.iter().map(|t| t.market_id).collect();
        let of_prices: Vec<_> = prices.tickers.iter().map(|t| t.market_id).collect();
        assert_eq!((&of_days, days.next), (&markets, info.next));
        assert_eq!((&of_prices, prices.next), (&markets, info.next));
        (markets, info.next)
    };
    let asked = |query: &str| {
        let requests = backend.requests.lock().unwrap();
        let lists = ["exchangeInfo", "ticker/24hr", "ticker/price"];
        let expected = lists.map(|list| format!("/v1/{CHAIN}/{list}?{query}&minBlock=100"));
        assert_eq!(requests[requests.len() - 3..], expected);
    };
    let (markets, next) = read(first).await;
    asked("includeProprietary=true&limit=1");
    assert_eq!((markets, next), (vec![MarketId(1)], Some(MarketId(1))));
    let then = MarketPage {
        after: next,
        ..first
    };
    assert_eq!(read(then).await, (vec![MarketId(2)], None));
    asked("includeProprietary=true&after=1&limit=1");
    let rest = MarketPage {
        after: Some(MarketId(2)),
        limit: None,
    };
    assert_eq!(read(rest).await, (vec![], None));
    asked("includeProprietary=true&after=2");
    let all = read(MarketPage::default()).await;
    assert_eq!(all, (vec![MarketId(1), MarketId(2)], None));
    asked("includeProprietary=true");
}

/// Spec: BACKEND_API 5.1 (`tokens`: token addresses separated by commas, the rows the tokens named, by token id; one
/// that is neither a market's nor listed for the wallet is refused, `400 -1100`, `details.param` `tokens`), 1.2
/// (addresses in lower case)
#[tokio::test]
async fn an_account_is_read_for_the_tokens_named() {
    let (backend, api) = backend().await;
    let who = Address::repeat_byte(0xc);
    let [weth, usdc, other] = [0xa, 0xb, 0xabc].map(|n| {
        let word = U256::from(n as u32).to_be_bytes::<32>();
        Address::from_slice(&word[12..])
    });
    let ids = async |tokens: &[Address]| {
        let account = api.account(who, tokens, Some(100)).await?;
        let rows = account.value.balances;
        Ok::<_, BackendError>(rows.iter().map(|b| b.token_id).collect::<Vec<_>>())
    };
    let asked = |tokens: &str| {
        let me = "0x0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c";
        format!("account?address={me}&tokens={tokens}&minBlock=100")
    };
    let zeros = "0".repeat(37);
    assert_eq!(ids(&[usdc]).await.unwrap(), [TokenId(2)]);
    assert_eq!(last(&backend), asked(&format!("0x{zeros}00b")));
    let both = [TokenId(1), TokenId(2)];
    assert_eq!(ids(&[usdc, weth]).await.unwrap(), both);
    assert_eq!(
        last(&backend),
        asked(&format!("0x{zeros}00b%2C0x{zeros}00a"))
    );
    // A request's address may be written with its checksum.
    let summed = [("address", who), ("tokens", weth)];
    let summed = summed.map(|(name, address)| (name, address.to_checksum(None)));
    assert_eq!(summed[1].1, format!("0x{zeros}00A"));
    let body = api.get("account", &summed, None).await.unwrap();
    assert_eq!(body["balances"].as_array().unwrap().len(), 1);
    assert_eq!(body["balances"][0]["tokenId"], 1);
    let refused = ids(&[weth, other]).await.unwrap_err();
    assert_eq!(
        last(&backend),
        asked(&format!("0x{zeros}00a%2C0x{zeros}abc"))
    );
    let BackendError::Api {
        status: 400,
        code: -1100,
        details: Some(details),
        ..
    } = refused
    else {
        panic!("{refused:?}");
    };
    assert_eq!(details["param"], "tokens");
}

/// Spec: BACKEND_API 5.1 (`account`: `address`; each row's `flipPending`), 4.3 (`openOrders`, `allOrders` and `myTrades`: `address`, a market,
/// `before` and `limit`, each answering `{ asOfBlock, …, next }`; `myTrades`' rows each with its `version`), 1.4 (`minBlock`)
#[tokio::test]
async fn a_wallets_reads_send_their_parameters() {
    let (backend, api) = backend().await;
    let who = Address::repeat_byte(0xc);
    let me = "0x0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c";
    let account = api.account(who, &[], Some(100)).await.unwrap();
    assert_eq!(last(&backend), format!("account?address={me}&minBlock=100"));
    let flips = account
        .value
        .balances
        .iter()
        .map(|b| (b.token_id, b.flip_pending));
    assert_eq!(
        flips.collect::<Vec<_>>(),
        [
            (TokenId(1), U256::ZERO),
            (TokenId(2), U256::from(500_650_200u32))
        ]
    );
    let open = api
        .open_orders(who, OrderPage::default(), None)
        .await
        .unwrap();
    assert_eq!(last(&backend), format!("openOrders?address={me}"));
    assert_eq!(open.orders[0].status, OrderStatus::New);
    let page = OrderPage {
        market: Some(MarketId(1)),
        before: Some("cursor-1".into()),
        limit: Some(50),
    };
    let closed = api.all_orders(who, page.clone(), None).await.unwrap();
    assert_eq!(
        last(&backend),
        format!("allOrders?address={me}&marketId=1&before=cursor-1&limit=50")
    );
    assert_eq!(
        (closed.orders[0].status.clone(), closed.next.as_deref()),
        (OrderStatus::Canceled, Some("cursor-2"))
    );
    let trades = api.my_trades(who, page, None).await.unwrap();
    assert_eq!(
        last(&backend),
        format!("myTrades?address={me}&marketId=1&before=cursor-1&limit=50")
    );
    let one = VersionNo(1);
    assert!(matches!(
        trades.trades.as_slice(),
        [MyTrade::Fill(f), MyTrade::Take(t)] if f.version == one && t.version == one
    ));
}

/// Spec: BACKEND_API 4.3 (`order`: `address`, a market, and for a pool order its `orderId`, 64 hex digits (1.2), or
/// `version` and `pos`; for a batch sub-order `version`, `slot`, `index` and `maker`, each its maker's in its version)
#[tokio::test]
async fn an_order_lookup_sends_its_identity() {
    let (backend, api) = backend().await;
    let who = Address::repeat_byte(0xc);
    let me = "0x0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c";
    // Position 1 of version 1 at 500 ppm and a maker share of 10,000 (OLO_INDEXING 1.4): `pos | tag << 206`.
    let order_id = (U256::from(1u8) << 240)
        | (U256::from(500u32) << 220)
        | (U256::from(10_000u32) << 206)
        | U256::from(1u8);
    let id = OrderLookup::Id { order_id };
    let (as_of, order) = api.order(who, MarketId(1), id, None).await.unwrap();
    assert_eq!(
        last(&backend),
        format!(
            "order?address={me}&marketId=1\
             &orderId=0x0001001f49c40000000000000000000000000000000000000000000000000001"
        )
    );
    assert_eq!((as_of, order.order_id), (100, Some(order_id)));
    let pool = OrderLookup::Pool {
        version: VersionNo(1),
        pos: Pos(1),
    };
    let (_, same) = api.order(who, MarketId(1), pool, None).await.unwrap();
    assert_eq!(
        last(&backend),
        format!("order?address={me}&marketId=1&version=1&pos=1")
    );
    assert_eq!(same, order);
    // A sub-order is its maker's in its version (4.3): the lookup names both, the wallet's Broker clone here.
    let sub = OrderLookup::Batch {
        version: VersionNo(2),
        maker: Address::repeat_byte(0xd),
        slot: Slot(7),
        index: 3,
    };
    api.order(who, MarketId(1), sub, None).await.unwrap();
    assert_eq!(
        last(&backend),
        format!(
            "order?address={me}&marketId=1&slot=7&index=3&version=2\
             &maker=0x0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d"
        )
    );
    // The wallet's own sub-order of another version at the same slot and index is another lookup.
    let own = OrderLookup::Batch {
        version: VersionNo(1),
        maker: Address::repeat_byte(0xc),
        slot: Slot(7),
        index: 3,
    };
    api.order(who, MarketId(1), own, None).await.unwrap();
    assert_eq!(
        last(&backend),
        format!("order?address={me}&marketId=1&slot=7&index=3&version=1&maker={me}")
    );
}

/// Spec: BACKEND_API 5.3 (`brokers`: `address`, answering `{ view, asOfBlock, brokers, next }`, each clone with its
/// `homeMarketId`, `strategy` and `delegates`), 1.4 (`minBlock`)
#[tokio::test]
async fn a_wallets_broker_clones_are_read() {
    let (backend, api) = backend().await;
    let me = "0x0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c";
    let brokers = api
        .brokers(Address::repeat_byte(0xc), BrokerPage::default(), Some(100))
        .await
        .unwrap();
    assert_eq!(last(&backend), format!("brokers?address={me}&minBlock=100"));
    assert_eq!((brokers.view.block, brokers.value.as_of_block), (100, 100));
    let clone = &brokers.value.brokers[0];
    assert_eq!(
        (clone.home_market_id, clone.strategy, clone.delegates.len()),
        (Some(MarketId(1)), None, 0)
    );
    assert_eq!((brokers.value.brokers.len(), brokers.value.next), (2, None));
}

/// Spec: BACKEND_API 5.3 (`brokers` a page at a time, by the clone's address: up to `limit` clones, those with an
/// address above `after` when it is given; `next` the `after` of the next page, null when no clone follows), 1.2
/// (addresses in lower case)
#[tokio::test]
async fn a_wallets_clones_are_read_a_page_at_a_time() {
    let (backend, api) = backend().await;
    let who = Address::repeat_byte(0xc);
    let me = "0x0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c";
    let [first, second] = [0xd, 0xe].map(|n: u8| Address::left_padding_from(&[n]));
    let read = async |after, limit| {
        let page = BrokerPage { after, limit };
        let read = api.brokers(who, page, Some(100)).await.unwrap().value;
        let clones: Vec<_> = read.brokers.iter().map(|b| b.clone).collect();
        (clones, read.next)
    };
    let asked = |page: &str| assert_eq!(last(&backend), format!("brokers?address={me}{page}"));
    assert_eq!(read(None, Some(1)).await, (vec![first], Some(first)));
    asked("&limit=1&minBlock=100");
    let after = "&after=0x000000000000000000000000000000000000000d";
    assert_eq!(read(Some(first), Some(1)).await, (vec![second], None));
    asked(&format!("{after}&limit=1&minBlock=100"));
    assert_eq!(read(Some(first), None).await, (vec![second], None));
    asked(&format!("{after}&minBlock=100"));
    assert_eq!(read(Some(second), None).await, (vec![], None));
    asked("&after=0x000000000000000000000000000000000000000e&minBlock=100");
    assert_eq!(read(None, Some(2)).await, (vec![first, second], None));
    // An `after` written with its checksum, a capital E here, is the same address.
    let after = ("after", second.to_checksum(None));
    let query = [("address", me.to_owned()), after];
    let body = api.get("brokers", &query, None).await.unwrap();
    assert_eq!(body["brokers"], serde_json::json!([]));
}

/// Spec: BACKEND_API 3.4 (`quote`: the parameters the caller writes, `minBlock` with them, 1.4; the answer's fills and
/// suggested bounds)
#[tokio::test]
async fn a_quote_reads_its_answer() {
    let (backend, api) = backend().await;
    let buy = Amount::Quantity(U256::from(100_000_000_000_000_000u64));
    let query = QuoteQuery::new(MarketId(1), Side::Buy, buy);
    let quote = api.quote(&query, Some(100)).await.unwrap();
    assert_eq!(
        last(&backend),
        "quote?marketId=1&side=BUY&quantity=100000000000000000&funding=wallet&minBlock=100"
    );
    assert_eq!(
        (
            quote.estimated.fills.len(),
            quote.estimated.gas,
            quote.suggested_bounds.limit_tick
        ),
        (1, Some(78_800), Some(Tick(26_250_030)))
    );
}
