//! The indexing service's messages as the SDK reads them (IS API 1.3 Meta, 2.1 info, 4.1 the snapshot's headers, 4.2
//! an events page, 4.3 the stream's messages and BlockMessage): every field read and checked, the logs as the core's
//! `RawLog`s.

use alloy_primitives::{Address, B256, U256, hex};
use olobook_core::protocol::events::RawLog;
use serde_json::Value;
use std::collections::BTreeMap;

use crate::wire::{self, WireError};

/// `meta` (IS API 1.3), the fields a client follows by.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Meta {
    /// The chain.
    pub chain_id: u64,
    /// The deployment's generation.
    pub generation: u64,
    /// The block every value is read at.
    pub synced_block: u64,
    /// Its hash.
    pub synced_hash: B256,
    /// The finalized block.
    pub finalized_block: u64,
    /// The latest agreed head the writer saw (or, from a follower, the latest its writer told it).
    pub chain_head: u64,
    /// The deployment's status.
    pub status: ServiceStatus,
}

impl Meta {
    /// `meta` of a response.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        Ok(Self {
            chain_id: wire::number(v, "chainId")?,
            generation: wire::number(v, "generation")?,
            synced_block: wire::number(v, "syncedBlock")?,
            synced_hash: wire::hash(v, "syncedHash")?,
            finalized_block: wire::number(v, "finalizedBlock")?,
            chain_head: wire::number(v, "chainHead")?,
            status: ServiceStatus::read(wire::text(v, "status")?),
        })
    }
}

/// A deployment's status as the service tells it (IS API 1.3 `status`, 4.3 a heartbeat's; SCHEMA.md 1.3): read as
/// given, never inferred. A paused deployment's stream sends heartbeats only (SYNC.md 6.4), each with this status.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServiceStatus {
    /// `backfill`: catching up with the chain, not yet live in this life.
    Backfill,
    /// `live`.
    Live,
    /// `paused`: the writer applies nothing until an operator or the RPC lifts the pause (SYNC.md 6.4).
    Paused,
    /// `resyncing`: the deployment's rows are being rebuilt (SYNC.md 7.4).
    Resyncing,
    /// A value this version does not know, as sent (IS API 1.8: unknown fields and values are skipped, never refused).
    Other(String),
}

impl ServiceStatus {
    /// The status a `status` field names.
    pub fn read(text: &str) -> Self {
        match text {
            "backfill" => Self::Backfill,
            "live" => Self::Live,
            "paused" => Self::Paused,
            "resyncing" => Self::Resyncing,
            other => Self::Other(other.to_owned()),
        }
    }
}

/// A deployment of `/v1/info` (IS API 2.1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChainInfo {
    /// The chain.
    pub chain_id: u64,
    /// The book.
    pub book: Address,
    /// Its path (IS API 1.7).
    pub path: String,
    /// The periphery sources.
    pub router: Option<Address>,
    /// The broker factory.
    pub broker_factory: Option<Address>,
    /// The flip strategy factory.
    pub flip_factory: Option<Address>,
    /// Its status.
    pub status: ServiceStatus,
    /// The block its book starts at (IS API 2.1 `startBlock`).
    pub start_block: u64,
    /// The block the service has synced.
    pub synced_block: u64,
    /// The finalized block.
    pub finalized_block: u64,
}

/// `/v1/info` (IS API 2.1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Info {
    /// This document's version: 1.
    pub protocol_version: u64,
    /// The reducer's version.
    pub reducer_version: u64,
    /// The snapshot format.
    pub snapshot_format: u64,
    /// The deployments.
    pub chains: Vec<ChainInfo>,
}

impl Info {
    /// The body of `/v1/info`.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        let service = wire::field(v, "service")?;
        let chains = wire::list(v, "chains")?
            .iter()
            .map(|c| {
                let sources = wire::field(c, "sources")?;
                Ok(ChainInfo {
                    chain_id: wire::number(c, "chainId")?,
                    book: wire::address(c, "book")?,
                    path: wire::text(c, "path")?.to_owned(),
                    router: wire::address_or_null(sources, "router")?,
                    broker_factory: wire::address_or_null(sources, "brokerFactory")?,
                    flip_factory: wire::address_or_null(sources, "flipFactory")?,
                    status: ServiceStatus::read(wire::text(c, "status")?),
                    start_block: wire::number(c, "startBlock")?,
                    synced_block: wire::number(c, "syncedBlock")?,
                    finalized_block: wire::number(c, "finalizedBlock")?,
                })
            })
            .collect::<Result<_, WireError>>()?;
        Ok(Self {
            protocol_version: wire::number(service, "protocolVersion")?,
            reducer_version: wire::number(service, "reducerVersion")?,
            snapshot_format: wire::number(service, "snapshotFormat")?,
            chains,
        })
    }
}

/// A token whose record a block changed: one it registers, or one whose metadata became known since (IS API 4.3,
/// SYNC.md 5.3). It is taken by its id, whichever block registered it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TokenMessage {
    /// Its registry id.
    pub token_id: u32,
    /// Its address.
    pub address: Address,
    /// Its symbol; none while it is not read, or when the token gives none that decodes.
    pub symbol: Option<String>,
    /// Its name, as its symbol.
    pub name: Option<String>,
    /// Its decimals, as its symbol.
    pub decimals: Option<u8>,
    /// The block the metadata was read at; none while it is not read, and the token is sent again once it is.
    pub metadata_block: Option<u64>,
}

/// A `BlockMessage` (IS API 4.3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockMessage {
    /// The block.
    pub number: u64,
    /// Its hash.
    pub hash: B256,
    /// Its time.
    pub time: u64,
    /// Its parent's hash, null when the writer did not read the header.
    pub parent_hash: Option<B256>,
    /// Whether it was final when published.
    pub finalized: bool,
    /// Its fetched logs, in position order.
    pub logs: Vec<RawLog>,
    /// The transaction senders the writer read.
    pub senders: BTreeMap<B256, Address>,
    /// The tokens whose record it changed: those it registers, and those whose metadata became known since.
    pub tokens: Vec<TokenMessage>,
    /// The book hash after it.
    pub book_hash: U256,
    /// The full hash after it.
    pub full_hash: U256,
}

fn log(v: &Value) -> Result<RawLog, WireError> {
    let topics = wire::list(v, "topics")?
        .iter()
        .map(|t| {
            t.as_str()
                .and_then(wire::parse_hash)
                .ok_or_else(|| WireError {
                    field: "topics".into(),
                    problem: "not a hash",
                })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let data = hex::decode(wire::text(v, "data")?).map_err(|_| WireError {
        field: "data".into(),
        problem: "not hex",
    })?;
    let index = |name: &str| -> Result<u32, WireError> {
        u32::try_from(wire::number(v, name)?).map_err(|_| WireError {
            field: name.to_owned(),
            problem: "past u32",
        })
    };
    Ok(RawLog {
        address: wire::address(v, "address")?,
        topics,
        data,
        log_index: index("logIndex")?,
        tx_hash: wire::hash(v, "txHash")?,
        tx_index: index("txIndex")?,
    })
}

fn token(v: &Value) -> Result<TokenMessage, WireError> {
    let decimals = wire::number_or_null(v, "decimals")?
        .map(|d| {
            u8::try_from(d).map_err(|_| WireError {
                field: "decimals".into(),
                problem: "past u8",
            })
        })
        .transpose()?;
    Ok(TokenMessage {
        token_id: u32::try_from(wire::number(v, "tokenId")?).map_err(|_| WireError {
            field: "tokenId".into(),
            problem: "past u32",
        })?,
        address: wire::address(v, "address")?,
        symbol: wire::text_or_null(v, "symbol")?,
        name: wire::text_or_null(v, "name")?,
        decimals,
        metadata_block: wire::number_or_null(v, "metadataBlock")?,
    })
}

impl BlockMessage {
    /// A `BlockMessage` object.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        let mut senders = BTreeMap::new();
        let map = wire::field(v, "senders")?
            .as_object()
            .ok_or_else(|| WireError {
                field: "senders".into(),
                problem: "not an object",
            })?;
        for (tx, from) in map {
            let tx = wire::parse_hash(tx).ok_or_else(|| WireError {
                field: "senders".into(),
                problem: "not a tx hash",
            })?;
            let from = from
                .as_str()
                .and_then(wire::parse_address)
                .ok_or_else(|| WireError {
                    field: "senders".into(),
                    problem: "not an address",
                })?;
            senders.insert(tx, from);
        }
        Ok(Self {
            number: wire::number(v, "number")?,
            hash: wire::hash(v, "hash")?,
            time: wire::number(v, "time")?,
            parent_hash: wire::hash_or_null(v, "parentHash")?,
            finalized: wire::flag(v, "finalized")?,
            logs: wire::list(v, "logs")?
                .iter()
                .map(log)
                .collect::<Result<_, _>>()?,
            senders,
            tokens: wire::list(v, "tokens")?
                .iter()
                .map(token)
                .collect::<Result<_, _>>()?,
            book_hash: wire::word(v, "bookHash")?,
            full_hash: wire::word(v, "fullHash")?,
        })
    }
}

/// A message of the stream (IS API 4.3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StreamMessage {
    /// The first frame of a stream started without `after`.
    Hello {
        /// The generation.
        generation: u64,
    },
    /// An applied block.
    Block(Box<BlockMessage>),
    /// Undo every block above `to_block`.
    Rollback {
        /// The block to roll back to.
        to_block: u64,
        /// Its hash.
        to_hash: B256,
    },
    /// The finalized block moved.
    Finalized {
        /// The block.
        block: u64,
        /// Its hash.
        hash: B256,
    },
    /// Nothing else for 10 s: the chain's head, the block the service has synced and its status (IS API 4.3).
    Heartbeat {
        /// The chain's head as the service sees it.
        chain_head: u64,
        /// The service's synced block.
        synced_block: u64,
        /// The deployment's status.
        status: ServiceStatus,
    },
    /// A type this version does not know, skipped (IS API 1.8: unknown fields and values are skipped).
    Unknown,
}

impl StreamMessage {
    /// A text frame's message.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        Ok(match wire::text(v, "type")? {
            "hello" => Self::Hello {
                generation: wire::number(v, "generation")?,
            },
            "block" => Self::Block(Box::new(BlockMessage::read(v)?)),
            "rollback" => Self::Rollback {
                to_block: wire::number(v, "toBlock")?,
                to_hash: wire::hash(v, "toHash")?,
            },
            "finalized" => Self::Finalized {
                block: wire::number(v, "block")?,
                hash: wire::hash(v, "hash")?,
            },
            "heartbeat" => Self::Heartbeat {
                chain_head: wire::number(v, "chainHead")?,
                synced_block: wire::number(v, "syncedBlock")?,
                status: ServiceStatus::read(wire::text(v, "status")?),
            },
            _ => Self::Unknown,
        })
    }
}

/// An events page (IS API 4.2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EventsPage {
    /// The response's meta.
    pub meta: Meta,
    /// The blocks, in order.
    pub blocks: Vec<BlockMessage>,
    /// The last block's number when more follow.
    pub next: Option<u64>,
}

impl EventsPage {
    /// The body of `/events`.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        Ok(Self {
            meta: Meta::read(wire::field(v, "meta")?)?,
            blocks: wire::list(v, "blocks")?
                .iter()
                .map(BlockMessage::read)
                .collect::<Result<_, _>>()?,
            next: wire::number_or_null(v, "next")?,
        })
    }
}

/// The snapshot (IS API 4.1): its headers and its uncompressed file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SnapshotFile {
    /// `x-olobook-generation`.
    pub generation: u64,
    /// `x-olobook-block`.
    pub block: u64,
    /// `x-olobook-block-hash`.
    pub hash: B256,
    /// `x-olobook-book-hash`.
    pub book_hash: U256,
    /// `x-olobook-full-hash`.
    pub full_hash: U256,
    /// `x-olobook-format`.
    pub format: u64,
    /// `x-olobook-reducer`.
    pub reducer: u64,
    /// The file, uncompressed (STATE.md 8.4).
    pub bytes: Vec<u8>,
}

#[cfg(test)]
mod tests;
