//! The tokens a block's message names (IS API 4.3; SYNC.md 5.3, 7.5), against a mock indexing service over
//! devnet-full: the metadata a message carries is set as a change of its own block, whichever block registered the
//! token.

#![cfg(test)]

#[expect(
    dead_code,
    reason = "these tests give the mock's messages their tokens; its faults and closes are the other tests'"
)]
mod support;

use olobook_core::protocol::ids::TokenId;
use olobook_sdk::indexer::IndexerSource;
use serde_json::{Value, json};
use std::sync::atomic::Ordering::Relaxed;
use support::mock_indexer::{Fault, Mock, follow};

/// The blocks.jsonl line the snapshot is taken after, and the line `/events` serves up to (exclusive): the stream
/// starts with that one.
const SNAPSHOT: usize = 300;
const EVENTS_UNTIL: usize = 400;

/// The line whose block registers tokens 6 and 7; tokens 1 to 5 are registered before the snapshot.
const LISTING: usize = 412;

/// A token of a message, its metadata read at `block`; the mock gives it its address.
fn token(id: u32, symbol: &str, block: u64) -> Value {
    json!({
        "tokenId": id, "symbol": symbol, "name": format!("{symbol} token"), "decimals": 6, "metadataBlock": block,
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

/// Spec: IS API 4.3 (a block's `tokens`, with the metadata the writer read); SYNC 5.3 (a thick client sets them when it
/// applies the block, no hash holding them); STATE 6.1: a token whose block registered it, one a later block names
/// again, and one registered before the snapshot, so in no block of the journal, named in an `/events` page and on the
/// stream
#[tokio::test]
async fn a_message_sets_the_metadata_of_a_token_an_earlier_block_registered() {
    let blocks = olobook_conformance::blocks("devnet-full", "blocks.jsonl").unwrap();
    let number = |line: usize| blocks[line].number;
    let mock = Mock::devnet(SNAPSHOT, EVENTS_UNTIL, Fault::None);
    let (paged, streamed) = (number(SNAPSHOT + 50), number(EVENTS_UNTIL + 5));
    let (listed, later) = (number(LISTING), number(LISTING + 3));
    *mock.tokens.lock().unwrap() = [
        (paged, json!([token(1, "ONE", paged)])),
        (streamed, json!([token(2, "TWO", streamed)])),
        (
            listed,
            json!([token(6, "SIX", listed), token(7, "SEVEN", listed)]),
        ),
        (later, json!([token(6, "SIX AGAIN", later)])),
    ]
    .into();
    let source = follow(mock.clone()).await;
    let read = |symbol: &str, block| {
        let name = format!("{symbol} token");
        (Some(symbol.to_owned()), Some(name), Some(6), block)
    };
    assert_eq!(metadata(&source, 1), read("ONE", paged));
    assert_eq!(metadata(&source, 2), read("TWO", streamed));
    assert_eq!(metadata(&source, 6), read("SIX AGAIN", later));
    assert_eq!(metadata(&source, 7), read("SEVEN", listed));
    assert_eq!(metadata(&source, 3), (None, None, None, 0));
    // Each change is in the record of the block whose message carried it: a token's memory changes are kind 3.
    let changed = |block: u64| {
        let record = source.read(|s| s.undo_record(block)).unwrap().unwrap();
        record.memory.iter().filter(|c| c.kind == 3).count()
    };
    assert_eq!([paged, streamed, listed, later].map(changed), [1, 1, 2, 1]);
    assert_eq!((source.reloads(), mock.streams.load(Relaxed)), (0, 1));
    source.shutdown().await;
}
