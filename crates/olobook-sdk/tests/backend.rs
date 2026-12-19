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
    DepthQuery, Interval, KlineRange, MyTrade, OrderKind, OrderLookup, OrderPage, OrderStatus,
    TradePage, TradesQuery,
};
use olobook_sdk::core::protocol::ids::{MarketId, Pos, Slot, Tick, TokenId, VersionNo};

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

/// Spec: BACKEND_API 1.3 (`exchangeInfo`: `{ view, listing, markets }`; `includeProprietary`, false unless the request
/// says), 1.4 (`minBlock` on any request), 2 (`depth`: market, `limit`, `merged`, `crossing`, `version`; its answer's
/// `jitBids` and `jitAsks`, levels as `bids`', without their orders unless asked)
#[tokio::test]
async fn markets_and_depth_send_their_parameters() {
    let (backend, api) = backend().await;
    let info = api.exchange_info(true, Some(90)).await.unwrap();
    assert_eq!(
        last(&backend),
        "exchangeInfo?includeProprietary=true&minBlock=90"
    );
    assert_eq!(info.view.block, 100);
    assert_eq!(
        info.value
            .markets
            .iter()
            .map(|m| (m.market_id, m.symbol.as_str(), m.default, m.base.token_id))
            .collect::<Vec<_>>(),
        [(MarketId(1), "WETH-USDC", true, Some(TokenId(1)))]
    );
    let listing = info.value.listing.unwrap();
    assert_eq!((listing.fee_floor_ppm, listing.maker_bps), (100, 5_000));
    let merged = DepthQuery {
        limit: Some(5),
        merged: true,
        ..DepthQuery::default()
    };
    let depth = api.depth(MarketId(1), merged, None).await.unwrap();
    assert_eq!(
        last(&backend),
        "depth?marketId=1&limit=5&merged=true&crossing=false"
    );
    assert_eq!(depth.value.bids[0].tick, Tick(26_249_990));
    assert_eq!(
        depth.value.asks[0].base,
        U256::from(2_000_000_000_000_000_000u64)
    );
    let jit = &depth.value.jit_bids.unwrap()[0];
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
        "depth?marketId=1&merged=false&crossing=true&version=1"
    );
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
        "depth?marketId=1&merged=false&crossing=false&orders=true"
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
    let jit = &depth.jit_bids.unwrap()[0];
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

/// Spec: BACKEND_API 2 (`trades`: market or none, `includeProprietary` (1.3), `before`, `after` or `fromBlock`, `limit`,
/// answering `{ asOfBlock, trades, next }`, each fill with its `marketId`, `taker`, `maker`, `makerOwner`, `rebate` and
/// `version`; "Trades": an oldest-first page's `next` its last row's cursor, on an empty page the request's own `after`,
/// or null for `fromBlock`), 1.4 (`minBlock`)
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
        (fill.id.as_str(), fill.market_id, fill.taker, fill.version),
        (
            "99.3.0",
            Some(MarketId(1)),
            Some(Address::with_last_byte(0xc)),
            Some(VersionNo(1))
        )
    );
    assert_eq!(
        (fill.maker, fill.maker_owner, fill.rebate),
        (
            Some(Address::with_last_byte(0x1d)),
            Some(Address::with_last_byte(0x1c)),
            Some(U256::from(125_005u32))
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
        (Some(U256::from(125_005u64)), None)
    );
    let days = api.tickers_24hr(false, None).await.unwrap();
    assert_eq!(last(&backend), "ticker/24hr?includeProprietary=false");
    assert_eq!(days.value, [day.value]);
    let price = api.ticker_price(MarketId(1), None).await.unwrap();
    assert_eq!(last(&backend), "ticker/price?marketId=1");
    let prices = api.ticker_prices(true, None).await.unwrap();
    assert_eq!(last(&backend), "ticker/price?includeProprietary=true");
    assert_eq!(prices.value, [price.value]);
}

/// Spec: BACKEND_API 5.1 (`account`: `address`; each row's `flipPending`), 4.3 (`openOrders`, `allOrders` and `myTrades`: `address`, a market,
/// `before` and `limit`, each answering `{ asOfBlock, …, next }`; `myTrades`' rows each with its `version`), 1.4 (`minBlock`)
#[tokio::test]
async fn a_wallets_reads_send_their_parameters() {
    let (backend, api) = backend().await;
    let who = Address::repeat_byte(0xc);
    let me = "0x0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c";
    let account = api.account(who, Some(100)).await.unwrap();
    assert_eq!(last(&backend), format!("account?address={me}&minBlock=100"));
    let flips = account
        .value
        .balances
        .iter()
        .map(|b| (b.token_id, b.flip_pending));
    assert_eq!(
        flips.collect::<Vec<_>>(),
        [
            (TokenId(1), Some(U256::ZERO)),
            (TokenId(2), Some(U256::from(500_650_200u32)))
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
    let one = Some(VersionNo(1));
    assert!(matches!(
        trades.trades.as_slice(),
        [MyTrade::Fill(f), MyTrade::Take(t)] if f.version == one && t.version == one
    ));
}

/// Spec: BACKEND_API 4.3 (`order`: `address`, a market, and `orderId` for a pool order, or `slot`, `index`, `version`
/// and `maker` for a batch sub-order, each its maker's in its version)
#[tokio::test]
async fn an_order_lookup_sends_its_identity() {
    let (backend, api) = backend().await;
    let who = Address::repeat_byte(0xc);
    let me = "0x0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c";
    let pool = OrderLookup::Pool {
        order_id: U256::from(1u8),
    };
    let (as_of, order) = api.order(who, MarketId(1), pool, None).await.unwrap();
    assert_eq!(
        last(&backend),
        format!("order?address={me}&marketId=1&orderId=1")
    );
    assert_eq!((as_of, order.order_id), (100, Some(U256::from(1u8))));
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

/// Spec: BACKEND_API 5.3 (`brokers`: `address`, answering `{ view, asOfBlock, brokers }`, each clone with its
/// `homeMarketId`, `strategy` and `delegates`), 1.4 (`minBlock`)
#[tokio::test]
async fn a_wallets_broker_clones_are_read() {
    let (backend, api) = backend().await;
    let me = "0x0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c";
    let brokers = api
        .brokers(Address::repeat_byte(0xc), Some(100))
        .await
        .unwrap();
    assert_eq!(last(&backend), format!("brokers?address={me}&minBlock=100"));
    assert_eq!((brokers.view.block, brokers.value.as_of_block), (100, 100));
    let clone = &brokers.value.brokers[0];
    assert_eq!(
        (clone.home_market_id, clone.strategy, clone.delegates.len()),
        (Some(MarketId(1)), None, 0)
    );
}

/// Spec: BACKEND_API 3.4 (`quote`: the parameters the caller writes, `minBlock` with them, 1.4; the answer's fills and
/// suggested bounds)
#[tokio::test]
async fn a_quote_reads_its_answer() {
    let (backend, api) = backend().await;
    let query = [("marketId", "1".to_owned()), ("side", "BUY".to_owned())];
    let quote = api.quote(&query, Some(100)).await.unwrap();
    assert_eq!(last(&backend), "quote?marketId=1&side=BUY&minBlock=100");
    assert_eq!(
        (quote.fills.len(), quote.suggested_bounds.limit_tick),
        (1, Some(Tick(26_250_030)))
    );
}
