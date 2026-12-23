//! The SDK's requests as a server sees them, on 127.0.0.1 (CONTRIBUTING.md R28; BACKEND_API 1.1, 1.5, 7; IS API 1.5,
//! 1.9, 4.3, 7): every request of a backend client, of a followed source, the stream's handshake included, and of a node
//! client names the SDK's user agent unless the client names another; an answer that is not a success is read by its
//! status first, as the API's error when its body is one, else as its status and the start of its body (a proxy's page,
//! say); a backend or a node that does not answer fails a request as a timeout within the client's limit; a node
//! client's clones share its counter of request ids.

#![cfg(test)]

#[path = "support/listeners.rs"]
mod listeners;
#[expect(
    dead_code,
    reason = "these tests follow the mock without a fault; its faults are the indexer tests'"
)]
mod support;

use axum::Router;
use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use listeners::{full_backlog, unanswering};
use olobook_sdk::backend::types::{DepthQuery, MarketPage};
use olobook_sdk::backend::{BackendSource, Timeouts};
use olobook_sdk::core::protocol::ids::MarketId;
use olobook_sdk::core::protocol::intent::{Action, ApprovalMode, ConfirmedBounds, Funding, Intent};
use olobook_sdk::error::{BackendError, IndexerError, RpcError, TimedOut};
use olobook_sdk::http::USER_AGENT;
use olobook_sdk::indexer::{IndexerClient, IndexerOptions, IndexerSource};
use olobook_sdk::rpc::{self, Rpc};
use serde_json::json;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use support::mock_indexer::{Fault, Mock, serve};

/// A web server's refusal page, as a firewall in front of an API sends it.
const FORBIDDEN: &str = "<html>\r\n<head><title>403 Forbidden</title></head>\r\n<body>\r\n<center><h1>403 Forbidden</h1></center>\r\n</body>\r\n</html>\r\n";

/// A server with one answer per path, a node's JSON-RPC at `/rpc` among them, recording each request's `User-Agent`.
async fn server(agents: Arc<Mutex<Vec<Option<String>>>>) -> url::Url {
    let page = || async {
        (
            StatusCode::FORBIDDEN,
            [(header::CONTENT_TYPE, "text/html")],
            FORBIDDEN,
        )
            .into_response()
    };
    let app = Router::new()
        .route(
            "/v1/1/exchangeInfo",
            get(|| async {
                let view = json!({ "generation": 1, "block": 1, "hash": format!("0x{:064x}", 1), "time": 0 });
                axum::Json(json!({ "view": view, "listing": null, "markets": [] }))
            }),
        )
        .route("/rpc", post(|| async { axum::Json(json!({ "jsonrpc": "2.0", "id": 1, "result": "0x1" })) }))
        .route("/v1/1/depth", get(page))
        .route("/v1/1/fills", get(page))
        .route(
            "/v1/1/account",
            get(|| async {
                let body = json!({ "code": -1100, "msg": "bad address", "details": { "param": "address" } });
                (StatusCode::BAD_REQUEST, axum::Json(body))
            }),
        )
        .route(
            "/v1/1/takes",
            get(|| async {
                let body = json!({ "meta": null, "error": { "code": "not_found", "message": "no such take", "details": null } });
                (StatusCode::NOT_FOUND, axum::Json(body))
            }),
        )
        .layer(axum::middleware::map_request(move |request: axum::extract::Request| {
            let agents = Arc::clone(&agents);
            async move {
                let agent = request.headers().get(header::USER_AGENT).and_then(|v| v.to_str().ok());
                agents.lock().unwrap().push(agent.map(str::to_owned));
                request
            }
        }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.ok() });
    url::Url::parse(&format!("http://{addr}")).unwrap()
}

/// Spec: BACKEND_API 1.1 (transport): a backend client's requests name `olobook-sdk/<version>`, or the agent the
/// caller sets
#[tokio::test]
async fn a_backend_client_names_its_user_agent() {
    let agents = Arc::new(Mutex::new(Vec::new()));
    let api = BackendSource::new(server(Arc::clone(&agents)).await, "1").unwrap();
    api.exchange_info(false, MarketPage::default(), None)
        .await
        .unwrap();
    let named = api.with_user_agent("integrator/1.0").unwrap();
    named
        .exchange_info(false, MarketPage::default(), None)
        .await
        .unwrap();
    // Its limits set afterwards keep the agent.
    let limited = named.with_timeouts(Timeouts::default()).unwrap();
    limited
        .exchange_info(false, MarketPage::default(), None)
        .await
        .unwrap();
    let seen = agents.lock().unwrap().clone();
    let integrator = Some("integrator/1.0".to_owned());
    assert_eq!(
        seen,
        [Some(USER_AGENT.to_owned()), integrator.clone(), integrator]
    );
    assert!(USER_AGENT.starts_with("olobook-sdk/"));
    assert!(matches!(
        api.with_user_agent("bad\nagent"),
        Err(BackendError::Http(_))
    ));
}

/// Spec: TRANSACTIONS 5 (the checks read their facts from a node); BACKEND_API 1.1 (the SDK's version): a node client's
/// requests name `olobook-sdk/<version>`, or the agent the caller sets, which its limits set afterwards keep
#[tokio::test]
async fn a_node_client_names_its_user_agent() {
    let agents = Arc::new(Mutex::new(Vec::new()));
    let url = server(Arc::clone(&agents)).await.join("rpc").unwrap();
    let node = Rpc::new(url).unwrap();
    assert_eq!(node.chain_id().await.unwrap(), 1);
    let named = node.with_user_agent("integrator/1.0").unwrap();
    assert_eq!(named.chain_id().await.unwrap(), 1);
    // Its limits set afterwards keep the agent.
    let limited = named.with_timeouts(rpc::Timeouts::default()).unwrap();
    assert_eq!(limited.chain_id().await.unwrap(), 1);
    let integrator = Some("integrator/1.0".to_owned());
    assert_eq!(
        *agents.lock().unwrap(),
        [Some(USER_AGENT.to_owned()), integrator.clone(), integrator]
    );
    assert!(matches!(
        node.with_user_agent("bad\nagent"),
        Err(RpcError::Http(_))
    ));
}

/// The id and the `User-Agent` of each request a node receives, in order.
type Seen = Arc<Mutex<Vec<(u64, Option<String>)>>>;

/// Spec: TRANSACTIONS 5 (the checks read their facts on the SDK's own node, which a client takes): a node client's
/// clones, and the clients its `with_*` methods make of it, draw their requests' ids from one counter, so no two of
/// them send the same id; a clone names the same agent
#[tokio::test]
async fn a_node_clients_clones_share_its_request_ids() {
    let seen: Seen = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&seen);
    let app = Router::new().route(
        "/rpc",
        post(
            move |headers: axum::http::HeaderMap, body: axum::Json<serde_json::Value>| {
                let recorded = Arc::clone(&recorded);
                async move {
                    let agent = headers
                        .get(header::USER_AGENT)
                        .and_then(|v| v.to_str().ok());
                    recorded
                        .lock()
                        .unwrap()
                        .push((body["id"].as_u64().unwrap(), agent.map(str::to_owned)));
                    axum::Json(json!({ "jsonrpc": "2.0", "id": body["id"], "result": "0x1" }))
                }
            },
        ),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.ok() });
    let node = Rpc::new(url::Url::parse(&format!("http://{addr}/rpc")).unwrap()).unwrap();
    let clone = node.clone();
    let named = node.with_user_agent("integrator/1.0").unwrap();
    for client in [&node, &clone, &named, &clone, &node] {
        assert_eq!(client.chain_id().await.unwrap(), 1);
    }
    let seen = seen.lock().unwrap().clone();
    let ids: Vec<u64> = seen.iter().map(|(id, _)| *id).collect();
    assert_eq!(ids.len(), 5);
    assert!(ids.windows(2).all(|w| w[0] < w[1]), "ids {ids:?} repeat");
    let agents: Vec<Option<&str>> = seen.iter().map(|(_, a)| a.as_deref()).collect();
    let sdk = Some(USER_AGENT);
    assert_eq!(agents, [sdk, sdk, Some("integrator/1.0"), sdk, sdk]);
}

/// The limit the timeout tests give, and the most past it a timeout may come under load.
const LIMIT: Duration = Duration::from_millis(500);
const SLACK: Duration = Duration::from_secs(2);
/// Longer than any test waits.
const LONG: Duration = Duration::from_secs(20);

/// An error's timeout, what timed out and its limit, when it is one.
trait Timeout {
    fn timeout(&self) -> Option<(TimedOut, Duration)>;
}

impl Timeout for BackendError {
    fn timeout(&self) -> Option<(TimedOut, Duration)> {
        match self {
            BackendError::Timeout { what, after } => Some((*what, *after)),
            _ => None,
        }
    }
}

impl Timeout for RpcError {
    fn timeout(&self) -> Option<(TimedOut, Duration)> {
        match self {
            RpcError::Timeout { what, after } => Some((*what, *after)),
            _ => None,
        }
    }
}

/// `call`'s error and how long it took, `call` bounded so a test never hangs.
async fn timed<T, E>(
    call: impl std::future::Future<Output = Result<T, E>>,
) -> (Option<E>, Duration) {
    let started = Instant::now();
    let result = tokio::time::timeout(LONG + LONG, call)
        .await
        .expect("no answer, not even a timeout");
    (result.err(), started.elapsed())
}

/// Whether `got` is a timeout of `what` with limit `limit`, come at least `limit` and at most `SLACK` after it.
fn timed_out<E: Timeout>(got: &(Option<E>, Duration), what: TimedOut, limit: Duration) -> bool {
    let (error, elapsed) = got;
    let is = error.as_ref().and_then(Timeout::timeout) == Some((what, limit));
    is && *elapsed >= limit && *elapsed < limit + SLACK
}

/// A deposit, for a build's request.
fn deposit() -> Intent {
    Intent {
        chain_id: 1,
        from: alloy_primitives::Address::ZERO,
        market: MarketId(1),
        action: Action::Deposit {
            token: alloy_primitives::Address::ZERO,
            amount: alloy_primitives::U256::from(1u8),
        },
        funding: Funding::Wallet,
        via: None,
        release: None,
        approval: ApprovalMode::Exact,
        native_in: false,
        native_out: false,
        recipient: None,
        max_flips: None,
    }
}

/// Spec: BACKEND_API 7 (no limit of its own on an answer); IS API 7 (the service a backend's reads read ends every
/// request at 30 s, so a request a client's own limit passes has failed): a backend that never answers fails a read and
/// a build as a request's timeout within the client's limit, its agent set afterwards keeping the limit
#[tokio::test]
async fn an_unanswered_backend_request_fails_as_a_timeout_within_its_limit() {
    let api = BackendSource::new(unanswering().await, "1")
        .unwrap()
        .with_timeouts(Timeouts {
            request: LIMIT,
            ..Timeouts::default()
        })
        .unwrap();
    let request = TimedOut::Request;
    let got = timed(api.exchange_info(false, MarketPage::default(), None)).await;
    assert!(timed_out(&got, request, LIMIT), "{got:?}");
    let got = timed(api.build(&deposit(), &ConfirmedBounds::default(), None)).await;
    assert!(timed_out(&got, request, LIMIT), "{got:?}");
    let named = api.with_user_agent("integrator/1.0").unwrap();
    assert_eq!(named.timeouts(), api.timeouts());
    let got = timed(named.depth(MarketId(1), DepthQuery::default(), None)).await;
    assert!(timed_out(&got, request, LIMIT), "{got:?}");
}

/// Spec: BACKEND_API 7; IS API 7 (every network call has a limit): a connect the backend does not take fails as a
/// connect's timeout within `Timeouts::connect`, not the request's
#[tokio::test]
async fn a_backend_connect_not_taken_fails_as_a_timeout_within_its_limit() {
    let (base, _listener, _held) = full_backlog().await;
    let api = BackendSource::new(base, "1")
        .unwrap()
        .with_timeouts(Timeouts {
            connect: LIMIT,
            request: LONG,
        })
        .unwrap();
    let got = timed(api.exchange_info(false, MarketPage::default(), None)).await;
    assert!(timed_out(&got, TimedOut::Connect, LIMIT), "{got:?}");
}

/// Spec: BACKEND_API 7 (no limit of its own); IS API 4.3 (a heartbeat every 10 s), 7 (every request ended at 30 s): a
/// backend client waits as the indexing service client does, a connect 10 s and a request the service's 30 s and 5 s
#[test]
fn a_backend_clients_default_limits_are_the_indexing_service_clients() {
    let derived = Timeouts {
        connect: Duration::from_secs(10),
        request: Duration::from_secs(30 + 5),
    };
    assert_eq!(Timeouts::default(), derived);
    let api = BackendSource::new(url::Url::parse("http://127.0.0.1:1").unwrap(), "1").unwrap();
    assert_eq!(api.timeouts(), derived);
}

/// Spec: TRANSACTIONS 5 (the facts the checks read on the node, the simulation and the send are each one request): a
/// node that never answers fails a read and a send as a request's timeout within the client's limit, its agent set
/// afterwards keeping the limit
#[tokio::test]
async fn an_unanswered_node_request_fails_as_a_timeout_within_its_limit() {
    let node = Rpc::new(unanswering().await)
        .unwrap()
        .with_timeouts(rpc::Timeouts {
            request: LIMIT,
            ..rpc::Timeouts::default()
        })
        .unwrap();
    let request = TimedOut::Request;
    let got = timed(node.chain_id()).await;
    assert!(timed_out(&got, request, LIMIT), "{got:?}");
    let got = timed(node.send_raw(&[0x02, 0xc0])).await;
    assert!(timed_out(&got, request, LIMIT), "{got:?}");
    let named = node.with_user_agent("integrator/1.0").unwrap();
    assert_eq!(named.timeouts(), node.timeouts());
    let got = timed(named.block_number()).await;
    assert!(timed_out(&got, request, LIMIT), "{got:?}");
}

/// Spec: TRANSACTIONS 5 (the SDK reads its facts on its own node): a connect the node does not take fails as a
/// connect's timeout within `rpc::Timeouts::connect`, not the request's
#[tokio::test]
async fn a_node_connect_not_taken_fails_as_a_timeout_within_its_limit() {
    let (base, _listener, _held) = full_backlog().await;
    let node = Rpc::new(base)
        .unwrap()
        .with_timeouts(rpc::Timeouts {
            connect: LIMIT,
            request: LONG,
        })
        .unwrap();
    let got = timed(node.chain_id()).await;
    assert!(timed_out(&got, TimedOut::Connect, LIMIT), "{got:?}");
}

/// Spec: TRANSACTIONS 5 (the SDK reads its facts on its own node; no document sets a node's limits): a node client
/// waits 10 s for a connect, as the other clients do, and 30 s for a request; its agent set afterwards keeps them
#[test]
fn a_node_clients_default_limits() {
    let limits = rpc::Timeouts {
        connect: Duration::from_secs(10),
        request: Duration::from_secs(30),
    };
    assert_eq!(rpc::Timeouts::default(), limits);
    let node = Rpc::new(url::Url::parse("http://127.0.0.1:1").unwrap()).unwrap();
    assert_eq!(node.timeouts(), limits);
    assert_eq!(
        node.with_user_agent("integrator/1.0").unwrap().timeouts(),
        limits
    );
}

/// Spec: BACKEND_API 1.5 (an error's body is `{ code, msg, details }`): a page that is not one is its status and the
/// start of the page, never a JSON error; one that is, is the API's code and message
#[tokio::test]
async fn a_backend_answer_is_read_by_its_status_first() {
    let api = BackendSource::new(server(Arc::default()).await, "1").unwrap();
    match api.depth(MarketId(1), DepthQuery::default(), None).await {
        Err(BackendError::Status { status, body }) => {
            assert_eq!(status, 403);
            assert!(
                body.contains("<title>403 Forbidden</title>") && !body.contains('\n'),
                "{body}"
            );
        }
        other => panic!("{other:?}"),
    }
    let address = alloy_primitives::Address::ZERO;
    match api.account(address, &[], None).await {
        Err(BackendError::Api {
            status,
            code,
            message,
            ..
        }) => {
            assert_eq!(
                (status, code, message.as_str()),
                (400, -1100, "bad address")
            );
        }
        other => panic!("{other:?}"),
    }
}

/// Spec: IS API 1.5 (an error's body is `{ meta, error: { code, message, details } }`): likewise for an indexing
/// service's reads
#[tokio::test]
async fn an_indexer_answer_is_read_by_its_status_first() {
    let agents = Arc::new(Mutex::new(Vec::new()));
    let client = IndexerClient::new(server(Arc::clone(&agents)).await, "1", None).unwrap();
    match client.read("fills", &[], None).await {
        Err(IndexerError::Status { status, body }) => {
            assert_eq!(status, 403);
            assert!(body.contains("<h1>403 Forbidden</h1>"), "{body}");
        }
        other => panic!("{other:?}"),
    }
    match client.read("takes", &[], None).await {
        Err(IndexerError::Api {
            status,
            code,
            message,
        }) => {
            assert_eq!(
                (status, code.as_str(), message.as_str()),
                (404, "not_found", "no such take")
            );
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        *agents.lock().unwrap(),
        [Some(USER_AGENT.to_owned()), Some(USER_AGENT.to_owned())]
    );
}

/// Follows the mock with `client` until its stream's handshake, and returns every request's path and agent.
async fn requests_of(mock: Arc<Mock>, client: IndexerClient) -> Vec<(String, Option<String>)> {
    let options = IndexerOptions::new(mock.chain_id, mock.book.parse().unwrap());
    let source = IndexerSource::connect(client, options).await.unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        while mock.streams.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    source.shutdown().await;
    mock.agents.lock().unwrap().clone()
}

/// Spec: IS API 1.9 (headers), 2.1, 4.1-4.3 (`/v1/info`, the snapshot, `/events`, the stream): a followed source names
/// its client's user agent on every request and on the stream's handshake, the SDK's unless the client sets another
#[tokio::test]
async fn a_followed_source_names_its_user_agent_everywhere() {
    for agent in [None, Some("integrator/1.0")] {
        let mock = Mock::devnet(300, 400, Fault::None);
        let base = serve(Arc::clone(&mock)).await;
        let mut client = IndexerClient::new(base, mock.chain_id.to_string(), None).unwrap();
        if let Some(agent) = agent {
            client = client.with_user_agent(agent).unwrap();
        }
        let seen = requests_of(mock, client).await;
        let wanted = agent.unwrap_or(USER_AGENT);
        for part in ["/v1/info", "/snapshot", "/events", "/stream"] {
            assert!(
                seen.iter().any(|(path, _)| path.ends_with(part)),
                "{part}: {seen:?}"
            );
        }
        assert!(
            seen.iter().all(|(_, a)| a.as_deref() == Some(wanted)),
            "{seen:?}"
        );
    }
}
