//! The backend's WebSocket through `BackendStream`, against a scripted server on 127.0.0.1 (CONTRIBUTING.md R28;
//! BACKEND_API 6): every topic's message read into its event and a rollback; the handshake's User-Agent; a request's
//! reply found by its id, the messages before it held, an error reply refused; each close (1012, 1013, 4410) and a
//! dropped connection reconnected, subscribed again and told once; at most 1,000 messages held; a ping answered; and, on
//! a paused clock, a silence past `idle` reconnected, and the waits of failed reconnects doubling from `reconnect`.

#![cfg(test)]

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use alloy_primitives::Address;
use axum::Router;
use axum::extract::State;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::get;
use olobook_sdk::backend::BackendSource;
use olobook_sdk::backend::stream::{BackendStream, StreamEvent, StreamOptions, Topic};
use olobook_sdk::backend::types::Interval;
use olobook_sdk::core::protocol::ids::{MarketId, Tick};
use olobook_sdk::error::BackendError;
use olobook_sdk::http::USER_AGENT;
use serde_json::{Value, json};

/// What the server does on a connection, step by step.
#[derive(Clone, Debug)]
enum Step {
    /// Reads a request and replies `{ result: null, id }`.
    Reply,
    /// Reads a request and replies with an error of this code.
    Refuse(i64),
    /// Reads a request and does not reply.
    Read,
    /// Sends a message.
    Send(Value),
    /// Sends a ping and waits for its pong.
    Ping,
    /// Closes with this code.
    Close(u16),
    /// Ends the connection without a close.
    Drop,
    /// Stays open and silent until the client goes.
    Silent,
}

/// The server: the script of each connection in turn, and what it saw.
#[derive(Default)]
struct Server {
    scripts: Mutex<VecDeque<Vec<Step>>>,
    /// Each connection's User-Agent.
    agents: Mutex<Vec<Option<String>>>,
    /// Each request: the connection it came on, its method and its params.
    requests: Mutex<Vec<(usize, String, Vec<String>)>>,
    /// Pongs received.
    pongs: Mutex<usize>,
}

fn view(block: u64) -> Value {
    json!({ "generation": 1, "block": block, "hash": format!("0x{:064x}", block), "time": block * 1_000 })
}

async fn upgrade(
    State(server): State<Arc<Server>>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Response {
    let agent = headers
        .get("user-agent")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let index = {
        let mut agents = server.agents.lock().unwrap();
        agents.push(agent);
        agents.len() - 1
    };
    let script = server
        .scripts
        .lock()
        .unwrap()
        .pop_front()
        .unwrap_or_else(|| vec![Step::Silent]);
    ws.on_upgrade(move |socket| run(server, index, script, socket))
}

/// Plays `script` on a connection.
async fn run(server: Arc<Server>, index: usize, script: Vec<Step>, mut socket: WebSocket) {
    for step in script {
        match step {
            Step::Reply | Step::Refuse(_) | Step::Read => {
                let Some(Ok(Message::Text(text))) = socket.recv().await else {
                    return;
                };
                let request: Value = serde_json::from_str(text.as_str()).unwrap();
                let params = request["params"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|p| p.as_str().unwrap().to_owned());
                let method = request["method"].as_str().unwrap().to_owned();
                server
                    .requests
                    .lock()
                    .unwrap()
                    .push((index, method, params.collect()));
                let reply = match step {
                    Step::Read => continue,
                    Step::Refuse(code) => {
                        json!({ "error": { "code": code, "msg": "refused" }, "id": request["id"] })
                    }
                    _ => json!({ "result": null, "id": request["id"] }),
                };
                if socket
                    .send(Message::Text(reply.to_string().into()))
                    .await
                    .is_err()
                {
                    return;
                }
            }
            Step::Send(message) => {
                if socket
                    .send(Message::Text(message.to_string().into()))
                    .await
                    .is_err()
                {
                    return;
                }
            }
            Step::Ping => {
                if socket.send(Message::Ping(vec![1].into())).await.is_err() {
                    return;
                }
                while let Some(Ok(frame)) = socket.recv().await {
                    if matches!(frame, Message::Pong(_)) {
                        *server.pongs.lock().unwrap() += 1;
                        break;
                    }
                }
            }
            Step::Close(code) => {
                let frame = CloseFrame {
                    code,
                    reason: "".into(),
                };
                socket.send(Message::Close(Some(frame))).await.ok();
                return;
            }
            Step::Drop => return,
            Step::Silent => {
                while let Some(Ok(_)) = socket.recv().await {}
                return;
            }
        }
    }
    while let Some(Ok(_)) = socket.recv().await {}
}

/// The server with these scripts, one a connection, and a client of it.
async fn serve(scripts: Vec<Vec<Step>>) -> (Arc<Server>, BackendSource) {
    let server = Arc::new(Server::default());
    *server.scripts.lock().unwrap() = scripts.into();
    let app = Router::new()
        .route("/v1/1/ws", get(upgrade))
        .with_state(Arc::clone(&server));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.ok() });
    let api = BackendSource::new(url::Url::parse(&format!("http://{addr}")).unwrap(), "1").unwrap();
    (server, api)
}

const MARKET: MarketId = MarketId(1);

fn wallet() -> Address {
    Address::repeat_byte(0xc)
}

/// One message of each topic, a rollback, and a stream of a form this version does not know.
fn messages() -> Vec<Step> {
    let depth = json!({ "stream": "1@depth", "view": view(101), "data": {
        "bids": [["2499.900000000000000000", 26_249_990, "0"]], "asks": [], "jitBids": [], "jitAsks": [] } });
    let trade = json!({ "stream": "1@trade", "view": view(101), "data": {
        "id": "101.0.0", "marketId": 1, "price": null, "tick": 26_249_990, "base": "5", "quote": "12",
        "time": 101_000, "isBuyerMaker": true, "tx": format!("0x{:064x}", 9), "takerOwner": format!("0x{:040x}", 0xc),
        "maker": format!("0x{:040x}", 0xd), "makerOwner": format!("0x{:040x}", 0xd), "rebate": "0", "version": 1 } });
    let kline = json!({ "stream": "1@kline_1h", "view": view(101), "data": { "asOfBlock": 100, "kline": [
        1_699_999_200_000_u64, null, null, null, null, "0", 1_700_002_799_999_u64, "0", 0] } });
    let user = json!({ "stream": format!("{:#x}@user", wallet()), "view": view(101),
                       "data": { "orders": [], "account": null, "trades": null, "tradesComplete": false } });
    let rollback = json!({ "rollback": { "toBlock": 100, "toHash": format!("0x{:064x}", 100) }, "view": view(100) });
    let unknown = json!({ "stream": "1@bookTicker", "view": view(101), "data": {} });
    [depth, trade, kline, unknown, user, rollback]
        .into_iter()
        .map(Step::Send)
        .collect()
}

/// The close a reconnect tells, none for a connection that ended without one; none for any other event.
fn reconnected(event: &StreamEvent) -> Option<Option<u16>> {
    match event {
        StreamEvent::Reconnected { close, .. } => Some(*close),
        _ => None,
    }
}

fn topics() -> [Topic; 4] {
    [
        Topic::Depth(MARKET),
        Topic::Trade(MARKET),
        Topic::Kline(MARKET, Interval::H1),
        Topic::User(wallet()),
    ]
}

/// Spec: BACKEND_API 6 (a stream's message `{ stream, view, data }`: `@depth`'s `{ bids, asks, jitBids, jitAsks }`,
/// `@trade`'s a row of `trades`, `@kline_<interval>`'s `{ asOfBlock, kline }`, `@user`'s `{ orders, account, trades,
/// tradesComplete }`, the first three each null when unread; a rollback `{ rollback: { toBlock, toHash }, view }`;
/// streams named with their address lowercase), 1.1 (a client accepts a value it does not know: a stream of a form this
/// version does not know is skipped)
#[tokio::test]
async fn every_topics_message_reads_into_its_event() {
    let mut script = vec![Step::Reply];
    script.extend(messages());
    let (server, api) = serve(vec![script]).await;
    let mut stream = BackendStream::connect(&api, StreamOptions::default())
        .await
        .unwrap();
    stream.subscribe(&topics()).await.unwrap();
    let names: Vec<String> = topics().iter().map(Topic::name).collect();
    assert_eq!(
        server.requests.lock().unwrap()[0],
        (0, "SUBSCRIBE".to_owned(), names)
    );
    assert_eq!(
        topics()[3].name(),
        "0x0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c@user"
    );
    let mut events = Vec::new();
    for _ in 0..5 {
        events.push(stream.next().await.unwrap());
    }
    assert!(
        matches!(&events[0], StreamEvent::Depth { market, crossing: false, view, depth, .. }
        if *market == MARKET && view.block == 101 && depth.bids[0].tick == Tick(26_249_990)
            && depth.jit_bids.is_empty())
    );
    assert!(matches!(&events[1], StreamEvent::Trade { trade, .. } if trade.is_buyer_maker));
    assert!(
        matches!(&events[2], StreamEvent::Kline { interval: Interval::H1, as_of_block: Some(100), kline, .. }
        if kline.open.is_none())
    );
    assert!(
        matches!(&events[3], StreamEvent::User { address, orders: Some(o), account: None, trades: None,
                                                 trades_complete: false, .. }
        if *address == wallet() && o.is_empty())
    );
    assert!(
        matches!(&events[4], StreamEvent::Rollback { to_block: 100, view, .. } if view.block == 100)
    );
}

/// Spec: BACKEND_API 1.1 (the SDK's requests name it as their User-Agent, or the agent the caller sets), 6 (the
/// WebSocket at `/v1/{chain}/ws`)
#[tokio::test]
async fn the_handshake_names_the_clients_user_agent() {
    let (server, api) = serve(vec![vec![Step::Silent], vec![Step::Silent]]).await;
    BackendStream::connect(&api, StreamOptions::default())
        .await
        .unwrap()
        .close()
        .await;
    let named = api.with_user_agent("integrator/1.0").unwrap();
    BackendStream::connect(&named, StreamOptions::default())
        .await
        .unwrap()
        .close()
        .await;
    assert_eq!(
        *server.agents.lock().unwrap(),
        [
            Some(USER_AGENT.to_owned()),
            Some("integrator/1.0".to_owned())
        ]
    );
    assert_eq!(api.ws_url().unwrap().scheme(), "ws");
}

/// Spec: BACKEND_API 6 (a reply `{ result: null, id }`, or `{ error: { code, msg }, id }` with 1.5's codes, the
/// request changing nothing: `-1121` an unknown market; messages of the topics already subscribed may come first)
#[tokio::test]
async fn a_reply_is_found_by_its_id_and_an_error_reply_refuses() {
    let trade = messages().remove(1);
    let script = vec![Step::Reply, trade, Step::Refuse(-1121), Step::Reply];
    let (server, api) = serve(vec![script]).await;
    let mut stream = BackendStream::connect(&api, StreamOptions::default())
        .await
        .unwrap();
    stream.subscribe(&[Topic::Trade(MARKET)]).await.unwrap();
    // The trade comes before the next reply: held, then given.
    let refused = stream.subscribe(&[Topic::Depth(MarketId(99))]).await;
    assert!(
        matches!(
            refused,
            Err(BackendError::Api {
                status: 404,
                code: -1121,
                ..
            })
        ),
        "{refused:?}"
    );
    assert_eq!(stream.topics(), [Topic::Trade(MARKET)]);
    assert!(matches!(
        stream.next().await.unwrap(),
        StreamEvent::Trade { .. }
    ));
    stream.unsubscribe(&[Topic::Trade(MARKET)]).await.unwrap();
    assert!(stream.topics().is_empty());
    let methods: Vec<String> = server
        .requests
        .lock()
        .unwrap()
        .iter()
        .map(|r| r.1.clone())
        .collect();
    assert_eq!(methods, ["SUBSCRIBE", "SUBSCRIBE", "UNSUBSCRIBE"]);
}

/// Spec: BACKEND_API 6 ("Closes": a task closes with 1012 when it stops, 4410 when it switches generation, 1013 a
/// connection that fell behind; a client treats any close the same way: it reconnects and subscribes again)
#[tokio::test]
async fn each_close_reconnects_subscribes_again_and_says_so_once() {
    let trade = messages().remove(1);
    let scripts = vec![
        vec![Step::Reply, trade.clone(), Step::Close(1012)],
        vec![Step::Reply, trade.clone(), Step::Close(4410)],
        vec![Step::Reply, trade.clone(), Step::Close(1013)],
        vec![Step::Reply, trade.clone(), Step::Drop],
        vec![Step::Reply, trade],
    ];
    let (server, api) = serve(scripts).await;
    let mut stream = BackendStream::connect(&api, StreamOptions::default())
        .await
        .unwrap();
    stream
        .subscribe(&[Topic::Trade(MARKET), Topic::Depth(MARKET)])
        .await
        .unwrap();
    let mut closes = Vec::new();
    for _ in 0..4 {
        assert!(matches!(
            stream.next().await.unwrap(),
            StreamEvent::Trade { .. }
        ));
        let StreamEvent::Reconnected { close, .. } = stream.next().await.unwrap() else {
            panic!("no reconnect")
        };
        closes.push(close);
    }
    assert!(matches!(
        stream.next().await.unwrap(),
        StreamEvent::Trade { .. }
    ));
    assert_eq!(closes, [Some(1012), Some(4410), Some(1013), None]);
    let requests = server.requests.lock().unwrap();
    assert_eq!(requests.len(), 5);
    for (connection, (on, method, params)) in requests.iter().enumerate() {
        assert_eq!(
            (*on, method.as_str(), params.as_slice()),
            (
                connection,
                "SUBSCRIBE",
                ["1@trade", "1@depth"].map(str::to_owned).as_slice()
            )
        );
    }
}

/// Spec: BACKEND_API 6 ("Heartbeat": a ping every 30 seconds, which a client answers with a pong)
#[tokio::test]
async fn a_ping_is_answered() {
    let trade = messages().remove(1);
    let (server, api) = serve(vec![vec![Step::Reply, Step::Ping, trade]]).await;
    let mut stream = BackendStream::connect(&api, StreamOptions::default())
        .await
        .unwrap();
    stream.subscribe(&[Topic::Trade(MARKET)]).await.unwrap();
    assert!(matches!(
        stream.next().await.unwrap(),
        StreamEvent::Trade { .. }
    ));
    assert_eq!(*server.pongs.lock().unwrap(), 1);
}

/// The clock's step that tells a wait passed from one not yet: timers fire on whole milliseconds.
const TICK: Duration = Duration::from_millis(1);

/// The longest real time a test waits for the stream and the server: well past what a loaded machine needs.
const PATIENCE: Duration = Duration::from_secs(30);

// The tests below pause tokio's clock while the stream and the server talk over real sockets. A runtime with nothing to
// run parks, and a paused clock then jumps to the next timer even though a socket's bytes are still on their way: the
// stream's idle or handshake limit would pass at once, and on a slow machine it reconnects for ever. So with the clock
// paused a test never awaits the stream: it yields in a loop, which keeps the runtime from parking and still lets every
// task and socket go on, and only advances the clock itself.

/// Runs every task, the clock standing still, until `done`; fails after `PATIENCE` of real time.
async fn until(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + PATIENCE;
    while !done() {
        assert!(
            Instant::now() < deadline,
            "{what}: not within {PATIENCE:?} of real time"
        );
        tokio::task::yield_now().await;
    }
}

/// `task`'s outcome, the clock standing still while it runs; fails after `PATIENCE` of real time.
async fn finished<T>(what: &str, task: tokio::task::JoinHandle<T>) -> T {
    until(what, || task.is_finished()).await;
    task.await.unwrap()
}

/// Runs every task for 300 ms of real time, the clock standing still: what a task does before its next timer, it has
/// done.
async fn settle() {
    let end = Instant::now() + Duration::from_millis(300);
    while Instant::now() < end {
        tokio::task::yield_now().await;
    }
}

/// The connections the server has had.
fn connections(server: &Server) -> usize {
    server.agents.lock().unwrap().len()
}

/// Spec: BACKEND_API 6 ("Heartbeat": a ping every 30 seconds; the load balancer allows four times that): a connection
/// silent for `idle`, no message and no ping, is opened again at once and every topic subscribed again
#[tokio::test]
async fn a_silent_connection_is_opened_again_after_idle() {
    let trade = messages().remove(1);
    let (server, api) = serve(vec![
        vec![Step::Reply, Step::Silent],
        vec![Step::Reply, trade],
    ])
    .await;
    let options = StreamOptions {
        idle: Duration::from_secs(90),
        ..StreamOptions::default()
    };
    let mut stream = BackendStream::connect(&api, options).await.unwrap();
    stream.subscribe(&[Topic::Trade(MARKET)]).await.unwrap();
    tokio::time::pause();
    let next = tokio::spawn(async move {
        let first = stream.next().await.unwrap();
        (first, stream.next().await.unwrap())
    });
    settle().await;
    tokio::time::advance(options.idle - TICK).await;
    settle().await;
    assert_eq!(connections(&server), 1, "silent for less than idle");
    tokio::time::advance(TICK * 2).await;
    until("a new connection", || {
        server.requests.lock().unwrap().len() == 2
    })
    .await;
    let (first, second) = finished("the reconnect and the trade after it", next).await;
    assert_eq!(reconnected(&first), Some(None));
    assert!(matches!(second, StreamEvent::Trade { .. }));
}

/// Spec: BACKEND_API 6 ("Closes": a client reconnects after any close and subscribes again; no document sets the
/// waits): the first reconnect after a connection that carried a message is immediate; each one that ends before
/// anything arrives waits `reconnect`, then twice the last
#[tokio::test]
async fn reconnects_that_fail_wait_longer_each_time() {
    let trade = messages().remove(1);
    let scripts = vec![
        vec![Step::Reply, trade.clone(), Step::Close(1012)],
        vec![Step::Close(1013)],
        vec![Step::Close(1013)],
        vec![Step::Close(1013)],
        vec![Step::Reply, trade],
    ];
    let (server, api) = serve(scripts).await;
    let options = StreamOptions {
        reconnect: Duration::from_secs(1),
        ..StreamOptions::default()
    };
    let mut stream = BackendStream::connect(&api, options).await.unwrap();
    stream.subscribe(&[Topic::Trade(MARKET)]).await.unwrap();
    assert!(matches!(
        stream.next().await.unwrap(),
        StreamEvent::Trade { .. }
    ));
    tokio::time::pause();
    let next = tokio::spawn(async move { stream.next().await.unwrap() });
    // At once after the close: the connection had carried a trade.
    until("an immediate reconnect", || connections(&server) == 2).await;
    for (wait, made) in [(1, 3), (2, 4), (4, 5)] {
        settle().await;
        tokio::time::advance(Duration::from_secs(wait) - TICK).await;
        settle().await;
        assert_eq!(connections(&server), made - 1, "before {wait} s");
        tokio::time::advance(TICK * 2).await;
        until("the next reconnect", || connections(&server) == made).await;
    }
    let last = finished("the last reconnect", next).await;
    assert_eq!(reconnected(&last), Some(Some(1013)));
}

/// Spec: BACKEND_API 6 ("Closes": a task closes with 1013 a connection that fell behind its messages, holding a bounded
/// number for each; a client reconnects and subscribes again); CONTRIBUTING R24 (bounded buffers): a client holds at most
/// 1,000 messages while a request waits for its reply, and past them drops the connection as the server would
#[tokio::test]
async fn a_client_holding_too_many_messages_reconnects() {
    let trade = messages().remove(1);
    let mut first = vec![Step::Reply, Step::Read];
    first.extend(std::iter::repeat_n(trade.clone(), 1_001));
    let (server, api) = serve(vec![first, vec![Step::Reply, trade]]).await;
    let mut stream = BackendStream::connect(&api, StreamOptions::default())
        .await
        .unwrap();
    stream.subscribe(&[Topic::Trade(MARKET)]).await.unwrap();
    // Its reply never comes before the 1,001st message: the connection is dropped, the subscription carried over.
    stream.subscribe(&[Topic::Depth(MARKET)]).await.unwrap();
    for _ in 0..1_000 {
        assert!(matches!(
            stream.next().await.unwrap(),
            StreamEvent::Trade { .. }
        ));
    }
    let dropped = stream.next().await.unwrap();
    assert_eq!(reconnected(&dropped), Some(Some(1013)));
    assert!(matches!(
        stream.next().await.unwrap(),
        StreamEvent::Trade { .. }
    ));
    let last = server.requests.lock().unwrap().last().cloned().unwrap();
    assert_eq!(
        last,
        (
            1,
            "SUBSCRIBE".to_owned(),
            vec!["1@trade".to_owned(), "1@depth".to_owned()]
        )
    );
}
