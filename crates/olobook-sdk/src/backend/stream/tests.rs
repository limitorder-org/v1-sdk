//! A stream's names and frames read as BACKEND_API 6 writes them.

use alloy_primitives::address;
use olobook_core::protocol::ids::VersionNo;

use super::*;

/// Spec: BACKEND_API 6 (a stream is named `<marketId>@depth`, `<marketId>@depth@crossing`, `<marketId>@trade`,
/// `<marketId>@kline_<interval>` (2's intervals) or `<address>@user`, and written back with its address lowercase)
#[test]
fn a_topic_is_named_and_read_back_by_its_name() {
    let wallet = address!("00000000000000000000000000000000000000Ab");
    let topics = [
        (Topic::Depth(MarketId(7)), "7@depth"),
        (Topic::CrossingDepth(MarketId(7)), "7@depth@crossing"),
        (Topic::Trade(MarketId(7)), "7@trade"),
        (Topic::Kline(MarketId(7), Interval::M15), "7@kline_15m"),
        (
            Topic::User(wallet),
            "0x00000000000000000000000000000000000000ab@user",
        ),
    ];
    for (topic, name) in topics {
        assert_eq!(topic.name(), name);
        assert_eq!(Topic::of_name(name), Some(topic));
    }
    for unknown in [
        "7@bookTicker",
        "7@kline_2h",
        "7@depth@all",
        "x@depth",
        "7depth",
        "0xAB@user",
    ] {
        assert_eq!(Topic::of_name(unknown), None, "{unknown}");
    }
}

/// Spec: BACKEND_API 6 (a reply `{ result: null, id }` or `{ error: { code, msg }, id }`; a message `{ stream, view,
/// data }`; a rollback `{ rollback: { toBlock, toHash }, view }`), 1.1 (a form this version does not know is skipped),
/// 1.5 (each error code's HTTP status)
#[test]
fn frames_read_as_replies_events_or_nothing() {
    assert!(matches!(
        frame(r#"{"result":null,"id":4}"#),
        Frame::Reply(4, None)
    ));
    let Frame::Reply(5, Some((code, msg))) =
        frame(r#"{"error":{"code":-1100,"msg":"too many"},"id":5}"#)
    else {
        panic!("not an error reply")
    };
    assert_eq!(
        (code, msg.as_str(), status_of(code)),
        (-1100, "too many", 400)
    );
    assert_eq!(
        (
            status_of(-1121),
            status_of(-1007),
            status_of(-2020),
            status_of(-9)
        ),
        (404, 409, 400, 0)
    );
    let view = r#"{"generation":1,"block":9,"hash":"0x0000000000000000000000000000000000000000000000000000000000000009","time":9000}"#;
    let rollback = format!(
        r#"{{"rollback":{{"toBlock":8,"toHash":"0x{:064x}"}},"view":{view}}}"#,
        8
    );
    assert!(matches!(
        frame(&rollback),
        Frame::Event(Ok(StreamEvent::Rollback { to_block: 8, .. }))
    ));
    let unknown = format!(r#"{{"stream":"7@bookTicker","view":{view},"data":{{}}}}"#);
    assert!(matches!(frame(&unknown), Frame::Nothing));
    // A known form whose data does not read: an error, by its field.
    let broken = format!(r#"{{"stream":"7@trade","view":{view},"data":{{}}}}"#);
    let Frame::Event(Err(error)) = frame(&broken) else {
        panic!("read")
    };
    assert_eq!(error.field, "id");
}

/// Spec: BACKEND_API 6 ("Heartbeat": the load balancer closes a connection silent four times 30 s; no document sets a
/// reconnect's waits): the wait after a failed reconnect is the first one, then twice the last, at most 30 s
#[test]
fn a_failed_reconnects_wait_doubles_to_30_seconds() {
    let first = Duration::from_secs(1);
    let mut wait = Duration::ZERO;
    let mut waits = Vec::new();
    for _ in 0..7 {
        wait = longer(wait, first);
        waits.push(wait.as_secs());
    }
    assert_eq!(waits, [1, 2, 4, 8, 16, 30, 30]);
}

/// A message of `stream` with `data`, at block 9.
fn message(stream: &str, data: &Value) -> String {
    let view =
        json!({ "generation": 1, "block": 9, "hash": format!("0x{:064x}", 9), "time": 9000 });
    json!({ "stream": stream, "view": view, "data": data }).to_string()
}

/// Spec: BACKEND_API 6 (`@depth@crossing`, as `@depth` with crossing orders; `@depth`'s `{ bids, asks, jitBids,
/// jitAsks }`; `@trade`'s row of `trades` with `takerOwner`; `@user`'s `{ orders, account, trades, tradesComplete }`,
/// `trades` `myTrades`' rows, null with `tradesComplete` false when unread)
#[test]
fn a_streams_data_reads_into_its_event() {
    let levels =
        json!({ "bids": [], "asks": [], "jitBids": [["1.0", 26_250_010, "5"]], "jitAsks": [] });
    let Frame::Event(Ok(StreamEvent::Depth {
        market,
        crossing,
        depth,
        ..
    })) = frame(&message("7@depth@crossing", &levels))
    else {
        panic!("not a depth event")
    };
    assert_eq!((market, crossing), (MarketId(7), true));
    assert_eq!((depth.jit_bids.len(), depth.jit_asks.len()), (1, 0));
    let fill = json!({ "id": "9.0.0", "marketId": 7, "price": null, "tick": 26_250_010, "base": "5", "quote": "12",
                       "time": 9000, "isBuyerMaker": true, "tx": format!("0x{:064x}", 9),
                       "takerOwner": format!("0x{:040x}", 0xcc), "maker": format!("0x{:040x}", 0xdd),
                       "makerOwner": format!("0x{:040x}", 0xd0), "rebate": "1", "version": 2 });
    let Frame::Event(Ok(StreamEvent::Trade { trade, .. })) = frame(&message("7@trade", &fill))
    else {
        panic!("not a trade event")
    };
    assert_eq!(
        (trade.taker_owner, trade.version),
        (
            address!("00000000000000000000000000000000000000cc"),
            VersionNo(2)
        )
    );
    let take = json!({ "id": "9.1", "isMaker": false, "isBuyer": true, "marketId": 7, "averagePrice": null,
                       "firstPrice": null, "firstTick": 26_250_010, "lastPrice": null, "lastTick": 26_250_010,
                       "base": "5", "quote": "12", "fee": "1", "time": 9000, "tx": format!("0x{:064x}", 9),
                       "version": 2 });
    let wallet = "0x00000000000000000000000000000000000000cc@user";
    let read = |data: Value| match frame(&message(wallet, &data)) {
        Frame::Event(Ok(StreamEvent::User {
            trades,
            trades_complete,
            ..
        })) => (trades.map(|t| t.len()), trades_complete),
        _ => panic!("not a user event"),
    };
    let user = |trades: Value, complete: Value| json!({ "orders": null, "account": null, "trades": trades, "tradesComplete": complete });
    assert_eq!(read(user(json!([take]), json!(true))), (Some(1), true));
    assert_eq!(read(user(json!(null), json!(false))), (None, false));
    let refused = |data: &Value| match frame(&message(wallet, data)) {
        Frame::Event(Err(error)) => error.field,
        _ => panic!("read"),
    };
    assert_eq!(refused(&user(json!([{}]), json!(true))), "isMaker");
    for field in ["orders", "account", "trades", "tradesComplete"] {
        let mut without = user(json!(null), json!(false));
        without.as_object_mut().unwrap().remove(field);
        assert_eq!(refused(&without), field);
    }
}
