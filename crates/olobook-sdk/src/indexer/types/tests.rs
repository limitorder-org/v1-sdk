//! The service's messages read as IS API 2.1 and 4.3 show them.

use serde_json::json;

use super::*;

/// Spec: IS API 2.1 (`/v1/info`: a deployment's `startBlock`, `syncedBlock` and `finalizedBlock`, and its `status`, one
/// of 1.3's, in the shape of the document's example)
#[test]
fn a_deployments_blocks_are_read_from_info() {
    let body = json!({
        "meta": null,
        "service": { "version": "0.1.0", "protocolVersion": 1, "reducerVersion": 7, "rebuildEpoch": 1, "snapshotFormat": 1, "role": "writer" },
        "chains": [{
            "chainId": 56, "book": "0xab00000000000000000000000000000000000000", "path": "56",
            "sources": { "router": null, "brokerFactory": null, "flipFactory": null },
            "startBlock": 1000000,
            "status": "live", "syncedBlock": 2000000, "finalizedBlock": 1999998, "chainHead": 2000001,
            "pausedReason": null, "progress": null, "command": null, "providers": [], "rpcThreshold": 2
        }]
    });
    let info = Info::read(&body).unwrap();
    let chain = &info.chains[0];
    assert_eq!(
        (chain.start_block, chain.synced_block, chain.finalized_block),
        (1_000_000, 2_000_000, 1_999_998)
    );
    assert_eq!(chain.status, ServiceStatus::Live);
}

/// Spec: IS API 4.3 (a `heartbeat` carries `chainHead`, `syncedBlock` and `status`), 1.3 (`status` is `backfill`,
/// `live`, `paused` or `resyncing`); the values of the `/v1/info` test above (2,000,001 and 2,000,000, live), in the
/// frame the service writes (v1-indexing-service `src/api/stream.rs`: these four fields)
#[test]
fn a_heartbeat_carries_the_head_the_synced_block_and_the_status() {
    let beat = json!({ "type": "heartbeat", "chainHead": 2000001, "syncedBlock": 2000000, "status": "live" });
    assert_eq!(
        StreamMessage::read(&beat).unwrap(),
        StreamMessage::Heartbeat {
            chain_head: 2_000_001,
            synced_block: 2_000_000,
            status: ServiceStatus::Live,
        }
    );
}

/// Spec: IS API 1.3 (`status`: `backfill`, `live`, `paused`, `resyncing`), 1.8 (an unknown value is skipped, never
/// refused); SYNC.md 6.4 (a paused deployment's stream sends heartbeats only)
#[test]
fn every_status_is_read_as_sent() {
    let read = |status: &str| {
        let beat =
            json!({ "type": "heartbeat", "chainHead": 9, "syncedBlock": 8, "status": status });
        match StreamMessage::read(&beat).unwrap() {
            StreamMessage::Heartbeat { status, .. } => status,
            other => panic!("not a heartbeat: {other:?}"),
        }
    };
    assert_eq!(
        ["backfill", "live", "paused", "resyncing", "stopped"].map(read),
        [
            ServiceStatus::Backfill,
            ServiceStatus::Live,
            ServiceStatus::Paused,
            ServiceStatus::Resyncing,
            ServiceStatus::Other("stopped".to_owned()),
        ]
    );
}

/// Spec: IS API 1.3 (every response's `meta`: `chainHead`, the latest agreed head the writer saw, and `status`, besides
/// `syncedBlock`); a paused chain that has been live still answers reads, with `meta.status = "paused"` (1.5), in the
/// object the service writes (v1-indexing-service `src/api/meta.rs`'s `Meta`, camelCase)
#[test]
fn a_responses_meta_carries_the_head_and_the_status() {
    let meta = json!({
        "chainId": 56, "generation": 3, "book": "0xab00000000000000000000000000000000000000",
        "syncedBlock": 2000000,
        "syncedHash": "0x00000000000000000000000000000000000000000000000000000000000000aa",
        "syncedTime": 1700100000, "finalizedBlock": 1999998, "chainHead": 2000001, "status": "paused",
        "protocolVersion": 1, "reducerVersion": 2, "historyFrom": { "block": 1000000, "time": 1700000000 },
        "historyComplete": true
    });
    let meta = Meta::read(&meta).unwrap();
    assert_eq!(
        (meta.synced_block, meta.chain_head, meta.status),
        (2_000_000, 2_000_001, ServiceStatus::Paused)
    );
}

/// A token of a message, its metadata read at `block`, or not read.
fn token_of(block: serde_json::Value) -> serde_json::Value {
    json!({
        "tokenId": 6, "address": "0x1fa02b2d6a771842690194cf62d91bdd92bfe28d",
        "symbol": null, "name": null, "decimals": null, "metadataBlock": block
    })
}

/// Spec: IS API 4.3 (a token's `metadataBlock` is a number, or null while its metadata is not read), 1.8 (an unknown
/// field is skipped): each is read as it is, and a value of another kind, or none, is refused
#[test]
fn a_tokens_metadata_block_is_a_number_or_null() {
    let read = |v: &serde_json::Value| token(v).map(|t| t.metadata_block);
    assert_eq!(read(&token_of(json!(543))).unwrap(), Some(543));
    assert_eq!(read(&token_of(json!(null))).unwrap(), None);
    let mut more = token_of(json!(0));
    more["another"] = json!({ "field": true });
    assert_eq!(read(&more).unwrap(), Some(0));
    assert!(read(&token_of(json!("543"))).is_err());
    let mut none = token_of(json!(null));
    none.as_object_mut().unwrap().remove("metadataBlock");
    assert!(read(&none).is_err());
}

/// Spec: IS API 4.2 (a page is its `meta`, its `blocks` and its `next`), 1.8 (an unknown field is skipped): a page is
/// read alike without a `rollback`, with a null one and with a field no document names
#[test]
fn a_page_is_its_blocks_and_its_next() {
    let page = json!({
        "meta": {
            "chainId": 56, "book": "0xab00000000000000000000000000000000000000", "generation": 7,
            "syncedBlock": 2000000,
            "syncedHash": "0x00000000000000000000000000000000000000000000000000000000000000aa",
            "syncedTime": 1700100000, "finalizedBlock": 1999998, "chainHead": 2000001, "status": "live",
            "reducerVersion": 5
        },
        "blocks": [], "next": null
    });
    let plain = EventsPage::read(&page).unwrap();
    assert_eq!((plain.blocks.len(), plain.next), (0, None));
    for field in ["rollback", "another"] {
        let mut more = page.clone();
        more[field] = json!(null);
        assert_eq!(EventsPage::read(&more).unwrap(), plain);
    }
}
