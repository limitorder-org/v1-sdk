//! A chain's contracts discovered from the backend's `/v1/info` and checked on the caller's own node (BACKEND_API 1.1:
//! the contracts are listed for an SDK's own configuration; TRANSACTIONS 5: a check never reads that answer): a mock
//! backend on 127.0.0.1 lists them, and a fresh anvil holds the book's, the router's and the two factories' code, put
//! in place with `anvil_setCode`, standing in for what each contract answers. `thin_contracts` prints what is found.

#[cfg(test)]
#[path = "support/fresh_node.rs"]
mod fresh_node;
#[cfg(test)]
#[path = "support/mock_backend.rs"]
mod mock_backend;
#[expect(
    dead_code,
    reason = "the example's main reads the environment; the test calls its run"
)]
#[path = "../examples/thin/contracts.rs"]
mod thin_contracts;

/// The tests and their fixtures, compiled as tests; the example above is compiled as it is built alone.
#[cfg(test)]
mod found {
    use super::fresh_node::{Node, answering, rpc, set_code, start};
    use super::mock_backend::{BOOK, Backend, CHAIN};
    use alloy_primitives::{Address, address};
    use olobook_core::protocol::ids::TokenId;
    use olobook_sdk::backend::{BackendSource, DiscoveredContracts};
    use olobook_sdk::error::SdkError;
    use olobook_sdk::rpc::Rpc;
    use serde_json::{Value, json};
    use std::sync::Arc;

    const ROUTER: Address = address!("00000000000000000000000000000000000000a1");
    const FACTORY: Address = address!("00000000000000000000000000000000000000a2");
    const FLIPS: Address = address!("00000000000000000000000000000000000000a4");
    const WETH: Address = address!("00000000000000000000000000000000000000a3");
    /// An address none of them is.
    const ELSEWHERE: Address = address!("00000000000000000000000000000000000000ee");
    /// `book()`'s selector.
    const BOOK_OF: [u8; 4] = [0x05, 0xa8, 0xda, 0x72];

    /// The book the mock backend lists.
    fn book() -> Address {
        Address::left_padding_from(&BOOK.to_be_bytes())
    }

    /// Runtime code answering a call of `selector` with the word of `then`, and every other call with the word of
    /// `otherwise`: the selector compared at 0x00 to 0x0e, the jump to 0x38 when it matches.
    fn two_way(selector: [u8; 4], then: Address, otherwise: Address) -> Vec<u8> {
        let word = |a: Address| {
            let mut out = vec![0x7f];
            out.extend_from_slice(&[0u8; 12]);
            out.extend_from_slice(a.as_slice());
            out.extend_from_slice(&[0x60, 0x00, 0x52, 0x60, 0x20, 0x60, 0x00, 0xf3]);
            out
        };
        let mut code = vec![0x60, 0x00, 0x35, 0x60, 0xe0, 0x1c, 0x63];
        code.extend_from_slice(&selector);
        code.extend_from_slice(&[0x14, 0x60, 0x38, 0x57]);
        code.extend(word(otherwise));
        code.push(0x5b);
        code.extend(word(then));
        code
    }

    /// The book's code, which answers every call (its `tokenAddr` among them) with `token`; the router's, whose `book()`
    /// is `router_book` and whose `weth()` is WETH; and the Broker factory's and the FlipStrategyFactory's, whose
    /// `book()`s are `factory_books`.
    async fn contracts(
        rpc: &Rpc,
        token: Address,
        router_book: Address,
        factory_books: [Address; 2],
    ) {
        set_code(rpc, book(), &answering(token)).await;
        set_code(rpc, ROUTER, &two_way(BOOK_OF, router_book, WETH)).await;
        set_code(rpc, FACTORY, &answering(factory_books[0])).await;
        set_code(rpc, FLIPS, &answering(factory_books[1])).await;
    }

    /// The contracts `/v1/info` lists for the chain: the router, the two factories, and WETH by its id 3.
    fn listed() -> serde_json::Map<String, Value> {
        let fields = json!({
            "router": format!("{ROUTER:#x}"), "brokerFactory": format!("{FACTORY:#x}"),
            "flipFactory": format!("{FLIPS:#x}"),
            "weth": { "address": format!("{WETH:#x}"), "tokenId": 3 },
        });
        fields.as_object().cloned().unwrap_or_default()
    }

    /// A backend client of the mock, its `/v1/info` giving the chain `fields`.
    async fn backend(fields: serde_json::Map<String, Value>) -> BackendSource {
        let mock = Arc::new(Backend::default());
        *mock.chain.lock().unwrap() = fields;
        BackendSource::new(super::mock_backend::serve(mock).await, CHAIN.to_string()).unwrap()
    }

    /// A fresh anvil on the mock's chain and its client.
    fn node() -> Option<(Node, Rpc)> {
        let node = start(CHAIN)?;
        let client = rpc(&node);
        Some((node, client))
    }

    /// Spec: BACKEND_API 1.1 (`/v1/info` lists each chain's `router`, `brokerFactory`, `flipFactory` and `weth`
    /// `{ address, tokenId }`, for an SDK's own configuration); OLO_ROUTER (`book()`, `weth()`); IBROKER (each factory's
    /// `book()`); OLO_INDEXING 1.3 (`tokenAddr`): the contracts listed are found when the node bears them out, and
    /// `thin_contracts` prints them in `thin_order`'s names
    #[tokio::test]
    async fn a_chains_contracts_are_found_and_checked_on_the_callers_node() {
        let Some((_node, rpc)) = node() else { return };
        contracts(&rpc, WETH, book(), [book(); 2]).await;
        let api = backend(listed()).await;
        let found = api.discover_contracts(&rpc).await.unwrap();
        assert_eq!((found.chain_id, found.book), (CHAIN, book()));
        assert_eq!(
            (found.router, found.broker_factory, found.weth),
            (Some(ROUTER), Some(FACTORY), Some((WETH, TokenId(3))))
        );
        assert_eq!(found.flip_factory, Some(FLIPS));
        let printed = super::thin_contracts::run(&api, &rpc).await.unwrap();
        let lines: Vec<&str> = printed.lines().skip(1).collect();
        assert_eq!(
            lines,
            [
                format!("OLO_BOOK={:#x}", book()),
                format!("OLO_ROUTER={ROUTER:#x}"),
                format!("OLO_BROKER_FACTORY={FACTORY:#x}"),
                format!("OLO_FLIP_FACTORY={FLIPS:#x}"),
                "OLO_WETH_ID=3".to_owned(),
            ]
        );
    }

    /// Spec: BACKEND_API 1.1 (each contract null until the chain's state is loaded, or where the deployment has none):
    /// what is not listed is not found; the book is, checked
    #[tokio::test]
    async fn a_backend_that_lists_no_contracts_gives_the_book_alone() {
        let Some((_node, rpc)) = node() else { return };
        contracts(&rpc, WETH, book(), [book(); 2]).await;
        let found = backend(serde_json::Map::new())
            .await
            .discover_contracts(&rpc)
            .await
            .unwrap();
        assert_eq!(
            (found.book, found.router, found.broker_factory, found.weth),
            (book(), None, None, None)
        );
        assert_eq!(found.flip_factory, None);
        // An API from before `flipFactory` lists the others alone.
        let mut before = listed();
        before.remove("flipFactory");
        let found = backend(before)
            .await
            .discover_contracts(&rpc)
            .await
            .unwrap();
        assert_eq!(
            (found.broker_factory, found.flip_factory),
            (Some(FACTORY), None)
        );
    }

    /// Spec: BACKEND_API 1.1 (`generation` null until the chain's state is loaded); TRANSACTIONS 5 (the checks hold a
    /// build to the caller's configuration, so what is discovered is checked before it is offered); OLO_ROUTER; IBROKER;
    /// OLO_INDEXING 1.3: a router or a factory that serves another book, a WETH that is not the book's of its id, a
    /// node on another chain and a chain not loaded yet are each refused
    #[tokio::test]
    async fn an_answer_the_node_does_not_bear_out_is_refused() {
        let Some((_node, rpc)) = node() else { return };
        let api = backend(listed()).await;
        let refused =
            |r: Result<DiscoveredContracts, SdkError>| matches!(r, Err(SdkError::MissingFact(_)));
        contracts(&rpc, WETH, ELSEWHERE, [book(); 2]).await;
        assert!(refused(api.discover_contracts(&rpc).await), "router");
        contracts(&rpc, WETH, book(), [ELSEWHERE, book()]).await;
        assert!(refused(api.discover_contracts(&rpc).await), "factory");
        contracts(&rpc, WETH, book(), [book(), ELSEWHERE]).await;
        assert!(refused(api.discover_contracts(&rpc).await), "flip factory");
        contracts(&rpc, ELSEWHERE, book(), [book(); 2]).await;
        assert!(refused(api.discover_contracts(&rpc).await), "weth");
        let Some(other) = start(31_337) else { return };
        let elsewhere = super::fresh_node::rpc(&other);
        contracts(&elsewhere, WETH, book(), [book(); 2]).await;
        assert!(refused(api.discover_contracts(&elsewhere).await), "chain");
        let mut unloaded = listed();
        unloaded.insert("generation".into(), Value::Null);
        contracts(&rpc, WETH, book(), [book(); 2]).await;
        assert!(
            refused(backend(unloaded).await.discover_contracts(&rpc).await),
            "not loaded"
        );
    }
}
