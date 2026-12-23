//! The backend's WebSocket as a typed stream (BACKEND_API 6): a connection to `/v1/{chain}/ws` that names the client's
//! `User-Agent`, over TLS for `wss`, its connect and handshake within the client's connect limit; `SUBSCRIBE` and
//! `UNSUBSCRIBE`, each waiting for its reply; each message read into an event, a stream of a form this version does not
//! know skipped (1.1). The caller drives it, with no task in the background: messages that arrive
//! while a request waits for its reply are held, a bounded number (R24), and a ping is answered as soon as it is read.
//! Any close, error, or silence longer than `idle` reconnects: at once after a connection that carried anything, else
//! after a wait from `reconnect` doubling to 30 s. Every topic is then subscribed again and [`StreamEvent::Reconnected`]
//! says so; the caller re-aligns as 6, "Closes", says.

use std::collections::VecDeque;
use std::time::Duration;

use alloy_primitives::{Address, B256};
use futures_util::{SinkExt, StreamExt};
use olobook_core::protocol::ids::MarketId;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::protocol::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};
use url::Url;

use super::client::BackendSource;
use super::types::{
    Account, BackendView, Depth, Interval, Kline, MyTrade, Order, Trade, or_null, rows,
};
use crate::error::{BackendError, TimedOut};
use crate::wire::{self, WireError};

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// The longest wait before a reconnect: no document sets one; well inside the load balancer's 120 s (6, "Heartbeat").
const LONGEST_WAIT: Duration = Duration::from_secs(30);

/// How many messages a stream holds while a request waits for its reply (R24): past it the connection is dropped and
/// opened again, as the server drops a connection that fell behind its messages (6, "Closes", 1013).
const HELD: usize = 1_000;

/// The close code of a connection that fell behind its messages or those of its chain's state, or whose task could not
/// make a message of one of its streams (BACKEND_API 6, "Closes"): the client reconnects like for any close.
const FELL_BEHIND: u16 = 1013;

/// A stream of BACKEND_API 6.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Topic {
    /// `<marketId>@depth`: the levels each block changed.
    Depth(MarketId),
    /// `<marketId>@depth@crossing`: as `@depth`, crossing orders included (IS STATE 5), so that a crossed book can be
    /// kept as each block changes it.
    CrossingDepth(MarketId),
    /// `<marketId>@trade`: each fill of the market.
    Trade(MarketId),
    /// `<marketId>@kline_<interval>`: the newest candle, when it changed.
    Kline(MarketId, Interval),
    /// `<address>@user`: the wallet's open orders, account and trades, after each block that names it.
    User(Address),
}

impl Topic {
    /// Its name, as a request names it and a message carries it (the address lowercase).
    pub fn name(&self) -> String {
        match self {
            Self::Depth(m) => format!("{}@depth", m.0),
            Self::CrossingDepth(m) => format!("{}@depth@crossing", m.0),
            Self::Trade(m) => format!("{}@trade", m.0),
            Self::Kline(m, i) => format!("{}@kline_{}", m.0, i.as_str()),
            Self::User(a) => format!("{}@user", wire::write_address(*a)),
        }
    }

    /// The topic a message's `stream` names; none for a form this version does not know.
    fn of_name(name: &str) -> Option<Self> {
        let (on, form) = name.split_once('@')?;
        if form == "user" {
            return wire::parse_address(on).map(Self::User);
        }
        let market = MarketId(on.parse().ok()?);
        match form {
            "depth" => Some(Self::Depth(market)),
            "depth@crossing" => Some(Self::CrossingDepth(market)),
            "trade" => Some(Self::Trade(market)),
            _ => {
                let interval = form.strip_prefix("kline_")?.parse().ok()?;
                Some(Self::Kline(market, interval))
            }
        }
    }
}

/// How a stream waits (BACKEND_API 6).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamOptions {
    /// The wait after a failed reconnect, or after a connection that ended before anything arrived, doubling at each
    /// such one to 30 s: 1 s by default.
    pub reconnect: Duration,
    /// How long a connection may stay silent, no message and no ping, before it is opened again: 90 s by default,
    /// three of the server's 30 s pings (6, "Heartbeat").
    pub idle: Duration,
}

impl Default for StreamOptions {
    fn default() -> Self {
        Self {
            reconnect: Duration::from_secs(1),
            idle: Duration::from_secs(90),
        }
    }
}

/// What a stream gives next (BACKEND_API 6).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum StreamEvent {
    /// `@depth` or `@depth@crossing`: the levels the block changed against the levels last read, the JIT levels
    /// apart, each its new total, `0` for a level that emptied; applied only above the block `GET depth` was read at,
    /// with `crossing` as the stream's.
    #[non_exhaustive]
    Depth {
        /// The market.
        market: MarketId,
        /// Of `@depth@crossing`: crossing orders included.
        crossing: bool,
        /// The view the levels were read at.
        view: BackendView,
        /// The levels.
        depth: Depth,
    },
    /// `@trade`: a fill.
    #[non_exhaustive]
    Trade {
        /// The market.
        market: MarketId,
        /// The fill's block's view.
        view: BackendView,
        /// The fill.
        trade: Trade,
    },
    /// `@kline_<interval>`: the newest candle.
    #[non_exhaustive]
    Kline {
        /// The market.
        market: MarketId,
        /// The interval.
        interval: Interval,
        /// The block the candles are complete up to, which can stay below the newest that the backend's fills job
        /// read (BACKEND_API 1.4, 2); none before it started.
        as_of_block: Option<u64>,
        /// The candle.
        kline: Kline,
    },
    /// `@user`: the wallet's open orders (the first 1,000), its account and its trades, each none when the backend
    /// could not read it.
    #[non_exhaustive]
    User {
        /// The wallet.
        address: Address,
        /// The view they were read at.
        view: BackendView,
        /// Its open orders.
        orders: Option<Vec<Order>>,
        /// Its account, as `GET account` answers it when no token is named.
        account: Option<Account>,
        /// Its trades of the blocks since its previous message, `myTrades`' rows newest first, at most 100.
        trades: Option<Vec<MyTrade>>,
        /// Whether `trades` holds them all: when false, read them with `myTrades`.
        trades_complete: bool,
    },
    /// A rollback: drop what is held above `to_block`; the `@depth` and `@depth@crossing` messages after it are against
    /// the levels at its view, so read `GET depth` again.
    #[non_exhaustive]
    Rollback {
        /// The block the chain went back to.
        to_block: u64,
        /// Its hash.
        to_hash: B256,
        /// The view after it.
        view: BackendView,
    },
    /// Reconnected, every topic subscribed again, after a close with this code (none for an error, a silence or an
    /// end without a close). Re-align as BACKEND_API 6, "Closes", says: `@depth` reads `GET depth`, and
    /// `@depth@crossing` `GET depth` with `crossing`, and applies only the messages above its view; `@user` reads
    /// `account`, `openOrders` and `myTrades` again; every read passes `minBlock` = the last `view.block` applied; after
    /// a 4410, drop the cursors of lists (a new generation).
    #[non_exhaustive]
    Reconnected {
        /// The close's code.
        close: Option<u16>,
    },
}

/// What a connection gave.
#[expect(
    clippy::large_enum_variant,
    reason = "a frame is taken apart as soon as it is read and never kept; what is held is its event"
)]
enum Frame {
    /// A message of a topic, or a rollback.
    Event(Result<StreamEvent, WireError>),
    /// A request's reply: its id, and its error's code and message.
    Reply(u64, Option<(i64, String)>),
    /// Nothing for the caller: a ping answered, a message of an unknown form.
    Nothing,
    /// The connection is gone: closed with this code, or ended, failed or silent.
    Lost(Option<u16>),
}

/// How a request ended.
enum Asked {
    /// Its reply.
    Replied(Result<(), BackendError>),
    /// The connection was lost first: what the request asked is carried by the reconnect.
    Lost,
}

/// The backend's WebSocket (BACKEND_API 6), driven by the caller.
pub struct BackendStream {
    url: Url,
    agent: String,
    handshake: Duration,
    options: StreamOptions,
    socket: Option<Socket>,
    /// The topics subscribed, in the order they were.
    topics: Vec<Topic>,
    next_id: u64,
    held: VecDeque<Result<StreamEvent, WireError>>,
    /// The close of the connection lost, until another is open.
    lost: Option<u16>,
    /// Anything arrived on the connection since it opened.
    heard: bool,
    /// The wait before the next reconnect: none after a connection that carried anything.
    wait: Duration,
}

/// A connection to `url` naming `agent`, its connect and handshake within `limit`.
async fn open(url: &Url, agent: &str, limit: Duration) -> Result<Socket, BackendError> {
    // The clients' rustls provider, as the indexing service's stream installs it: a process with more than one provider
    // compiled in has no default of its own.
    crate::indexer::client::tls_provider();
    let mut request = url
        .as_str()
        .into_client_request()
        .map_err(|e| BackendError::Http(e.to_string()))?;
    let agent = agent
        .parse()
        .map_err(|_| BackendError::Http("a user agent that is no header value".into()))?;
    request.headers_mut().insert("user-agent", agent);
    let (socket, _) = tokio::time::timeout(limit, connect_async(request))
        .await
        .map_err(|_| BackendError::Timeout {
            what: TimedOut::Handshake,
            after: limit,
        })?
        .map_err(|e| BackendError::Http(e.to_string()))?;
    Ok(socket)
}

/// The wait after `wait` when a reconnect failed: `first`, then twice the last, at most 30 s.
fn longer(wait: Duration, first: Duration) -> Duration {
    if wait.is_zero() {
        first
    } else {
        // Doubling a wait of at most 30 s stays far below Duration's bound.
        wait.saturating_mul(2).min(LONGEST_WAIT)
    }
}

/// An error reply's HTTP status, as BACKEND_API 1.5's table pairs it with its code; 0 for a code the table does not
/// list.
fn status_of(code: i64) -> u16 {
    match code {
        -1100 | -1013 | -2010 | -2011 | -2020 => 400,
        -1121 | -2013 => 404,
        -1020 => 405,
        -1007 => 409,
        -1008 => 410,
        -1003 => 429,
        -1000 => 500,
        -1001 => 503,
        _ => 0,
    }
}

/// The event a message of `topic` holds.
fn event(topic: Topic, v: &Value) -> Result<StreamEvent, WireError> {
    let data = wire::field(v, "data")?;
    let view = || BackendView::read(wire::field(v, "view")?);
    Ok(match topic {
        Topic::Depth(market) | Topic::CrossingDepth(market) => StreamEvent::Depth {
            market,
            crossing: matches!(topic, Topic::CrossingDepth(_)),
            view: view()?,
            depth: Depth::read(data)?,
        },
        Topic::Trade(market) => StreamEvent::Trade {
            market,
            view: view()?,
            trade: Trade::read(data)?,
        },
        Topic::Kline(market, interval) => StreamEvent::Kline {
            market,
            interval,
            as_of_block: wire::number_or_null(data, "asOfBlock")?,
            kline: Kline::read(wire::field(data, "kline")?)?,
        },
        Topic::User(address) => StreamEvent::User {
            address,
            view: view()?,
            orders: or_null(wire::field(data, "orders")?, |_| {
                rows(data, "orders", Order::read)
            })?,
            account: or_null(wire::field(data, "account")?, Account::read)?,
            trades: or_null(wire::field(data, "trades")?, |_| {
                rows(data, "trades", MyTrade::read)
            })?,
            trades_complete: wire::flag(data, "tradesComplete")?,
        },
    })
}

/// A text frame: a reply, a rollback, a topic's message, or nothing this version reads.
fn frame(text: &str) -> Frame {
    let Ok(v) = serde_json::from_str::<Value>(text) else {
        return Frame::Nothing;
    };
    if let Some(id) = v.get("id").and_then(Value::as_u64) {
        let error = v.get("error").map(|e| {
            let code = e.get("code").and_then(Value::as_i64).unwrap_or(0);
            let msg = e.get("msg").and_then(Value::as_str).unwrap_or("");
            (code, msg.to_owned())
        });
        return Frame::Reply(id, error);
    }
    if let Some(rollback) = v.get("rollback") {
        return Frame::Event((|| {
            Ok(StreamEvent::Rollback {
                to_block: wire::number(rollback, "toBlock")?,
                to_hash: wire::hash(rollback, "toHash")?,
                view: BackendView::read(wire::field(&v, "view")?)?,
            })
        })());
    }
    match v
        .get("stream")
        .and_then(Value::as_str)
        .and_then(Topic::of_name)
    {
        Some(topic) => Frame::Event(event(topic, &v)),
        None => Frame::Nothing,
    }
}

impl BackendStream {
    /// A stream of `source`'s chain, connected (BACKEND_API 6), naming the client's `User-Agent`; its connect and
    /// handshake within the client's connect limit, past which it is [`BackendError::Timeout`].
    pub async fn connect(
        source: &BackendSource,
        options: StreamOptions,
    ) -> Result<Self, BackendError> {
        let url = source.ws_url()?;
        let agent = source.user_agent().to_owned();
        let handshake = source.timeouts().connect;
        let socket = open(&url, &agent, handshake).await?;
        Ok(Self {
            url,
            agent,
            handshake,
            options,
            socket: Some(socket),
            topics: Vec::new(),
            next_id: 1,
            held: VecDeque::new(),
            lost: None,
            heard: false,
            wait: Duration::ZERO,
        })
    }

    /// The topics subscribed.
    pub fn topics(&self) -> &[Topic] {
        &self.topics
    }

    /// Subscribes to `topics` and waits for the reply: an error reply (`-1121` an unknown market, `-1100` more than
    /// 200 subscriptions, 7) is [`BackendError::Api`] and subscribes none of them. A connection lost before the reply
    /// is opened again by [`Self::next`], which subscribes them with the rest.
    pub async fn subscribe(&mut self, topics: &[Topic]) -> Result<(), BackendError> {
        let new: Vec<Topic> = topics
            .iter()
            .filter(|t| !self.topics.contains(t))
            .copied()
            .collect();
        if new.is_empty() {
            return Ok(());
        }
        self.ensure_open().await?;
        if let Asked::Replied(reply) = self.ask("SUBSCRIBE", &new).await {
            reply?;
        }
        self.topics.extend(new);
        Ok(())
    }

    /// Unsubscribes from `topics` and waits for the reply.
    pub async fn unsubscribe(&mut self, topics: &[Topic]) -> Result<(), BackendError> {
        let gone: Vec<Topic> = topics
            .iter()
            .filter(|t| self.topics.contains(t))
            .copied()
            .collect();
        if gone.is_empty() {
            return Ok(());
        }
        self.ensure_open().await?;
        if let Asked::Replied(reply) = self.ask("UNSUBSCRIBE", &gone).await {
            reply?;
        }
        self.topics.retain(|t| !gone.contains(t));
        Ok(())
    }

    /// The next event. Any close, error or silence reconnects, subscribes every topic again and gives
    /// [`StreamEvent::Reconnected`]: no transport error is returned. A message of a known form that does not read is
    /// [`BackendError::Wire`]; a refused subscription after a reconnect is [`BackendError::Api`], and the stream then
    /// holds no topic.
    pub async fn next(&mut self) -> Result<StreamEvent, BackendError> {
        loop {
            if let Some(held) = self.held.pop_front() {
                return Ok(held?);
            }
            self.ensure_open().await?;
            if let Some(held) = self.held.pop_front() {
                return Ok(held?);
            }
            match self.read().await {
                Frame::Event(event) => return Ok(event?),
                Frame::Reply(..) | Frame::Nothing => {}
                Frame::Lost(close) => self.lose(close),
            }
        }
    }

    /// Closes the connection.
    pub async fn close(self) {
        if let Some(mut socket) = self.socket {
            match socket.close(None).await {
                // Closed, or gone already when it cannot take the close: either way nothing is left open.
                Ok(()) | Err(_) => {}
            }
        }
    }

    /// The connection gone with `close`: the next reconnect at once when it carried anything, else after the wait.
    fn lose(&mut self, close: Option<u16>) {
        self.socket = None;
        self.lost = close;
        self.wait = if self.heard {
            Duration::ZERO
        } else {
            self.longer_wait()
        };
        self.heard = false;
    }

    /// The wait after one that failed.
    fn longer_wait(&self) -> Duration {
        longer(self.wait, self.options.reconnect)
    }

    /// An open connection with every topic subscribed: the one there is, or a new one, after which
    /// [`StreamEvent::Reconnected`] is held.
    async fn ensure_open(&mut self) -> Result<(), BackendError> {
        while self.socket.is_none() {
            if !self.wait.is_zero() {
                tokio::time::sleep(self.wait).await;
            }
            match open(&self.url, &self.agent, self.handshake).await {
                Ok(socket) => self.socket = Some(socket),
                Err(_) => {
                    self.wait = self.longer_wait();
                    continue;
                }
            }
            let close = self.lost;
            if !self.topics.is_empty() {
                let topics = self.topics.clone();
                match self.ask("SUBSCRIBE", &topics).await {
                    Asked::Lost => continue,
                    Asked::Replied(Ok(())) => {}
                    Asked::Replied(Err(refused)) => {
                        self.topics.clear();
                        self.held.push_back(Ok(StreamEvent::Reconnected { close }));
                        return Err(refused);
                    }
                }
            }
            self.held.push_back(Ok(StreamEvent::Reconnected { close }));
        }
        Ok(())
    }

    /// Sends a request for `topics` and waits for its reply, holding the messages that come first.
    async fn ask(&mut self, method: &str, topics: &[Topic]) -> Asked {
        let id = self.next_id;
        // One id a request: u64 is never exhausted.
        self.next_id = self.next_id.saturating_add(1);
        let names: Vec<String> = topics.iter().map(Topic::name).collect();
        let request = json!({ "method": method, "params": names, "id": id }).to_string();
        let Some(socket) = self.socket.as_mut() else {
            return Asked::Lost;
        };
        if socket.send(Message::Text(request)).await.is_err() {
            self.lose(None);
            return Asked::Lost;
        }
        loop {
            match self.read().await {
                Frame::Reply(got, error) if got == id => {
                    return Asked::Replied(match error {
                        None => Ok(()),
                        // A reply's error is `{ code, msg }` (BACKEND_API 6): no details.
                        Some((code, message)) => Err(BackendError::Api {
                            status: status_of(code),
                            code,
                            message,
                            details: None,
                        }),
                    });
                }
                Frame::Reply(..) | Frame::Nothing => {}
                Frame::Event(event) => {
                    if self.held.len() >= HELD {
                        self.lose(Some(FELL_BEHIND));
                        return Asked::Lost;
                    }
                    self.held.push_back(event);
                }
                Frame::Lost(close) => {
                    self.lose(close);
                    return Asked::Lost;
                }
            }
        }
    }

    /// The connection's next frame, within `idle`; a ping is answered at once.
    async fn read(&mut self) -> Frame {
        let Some(socket) = self.socket.as_mut() else {
            return Frame::Lost(self.lost);
        };
        let message = match tokio::time::timeout(self.options.idle, socket.next()).await {
            Ok(Some(Ok(message))) => message,
            Err(_) | Ok(None | Some(Err(_))) => return Frame::Lost(None),
        };
        match message {
            Message::Close(close) => Frame::Lost(close.map(|c| u16::from(c.code))),
            Message::Text(text) => {
                self.heard = true;
                frame(&text)
            }
            // tungstenite queued the pong as it read the ping; flushing sends it now.
            Message::Ping(_) => {
                self.heard = true;
                match socket.flush().await {
                    Ok(()) => Frame::Nothing,
                    Err(_) => Frame::Lost(None),
                }
            }
            Message::Binary(_) | Message::Pong(_) | Message::Frame(_) => Frame::Nothing,
        }
    }
}

#[cfg(test)]
mod tests;
