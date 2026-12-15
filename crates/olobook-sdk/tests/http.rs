//! The SDK's requests as a server sees them, on 127.0.0.1 (CONTRIBUTING.md R28; BACKEND_API 1.1, 1.5; IS API 1.5, 1.9,
//! 4.3): every request of a backend client and of a followed source, the stream's handshake included, names the SDK's
//! user agent unless the client names another; an answer that is not a success is read by its status first, as the
//! API's error when its body is one, else as its status and the start of its body (a proxy's page, say).

#![cfg(test)]

#[expect(
    dead_code,
    reason = "these tests follow the mock without a fault; its faults are the indexer and thick tests'"
)]
mod support;

use axum::Router;
use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::get;
use olobook_sdk::backend::BackendSource;
use olobook_sdk::error::{BackendError, IndexerError};
use olobook_sdk::http::USER_AGENT;
use olobook_sdk::indexer::{IndexerClient, IndexerOptions, IndexerSource};
use serde_json::json;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use support::mock_indexer::{Fault, Mock, serve};

/// A web server's refusal page, as a firewall in front of an API sends it.
const FORBIDDEN: &str = "<html>\r\n<head><title>403 Forbidden</title></head>\r\n<body>\r\n<center><h1>403 Forbidden</h1></center>\r\n</body>\r\n</html>\r\n";

/// A server with one answer per path, recording each request's `User-Agent`.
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
        .route("/v1/1/exchangeInfo", get(|| async { axum::Json(json!({ "markets": [] })) }))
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
    api.exchange_info().await.unwrap();
    api.with_user_agent("integrator/1.0")
        .unwrap()
        .exchange_info()
        .await
        .unwrap();
    let seen = agents.lock().unwrap().clone();
    assert_eq!(
        seen,
        [
            Some(USER_AGENT.to_owned()),
            Some("integrator/1.0".to_owned())
        ]
    );
    assert!(USER_AGENT.starts_with("olobook-sdk/"));
    assert!(matches!(
        api.with_user_agent("bad\nagent"),
        Err(BackendError::Http(_))
    ));
}

/// Spec: BACKEND_API 1.5 (an error's body is `{ code, msg, details }`): a page that is not one is its status and the
/// start of the page, never a JSON error; one that is, is the API's code and message
#[tokio::test]
async fn a_backend_answer_is_read_by_its_status_first() {
    let api = BackendSource::new(server(Arc::default()).await, "1").unwrap();
    match api.depth(1, 5, false, None).await {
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
    match api.account(address, None).await {
        Err(BackendError::Api {
            status,
            code,
            message,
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
