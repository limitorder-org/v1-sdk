//! What `IndexerSource` makes of the stream's blocks, tokens and failures (IS API 4.1-4.3; SYNC.md 5.3, 7.5; STATE.md
//! 6), against a mock indexing service over devnet-full that says each block again as often as it is asked for, as
//! service v0.13.0 and as the one after it: a token sent again once its metadata is known, a message at and past the
//! size limit, a connection cut or silent in the middle of a block, and a message that cannot be read or applied. For
//! each: what a caller is told, that the source ends at the service's last block with the oracle's hash, and that it
//! asks for nothing more from then on. And a source that is dropped, which asks for nothing more either.

#![cfg(test)]

#[path = "support/cutting_proxy.rs"]
mod cutting_proxy;
#[expect(
    dead_code,
    reason = "these tests connect through the proxy; the mock's own connects are the other tests'"
)]
mod support;

use cutting_proxy::{Step, proxy};
use olobook_core::protocol::ids::TokenId;
use olobook_sdk::error::IndexerError;
use olobook_sdk::indexer::{
    HashCheck, IndexerClient, IndexerOptions, IndexerSource, ReloadReason, SourceEvent,
    SourceStatus,
};
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};
use support::mock_indexer::{Fault, Mock, serve};
use tokio::sync::Notify;
use tokio::sync::broadcast::{Receiver, error::RecvError};

/// The blocks.jsonl line the snapshot is taken after, and the line `/events` serves up to (exclusive): the stream
/// starts with that one.
const SNAPSHOT: usize = 300;
const EVENTS_UNTIL: usize = 400;

/// The line whose block registers tokens 6 and 7; tokens 1 to 5 are registered before the snapshot.
const LISTING: usize = 412;

/// The longest any of these waits: well past what a loaded machine needs.
const PATIENCE: Duration = Duration::from_secs(60);

const RECONNECT: Duration = Duration::from_millis(50);

/// The silence the tests of a silent stream take for a break: ten of the mock's heartbeats.
const IDLE: Duration = Duration::from_secs(2);

/// The number of the block at each line of blocks.jsonl.
fn numbers() -> Vec<u64> {
    let blocks = olobook_conformance::blocks("devnet-full", "blocks.jsonl").unwrap();
    blocks.iter().map(|b| b.number).collect()
}

/// A source of `mock`, its stream's connections played by `script`, its options as `set` makes them.
async fn connect(
    mock: &Arc<Mock>,
    script: &[Step],
    set: impl FnOnce(&mut IndexerOptions),
) -> Result<IndexerSource, IndexerError> {
    let base = proxy(&serve(mock.clone()).await, script).await;
    let client = IndexerClient::new(base, mock.chain_id.to_string(), None).unwrap();
    let mut options = IndexerOptions::new(mock.chain_id, mock.book.parse().unwrap());
    options.page = 40;
    options.reconnect = RECONNECT;
    set(&mut options);
    IndexerSource::connect(client, options).await
}

/// Every request the mock has had, the stream's handshakes included.
fn asked(mock: &Mock) -> usize {
    mock.agents.lock().unwrap().len()
}

/// What `source` tells its subscriber, but its blocks, until it follows at the mock's last block, its hash the
/// oracle's; from then on it asks for nothing more.
async fn story(source: &IndexerSource, mock: &Mock) -> Vec<SourceEvent> {
    let mut events = source.subscribe();
    let (last, last_hash, oracle) = mock.last();
    let deadline = Instant::now() + PATIENCE;
    loop {
        let view = source.view().unwrap();
        // A state caught up by pages alone is there before its stream is open.
        let there = (view.block, view.hash) == (last, last_hash) && mock.streams.load(Relaxed) > 0;
        if there && source.status() == SourceStatus::Following {
            break;
        }
        assert!(Instant::now() < deadline, "not at block {last}: {view:?}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(source.read(|s| s.hashes().book).unwrap(), oracle);
    let before = asked(mock);
    tokio::time::sleep(RECONNECT * 6).await;
    assert_eq!(asked(mock), before, "it still asks, at the last block");
    let mut told = Vec::new();
    while let Ok(event) = events.try_recv() {
        if !matches!(event, SourceEvent::Block { .. }) {
            told.push(event);
        }
    }
    told
}

/// The one reload of `told`: the last block applied before it, why, and the block it was swapped in at.
fn one_reload(told: &[SourceEvent]) -> (u64, ReloadReason, u64) {
    let [
        SourceEvent::Reloading { block, reason, .. },
        SourceEvent::Reloaded { block: swapped, .. },
    ] = told
    else {
        panic!("one reload and nothing else: {told:?}")
    };
    (*block, reason.clone(), *swapped)
}

/// A token of a message, as the service writes it: its metadata read at `block`, none of it known at null; the mock
/// gives it its address.
fn token(id: u32, symbol: Option<&str>, block: Option<u64>) -> Value {
    json!({
        "tokenId": id, "symbol": symbol, "name": symbol.map(|s| format!("{s} token")), "decimals": symbol.map(|_| 18),
        "metadataBlock": block,
    })
}

/// The metadata the state holds of a token: its symbol, name and decimals, and the block they were read at.
fn metadata(source: &IndexerSource, id: u32) -> (Option<String>, Option<String>, Option<u8>, u64) {
    let token = source.read(|s| s.book().token(TokenId(id)).cloned());
    let token = token.unwrap().unwrap();
    (
        token.symbol,
        token.name,
        token.decimals,
        token.metadata_block,
    )
}

/// The metadata of [`token`] with `symbol`, read at `block`.
fn known(symbol: &str, block: u64) -> (Option<String>, Option<String>, Option<u8>, u64) {
    let name = format!("{symbol} token");
    (Some(symbol.to_owned()), Some(name), Some(18), block)
}

/// Spec: IS API 4.3 (`tokens`: the tokens whose record the block changed, `metadataBlock` null while the metadata is
/// not read); SYNC.md 5.3 (a token's metadata is in no hash: the full hash is checked here); STATE.md 2 (0 until read):
/// a token listed with none is taken as listed, and each sent again is taken by its id, one whose registering block the
/// journal still holds, one whose block is final, and one registered before the snapshot, from the stream and from
/// `/events` pages, which no longer write `rollback`
#[tokio::test]
async fn a_token_is_taken_again_once_its_metadata_is_known() {
    let n = numbers();
    for events_until in [EVENTS_UNTIL, n.len()] {
        let streamed = events_until == EVENTS_UNTIL;
        let mock = Mock::devnet(SNAPSHOT, events_until, Fault::None);
        *mock.writes_rollback.lock().unwrap() = false;
        *mock.tokens.lock().unwrap() = [
            (
                n[LISTING],
                json!([token(6, None, None), token(7, None, None)]),
            ),
            (
                n[LISTING + 1],
                json!([token(6, Some("SIX"), Some(n[LISTING]))]),
            ),
            (
                n[LISTING + 4],
                json!([
                    token(7, Some("SEVEN"), Some(n[LISTING + 3])),
                    token(1, Some("ONE"), Some(n[LISTING + 3])),
                    token(2, None, Some(n[LISTING + 3])),
                    token(4, None, None),
                ]),
            ),
        ]
        .into();
        // The listing's block is final before token 7 is sent again.
        let finalized = n[LISTING + 2];
        let hash =
            olobook_conformance::blocks("devnet-full", "blocks.jsonl").unwrap()[LISTING + 2].hash;
        let text = json!({ "type": "finalized", "block": finalized, "hash": hash }).to_string();
        *mock.after.lock().unwrap() = [(finalized, text)].into();
        let source = connect(&mock, &[], |o| o.check = HashCheck::Full)
            .await
            .unwrap();
        let told = story(&source, &mock).await;
        let final_too = streamed.then_some(SourceEvent::Finalized { block: finalized });
        assert_eq!(told, final_too.into_iter().collect::<Vec<_>>());
        assert_eq!((source.reloads(), mock.snapshots.load(Relaxed)), (0, 1));
        assert_eq!(metadata(&source, 6), known("SIX", n[LISTING]));
        assert_eq!(metadata(&source, 7), known("SEVEN", n[LISTING + 3]));
        assert_eq!(metadata(&source, 1), known("ONE", n[LISTING + 3]));
        // Read, and the token gives none; sent and still not read; and one never sent.
        assert_eq!(metadata(&source, 2), (None, None, None, n[LISTING + 3]));
        assert_eq!(metadata(&source, 4), (None, None, None, 0));
        assert_eq!(metadata(&source, 3), (None, None, None, 0));
        source.shutdown().await;
    }
}

/// Spec: IS API 4.2 (service v0.13.0: `"rollback": null` in every page), 4.3 (its `tokens`: those the block registers,
/// each with the number of the block its metadata was read at): the source follows it as it is
#[tokio::test]
async fn service_v0_13_0_is_followed_as_it_is() {
    let n = numbers();
    let mock = Mock::devnet(SNAPSHOT, EVENTS_UNTIL, Fault::None);
    let registered = json!([
        token(6, Some("SIX"), Some(n[LISTING])),
        token(7, None, Some(n[LISTING]))
    ]);
    *mock.tokens.lock().unwrap() = [(n[LISTING], registered)].into();
    let source = connect(&mock, &[], |_| {}).await.unwrap();
    assert_eq!(story(&source, &mock).await, vec![]);
    assert_eq!((source.reloads(), mock.snapshots.load(Relaxed)), (0, 1));
    assert_eq!(metadata(&source, 6), known("SIX", n[LISTING]));
    assert_eq!(metadata(&source, 7), (None, None, None, n[LISTING]));
    source.shutdown().await;
}

/// Spec: IS API 4.3 (`rollback`: undo every block above `toBlock`); STATE.md 6.1, 6.3 (a change is undone with its
/// block); SYNC.md 5.3: metadata that came with a block rolled back is not known any more, though the token was
/// registered long before
#[tokio::test]
async fn metadata_is_undone_with_the_block_that_brought_it() {
    let mock = Mock::devnet(SNAPSHOT, EVENTS_UNTIL, Fault::Reorg);
    let (last, _, _) = mock.last();
    *mock.orphan_tokens.lock().unwrap() = json!([token(1, Some("ONE"), Some(last))]);
    let before = last - 1;
    *mock.tokens.lock().unwrap() = [(before, json!([token(2, Some("TWO"), Some(before))]))].into();
    let source = connect(&mock, &[], |_| {}).await.unwrap();
    let told = story(&source, &mock).await;
    assert!(
        matches!(told[..], [SourceEvent::Rollback { to_block, .. }] if to_block == before),
        "{told:?}"
    );
    assert_eq!(metadata(&source, 1), (None, None, None, 0));
    assert_eq!(metadata(&source, 2), known("TWO", before));
    source.shutdown().await;
}

/// 128 MiB, the largest message a client takes (IS API 4.3).
const LIMIT: usize = 134_217_728;

/// Limits no message of that size passes, however loaded the machine: the mock makes it on the one thread that the
/// source's handshake waits on too, and these tests are of its size.
fn unhurried(options: &mut IndexerOptions) {
    options.timeouts.connect = PATIENCE;
    options.timeouts.idle = PATIENCE;
}

/// Spec: IS API 4.3 (a client takes messages of up to 128 MiB): a block's message of exactly that is applied as any
/// other, no snapshot read
#[tokio::test]
async fn a_message_of_the_largest_size_is_applied() {
    let mock = Mock::devnet(SNAPSHOT, EVENTS_UNTIL, Fault::None);
    *mock.padded.lock().unwrap() = Some((numbers()[EVENTS_UNTIL + 1], LIMIT));
    let source = connect(&mock, &[], unhurried).await.unwrap();
    assert_eq!(story(&source, &mock).await, vec![]);
    assert_eq!((source.reloads(), mock.streams.load(Relaxed)), (0, 1));
    source.shutdown().await;
}

/// Spec: IS API 4.3 (a client takes messages of up to 128 MiB, and loads the snapshot for one past it): one byte more
/// is asked for once only; the snapshot is past it, and the caller is told its size and the limit
#[tokio::test]
async fn a_message_past_the_largest_size_loads_the_snapshot_at_once() {
    let n = numbers();
    let big = EVENTS_UNTIL + 1;
    let mock = Mock::devnet_then(SNAPSHOT, Some(big), EVENTS_UNTIL, Fault::None);
    *mock.padded.lock().unwrap() = Some((n[big], LIMIT + 1));
    let source = connect(&mock, &[], unhurried).await.unwrap();
    let told = story(&source, &mock).await;
    let reason = ReloadReason::TooBig {
        size: LIMIT + 1,
        limit: LIMIT,
    };
    assert_eq!(one_reload(&told), (n[big - 1], reason, n[big]));
    assert_eq!((source.reloads(), mock.snapshots.load(Relaxed)), (1, 2));
    let afters = mock.stream_afters.lock().unwrap().clone();
    assert_eq!(afters, vec![n[EVENTS_UNTIL - 1], n[big]]);
    source.shutdown().await;
}

/// Spec: IS API 4.3, SYNC.md 7.5 step 4 (a stream that broke resumes after the last applied block; the second failure
/// with the same last applied block loads the snapshot; a close 1009, message too big, is such a failure, and a
/// connection not made or another close is none): in the middle of a block, cut or silent there with the connection
/// open, twice after the same block; a stream that did not open, or was closed, between the two changes nothing.
/// `IndexerSource`'s own rule, which no document sets (`indexer/source/follow.rs`): a silence past `Timeouts::idle` is
/// such a failure
#[tokio::test]
async fn a_stream_that_breaks_twice_after_a_block_loads_the_snapshot() {
    use Step::{Close, Cut, Refuse, Stall};
    let n = numbers();
    let before = n[EVENTS_UNTIL - 1];
    let scripts: [&[Step]; 7] = [
        &[Cut(0), Cut(0)],
        &[Cut(0), Refuse, Refuse, Cut(0)],
        &[Cut(0), Close(1013), Close(1012), Cut(0)],
        &[Stall(0), Stall(0)],
        // The first one after an earlier block does not count.
        &[Cut(0), Cut(2), Stall(0)],
        &[Close(1009), Close(1013), Close(1009)],
        &[Cut(0), Close(1009)],
    ];
    let runs = scripts.map(|script| {
        let n = n.clone();
        async move {
            let later = EVENTS_UNTIL + 2;
            let mock = Mock::devnet_then(SNAPSHOT, Some(later), EVENTS_UNTIL, Fault::None);
            let source = connect(&mock, script, |o| {
                o.timeouts.idle = IDLE;
            })
            .await
            .unwrap();
            let told = story(&source, &mock).await;
            let (block, reason, swapped) = one_reload(&told);
            let at = if script.contains(&Cut(2)) {
                n[EVENTS_UNTIL + 1]
            } else {
                before
            };
            assert_eq!((block, swapped), (at, n[later]), "{script:?}");
            let ReloadReason::Broken { problem } = reason else {
                panic!("{script:?}: {reason:?}")
            };
            let silent = script.last() == Some(&Stall(0));
            assert_eq!(problem.contains("timed out"), silent, "{problem}");
            let too_big = script.last() == Some(&Close(1009));
            assert_eq!(problem.contains("1009"), too_big, "{problem}");
            assert_eq!((source.reloads(), mock.snapshots.load(Relaxed)), (1, 2));
            source.shutdown().await;
        }
    });
    futures_util::future::join_all(runs).await;
}

/// Spec: IS API 4.3 (the client resumes with after/hash from its last applied block): a stream that broke once after a
/// block, each time after another one, by a close 1009 too, one refused any number of times, and one closed any number
/// of times (1013, or a code the document does not name) resume there, and no snapshot is read again
#[tokio::test]
async fn a_stream_that_breaks_once_is_refused_or_closed_resumes() {
    use Step::{Close, Cut, Refuse, Stall};
    let scripts: [&[Step]; 5] = [
        &[Cut(0), Cut(1), Cut(1), Cut(3)],
        &[Close(1009), Cut(1)],
        &[Refuse, Refuse, Refuse, Refuse],
        &[Close(1013), Close(1011), Close(1013), Close(1011)],
        &[Stall(0), Close(1012), Refuse],
    ];
    let runs = scripts.map(|script| async move {
        let mock = Mock::devnet(SNAPSHOT, EVENTS_UNTIL, Fault::None);
        let source = connect(&mock, script, |o| {
            o.timeouts.idle = IDLE;
        })
        .await
        .unwrap();
        assert_eq!(story(&source, &mock).await, vec![], "{script:?}");
        assert_eq!((source.reloads(), mock.snapshots.load(Relaxed)), (0, 1));
        source.shutdown().await;
    });
    futures_util::future::join_all(runs).await;
}

/// What is wrong with the message of a block, or with the one right after it.
enum Wrong {
    Fault(Fault),
    Tokens(Value),
    After(String),
}

/// Token 1 at token 2's address, and what is said of it. The two are the base and the quote of the first market listed,
/// in devnet-full's block 10 (EVENTS.md 4.1: the registry takes a listing's base first).
fn elsewhere() -> (Value, String) {
    let one = "0x9fe46736679d2d9a65f0992f2272de9f3c7fa6e0";
    let two = "0xcf7ed3acca5a467e9e704c703e8d87f634fb0fc9";
    let mut token = token(1, Some("ONE"), Some(1));
    token["address"] = json!(two);
    (token, format!("token 1 is {one} in the state, not {two}"))
}

/// Spec: IS API 4.3 (a hash that differs, a rollback below the snapshot: reload the snapshot; the messages' fields, a
/// token's id and its address among them); STATE.md 6 (a block that fails is undone), 9.1: a message that cannot be
/// read or applied comes again on every resume, so none is made after it: one snapshot, which is past it, and the
/// caller is told what was wrong
#[tokio::test]
async fn a_message_that_cannot_be_read_or_applied_loads_the_snapshot() {
    let n = numbers();
    let (good, bad) = (n[EVENTS_UNTIL - 1], n[EVENTS_UNTIL]);
    let hash = "0x00000000000000000000000000000000000000000000000000000000000000aa";
    let refused = |problem: &str| ReloadReason::Refused {
        problem: problem.to_owned(),
    };
    let mut no_metadata_block = token(1, Some("ONE"), Some(1));
    no_metadata_block
        .as_object_mut()
        .unwrap()
        .remove("metadataBlock");
    let cases = [
        (
            Wrong::Fault(Fault::WrongHash),
            good,
            ReloadReason::HashMismatch { block: bad },
        ),
        (
            Wrong::Tokens(json!([token(99, Some("NONE"), Some(1))])),
            good,
            refused("token metadata: token 99 is not registered"),
        ),
        (
            Wrong::Tokens(json!([elsewhere().0])),
            good,
            refused(&elsewhere().1),
        ),
        (
            Wrong::Tokens(json!([no_metadata_block])),
            good,
            ReloadReason::Unreadable {
                problem: "field metadataBlock: missing".to_owned(),
            },
        ),
        (
            Wrong::After(json!({ "type": "finalized", "block": 9_999, "hash": hash }).to_string()),
            bad,
            refused(&format!(
                "journal: block 9999 is above the cursor block {bad}"
            )),
        ),
        (
            Wrong::After(json!({ "type": "rollback", "toBlock": 10, "toHash": hash }).to_string()),
            bad,
            ReloadReason::Rollback { to_block: 10 },
        ),
        (
            Wrong::After(
                json!({ "type": "rollback", "toBlock": good, "toHash": hash }).to_string(),
            ),
            // Undone to the block it named, whose hash is another one.
            good,
            ReloadReason::Rollback { to_block: good },
        ),
        (
            Wrong::After(json!({ "type": "hello", "generation": 8 }).to_string()),
            bad,
            ReloadReason::Asked,
        ),
    ];
    let runs = cases.map(|(wrong, block, reason)| async move {
        let fault = match wrong {
            Wrong::Fault(fault) => fault,
            Wrong::Tokens(_) | Wrong::After(_) => Fault::None,
        };
        let mock = Mock::devnet_then(SNAPSHOT, Some(EVENTS_UNTIL), EVENTS_UNTIL, fault);
        match wrong {
            Wrong::Fault(_) => {}
            Wrong::Tokens(tokens) => *mock.tokens.lock().unwrap() = [(bad, tokens)].into(),
            Wrong::After(text) => *mock.after.lock().unwrap() = [(bad, text)].into(),
        }
        let source = connect(&mock, &[], |_| {}).await.unwrap();
        let told = story(&source, &mock).await;
        assert_eq!(one_reload(&told), (block, reason, bad));
        assert_eq!((source.reloads(), mock.snapshots.load(Relaxed)), (1, 2));
        let afters = mock.stream_afters.lock().unwrap().clone();
        assert_eq!(afters, vec![good, bad]);
        source.shutdown().await;
    });
    futures_util::future::join_all(runs).await;
}

/// Spec: IS API 4.3 (a stream's message is JSON); `ReloadReason`'s text, for a log: a frame that is no JSON
#[tokio::test]
async fn a_frame_that_is_no_json_loads_the_snapshot() {
    let bad = numbers()[EVENTS_UNTIL];
    let mock = Mock::devnet_then(SNAPSHOT, Some(EVENTS_UNTIL), EVENTS_UNTIL, Fault::None);
    *mock.after.lock().unwrap() = [(bad, "<html>".to_owned())].into();
    let source = connect(&mock, &[], |_| {}).await.unwrap();
    let (block, reason, _) = one_reload(&story(&source, &mock).await);
    assert_eq!(block, bad);
    assert!(
        reason
            .to_string()
            .starts_with("a message that cannot be read: json: "),
        "{reason}"
    );
    source.shutdown().await;
}

/// Spec: IS API 4.1, 4.2: a page a connect cannot apply loads the snapshot once more, which is past it, and the connect
/// succeeds; one still not applied then is the connect's error, and nothing is asked for a third time
#[tokio::test]
async fn a_connect_loads_the_snapshot_once_more_for_a_page_it_cannot_apply() {
    let bad = numbers()[SNAPSHOT + 50];
    let unknown = json!([token(99, None, None)]);
    let mock = Mock::devnet_then(SNAPSHOT, Some(SNAPSHOT + 50), EVENTS_UNTIL, Fault::None);
    *mock.tokens.lock().unwrap() = [(bad, unknown.clone())].into();
    let source = connect(&mock, &[], |_| {}).await.unwrap();
    assert_eq!(story(&source, &mock).await, vec![]);
    assert_eq!((source.reloads(), mock.snapshots.load(Relaxed)), (1, 2));
    source.shutdown().await;
    let mock = Mock::devnet(SNAPSHOT, EVENTS_UNTIL, Fault::None);
    *mock.tokens.lock().unwrap() = [(bad, unknown)].into();
    let refused = connect(&mock, &[], |_| {}).await.err();
    assert!(
        matches!(refused, Some(IndexerError::Amend(_))),
        "{refused:?}"
    );
    assert_eq!(mock.snapshots.load(Relaxed), 2);
}

/// Spec: IS API 4.2 (`next` is the last block's number when more follow, so a page with one has a block): a page with a
/// `next` and no block is refused, not asked for again and again
#[tokio::test]
async fn a_page_with_a_next_and_no_block_is_refused() {
    let mock = Mock::devnet(SNAPSHOT, EVENTS_UNTIL, Fault::None);
    mock.empty_pages.store(1_000_000, Relaxed);
    let refused = tokio::time::timeout(PATIENCE, connect(&mock, &[], |_| {})).await;
    let refused = refused.expect("asked for ever").err();
    assert!(
        matches!(refused, Some(IndexerError::Protocol(_))),
        "{refused:?}"
    );
    assert_eq!(mock.empty_pages.load(Relaxed), 999_999);
}

/// Spec: `IndexerSource`'s own rule, which no document sets (`indexer/source/follow.rs`: a reload asked for less than
/// 30 s after the one before was swapped in waits as if that one had failed): a block that cannot be applied and a
/// snapshot that is never past it load the snapshot after waits of `reconnect`, twice that, four times, and so on, a
/// `reconnect` of zero taken as 10 ms (`IndexerOptions::reconnect`); once the block can be applied, the source follows
#[tokio::test]
async fn a_snapshot_that_does_not_end_the_failure_is_loaded_after_growing_waits() {
    let bad = numbers()[EVENTS_UNTIL];
    let least = Duration::from_millis(10);
    // As many reloads as make the last wait plain beside what a reload itself takes.
    for (reconnect, first, waits) in [(RECONNECT, RECONNECT, 5), (Duration::ZERO, least, 8)] {
        let mock = Mock::devnet(SNAPSHOT, EVENTS_UNTIL, Fault::None);
        *mock.tokens.lock().unwrap() = [(bad, json!([token(99, None, None)]))].into();
        let source = connect(&mock, &[], |o| o.reconnect = reconnect)
            .await
            .unwrap();
        arrived(&mock, waits + 2).await;
        // The connect's, the first reload's at once, then one after each wait.
        let at = mock.snapshot_arrivals.lock().unwrap().clone();
        for (i, pair) in at[1..waits + 2].windows(2).enumerate() {
            let wait = first * 2u32.pow(u32::try_from(i).unwrap());
            assert!(pair[1] - pair[0] >= wait, "{i}: {:?}", pair[1] - pair[0]);
        }
        mock.tokens.lock().unwrap().clear();
        story(&source, &mock).await;
        source.shutdown().await;
    }
}

/// Waits until the mock has had `requests` for its snapshot.
async fn arrived(mock: &Mock, requests: usize) {
    let deadline = Instant::now() + PATIENCE;
    while mock.snapshot_arrivals.lock().unwrap().len() < requests {
        assert!(Instant::now() < deadline, "not {requests} snapshots");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// Waits until a dropped source's follower has ended: it holds the last sender of the source's events.
async fn ended(mut events: Receiver<SourceEvent>) {
    let last = async { while !matches!(events.recv().await, Err(RecvError::Closed)) {} };
    let ended = tokio::time::timeout(PATIENCE, last).await;
    ended.expect("the follower goes on without its source");
}

/// Spec: `IndexerSource`'s own rule, which no document sets (`indexer/source/follow.rs`, "Ends"): a source dropped
/// without a shutdown, while it follows the stream or while it loads the snapshot again, opens no further stream, with
/// any `reconnect`
#[tokio::test]
async fn a_dropped_source_opens_no_further_stream() {
    for reconnect in [RECONNECT, Duration::ZERO] {
        let mock = Mock::devnet(SNAPSHOT, EVENTS_UNTIL, Fault::None);
        let source = connect(&mock, &[], |o| o.reconnect = reconnect)
            .await
            .unwrap();
        story(&source, &mock).await;
        let events = source.subscribe();
        drop(source);
        ended(events).await;
        assert_eq!(mock.streams.load(Relaxed), 1, "{reconnect:?}");

        let mock = Mock::devnet(SNAPSHOT, EVENTS_UNTIL, Fault::None);
        let source = connect(&mock, &[], |o| o.reconnect = reconnect)
            .await
            .unwrap();
        story(&source, &mock).await;
        let gate = Arc::new(Notify::new());
        *mock.held.lock().unwrap() = Some(gate.clone());
        mock.closing.send_replace(Some(4410));
        // The reload's snapshot is asked for, and answered only once the source is gone.
        arrived(&mock, 2).await;
        let events = source.subscribe();
        drop(source);
        gate.notify_one();
        ended(events).await;
        let served = mock.snapshots.load(Relaxed);
        assert_eq!((mock.streams.load(Relaxed), served), (1, 2));
    }
}
