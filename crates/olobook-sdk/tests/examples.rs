//! The read-only examples (README.md, "Examples") run against the mock services on 127.0.0.1 (CONTRIBUTING.md R28):
//! each example's `run`, which its `main` calls with the endpoints from the environment, is called here with a mock's,
//! so an example that no longer compiles against the SDK, or no longer reads the APIs' answers, fails the gate. The
//! thin ones read a mock backend (tests/support/mock_backend.rs), the thick ones follow the mock indexing service over
//! devnet-full. The order examples need a chain's node as well, so they do not run here, but `thin_order`'s reading of
//! the contracts from its environment does.

#![expect(
    clippy::duplicate_mod,
    reason = "each example includes the shared modules it uses (examples/endpoints, following), as it is built alone"
)]

#[cfg(test)]
#[expect(
    dead_code,
    reason = "the examples follow the mock without a fault; its faults are the indexer tests'"
)]
mod support;

#[cfg(test)]
#[path = "support/mock_backend.rs"]
mod mock_backend;

#[expect(
    dead_code,
    reason = "the example's main reads the environment; the test calls its run"
)]
#[path = "../examples/thick/account.rs"]
mod thick_account;
#[expect(
    dead_code,
    reason = "the example's main reads the environment; the test calls its run"
)]
#[path = "../examples/thick/book.rs"]
mod thick_book;
#[expect(
    dead_code,
    reason = "the example's main reads the environment; the test calls its run"
)]
#[path = "../examples/thick/stream.rs"]
mod thick_stream;
#[expect(
    dead_code,
    reason = "the example's main reads the environment; the test calls its run"
)]
#[path = "../examples/thin/account.rs"]
mod thin_account;
#[expect(
    dead_code,
    reason = "the example's main reads the environment; the test calls its run"
)]
#[path = "../examples/thin/markets.rs"]
mod thin_markets;
#[expect(
    dead_code,
    reason = "the example's main and its order need a node; the test calls its reading of the contracts"
)]
#[path = "../examples/thin/order.rs"]
mod thin_order;
#[expect(
    dead_code,
    reason = "the example's main reads the environment; the test calls its run"
)]
#[path = "../examples/thin/stream.rs"]
mod thin_stream;
#[expect(
    dead_code,
    reason = "the example's main reads the environment; the test calls its run"
)]
#[path = "../examples/thin/trades.rs"]
mod thin_trades;

/// The examples' runs: test code, which may unwrap; the examples themselves are compiled as they are built alone.
#[cfg(test)]
mod runs {
    use super::{mock_backend, support};
    use super::{thick_account, thick_book, thick_stream};
    use super::{thin_account, thin_markets, thin_order, thin_stream, thin_trades};
    use std::sync::Arc;
    use std::time::Duration;

    use alloy_primitives::Address;
    use mock_backend::{Backend, CHAIN};
    use olobook_core::protocol::ids::MarketId;
    use olobook_sdk::backend::BackendSource;
    use olobook_sdk::backend::types::{BrokerPage, Interval};
    use olobook_sdk::indexer::IndexerClient;
    use support::mock_indexer::{Fault, Mock, serve};

    /// devnet-full's blocks.jsonl lines: the mock's snapshot after line 300; `/events` up to line 400 for the stream
    /// example, which then streams the rest, and up to the last line, 445, for the others, which read the state at the
    /// chain's last block.
    const SNAPSHOT: usize = 300;
    const STREAMED_AFTER: usize = 400;
    const LINES: usize = 445;

    /// The mock backend and a client of it.
    async fn backend() -> (Arc<Backend>, BackendSource, url::Url) {
        let backend = Arc::new(Backend::default());
        let url = mock_backend::serve(Arc::clone(&backend)).await;
        let client = BackendSource::new(url.clone(), CHAIN.to_string()).unwrap();
        (backend, client, url)
    }

    /// The paths the mock backend was asked, without the chain's prefix or the query.
    fn asked(backend: &Backend) -> Vec<String> {
        let prefix = format!("/v1/{CHAIN}/");
        let requests = backend.requests.lock().unwrap();
        requests
            .iter()
            .map(|r| {
                let path = r.split('?').next().unwrap_or_default();
                path.trim_start_matches(&prefix).to_owned()
            })
            .collect()
    }

    /// A client of the mock indexing service over devnet-full, `/events` serving up to `events_line`.
    async fn indexer(events_line: usize) -> (u64, IndexerClient) {
        let mock = Mock::devnet(SNAPSHOT, events_line, Fault::None);
        let url = serve(Arc::clone(&mock)).await;
        let client = IndexerClient::new(url, mock.chain_id.to_string(), None).unwrap();
        (mock.chain_id, client)
    }

    /// Spec: BACKEND_API 1.3 (exchangeInfo), 2 (ticker/24hr, depth): the example reads the markets, then the default
    /// market's day and depth
    #[tokio::test]
    async fn thin_markets_reads_the_markets_and_a_book() {
        let (backend, client, _) = backend().await;
        thin_markets::run(&client, None).await.unwrap();
        assert_eq!(asked(&backend), ["exchangeInfo", "ticker/24hr", "depth"]);
    }

    /// Spec: BACKEND_API 2 (trades, klines)
    #[tokio::test]
    async fn thin_trades_reads_trades_and_klines() {
        let (backend, client, _) = backend().await;
        thin_trades::run(&client, MarketId(1), Interval::H1)
            .await
            .unwrap();
        assert_eq!(asked(&backend), ["trades", "klines"]);
    }

    /// Spec: TRANSACTIONS 5 (the SDK's own configuration of the chain): `thin_order` takes the book and the router from
    /// `OLO_BOOK` and `OLO_ROUTER`, the two factories from `OLO_BROKER_FACTORY` and `OLO_FLIP_FACTORY` and WETH's id
    /// from `OLO_WETH_ID` if set, and without the book or the router names the variable, the developer docs' page that
    /// lists the contracts and `thin_contracts`, which prints the backend's list
    #[test]
    fn thin_order_takes_the_contracts_from_its_environment() {
        let set = |name: &str| match name {
            "OLO_BOOK" => Some(format!("{:#x}", Address::repeat_byte(0xb0))),
            "OLO_ROUTER" => Some(format!("{:#x}", Address::repeat_byte(0xa0))),
            _ => None,
        };
        let config = thin_order::contracts(1, set).unwrap();
        assert_eq!(config.chain_id, 1);
        assert_eq!(config.book, Address::repeat_byte(0xb0));
        assert_eq!(config.router, Address::repeat_byte(0xa0));
        assert_eq!((config.broker_factory, config.flip_factory), (None, None));
        assert_eq!(config.weth, None);
        let with_factories = |name: &str| match name {
            "OLO_BROKER_FACTORY" => Some(format!("{:#x}", Address::repeat_byte(0xbf))),
            "OLO_FLIP_FACTORY" => Some(format!("{:#x}", Address::repeat_byte(0xf1))),
            _ => set(name),
        };
        let config = thin_order::contracts(1, with_factories).unwrap();
        assert_eq!(
            (config.broker_factory, config.flip_factory),
            (
                Some(Address::repeat_byte(0xbf)),
                Some(Address::repeat_byte(0xf1))
            )
        );
        let with_weth = |name: &str| match name {
            "OLO_WETH_ID" => Some("3".to_owned()),
            _ => set(name),
        };
        assert_eq!(
            thin_order::contracts(1, with_weth).unwrap().weth,
            Some(olobook_core::protocol::ids::TokenId(3))
        );
        let without_router = |name: &str| set(name).filter(|_| name != "OLO_ROUTER");
        let refused = thin_order::contracts(1, without_router)
            .unwrap_err()
            .to_string();
        assert!(refused.contains("OLO_ROUTER"), "{refused}");
        assert!(
            refused.contains("https://docs.limitorder.org/resources/supported-networks"),
            "{refused}"
        );
        assert!(refused.contains("thin_contracts"), "{refused}");
        assert!(thin_order::contracts(1, |_| Some("not an address".to_owned())).is_err());
    }

    /// Spec: BACKEND_API 5.1 (account), 4.3 (openOrders), 5.3 (brokers), 4.5 (openOrderList), 4.4 (history), 5.4
    /// (rebates, of one market)
    #[tokio::test]
    async fn thin_account_reads_an_account_its_orders_pairs_history_and_rebates() {
        let (backend, client, _) = backend().await;
        let who = alloy_primitives::Address::repeat_byte(0xc);
        thin_account::run(&client, who, MarketId(1)).await.unwrap();
        assert_eq!(
            asked(&backend),
            [
                "account",
                "openOrders",
                "brokers",
                "openOrderList",
                "history",
                "rebates"
            ]
        );
    }

    /// Spec: BACKEND_API 5.3 (`brokers`: a page's `next` is the `after` of the next one, null when no clone follows)
    #[tokio::test]
    async fn thin_account_reads_every_page_of_the_clones() {
        let (backend, client, _) = backend().await;
        let who = Address::repeat_byte(0xc);
        let one = BrokerPage {
            limit: Some(1),
            ..BrokerPage::default()
        };
        let clones = tokio::time::timeout(
            Duration::from_secs(10),
            thin_account::clones(&client, who, one),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(clones.len(), 2);
        assert_eq!(asked(&backend), ["brokers", "brokers"]);
    }

    /// Spec: BACKEND_API 6 (SUBSCRIBE, its reply, a stream's messages; "Closes": `@depth` reads `GET depth` and applies
    /// only the messages above its block), 2 (depth): the example subscribes, then reads the depth, and stops when its
    /// time is up
    #[tokio::test]
    async fn thin_stream_subscribes_then_reads_the_depth() {
        let (backend, client, _) = backend().await;
        let listen = Duration::from_secs(1);
        tokio::time::timeout(
            Duration::from_secs(10),
            thin_stream::run(&client, MarketId(1), listen),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(asked(&backend), ["ws", "depth"]);
    }

    /// Spec: IS API 2.1, 4.1-4.3 (the source connects and follows), 5.2 (fills); BACKEND_API 2 (depth, from the state)
    #[tokio::test]
    async fn thick_book_follows_and_reads_a_book() {
        let (chain, client) = indexer(LINES).await;
        thick_book::run(client, chain, None, None).await.unwrap();
    }

    /// Spec: ALGORITHMS 7 (balances, from the state); IS API 4.1-4.3
    #[tokio::test]
    async fn thick_account_computes_an_account() {
        let (chain, client) = indexer(LINES).await;
        thick_account::run(client, chain, None, None).await.unwrap();
    }

    /// Spec: IS API 4.3 (the stream), STATE 9.1 (each block's hash checked): the example follows for its time and stops
    #[tokio::test]
    async fn thick_stream_follows_the_stream() {
        let (chain, client) = indexer(STREAMED_AFTER).await;
        let listen = Duration::from_secs(2);
        thick_stream::run(client, (chain, None), MarketId(1), listen)
            .await
            .unwrap();
    }
}
