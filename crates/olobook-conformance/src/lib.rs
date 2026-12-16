//! The frozen conformance data of `testdata/` (testdata/README.md), loaded for this crate's tests: the event streams,
//! the oracle's book hash after each of their blocks, the devnet's chain words and its reorg.
//!
//! The data is read as frozen; nothing here fetches, and nothing compares: the tests do.

use alloy_primitives::{Address, B256, U256, hex};
use flate2::read::GzDecoder;
use olobook_core::protocol::events::RawLog;
use olobook_core::protocol::topics;
use olobook_core::state::types::Cursor;
use olobook_core::state::{DeploymentConfig, DeploymentState};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::str::FromStr;

/// A loading error: what failed and where.
pub type Error = String;

/// `testdata/` of the repository.
pub fn testdata() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata")
}

/// A frozen file that cannot be read: its path and the error. The test fails rather than passing without it.
pub fn unreadable(path: &Path, error: &std::io::Error) -> Error {
    format!("{}: {error}", path.display())
}

/// A frozen file's text: `<path>`, or `<path>.gz` (testdata/README.md).
pub fn read_text(path: &Path) -> Result<String, Error> {
    if path.exists() {
        return std::fs::read_to_string(path).map_err(|e| unreadable(path, &e));
    }
    let mut gz = path.as_os_str().to_owned();
    gz.push(".gz");
    let gz = PathBuf::from(gz);
    // Neither file there names the plain path; a `.gz` that is there but cannot be opened names itself.
    let file = std::fs::File::open(&gz).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            unreadable(path, &e)
        } else {
            unreadable(&gz, &e)
        }
    })?;
    let mut text = String::new();
    GzDecoder::new(file)
        .read_to_string(&mut text)
        .map_err(|e| format!("{}: {e}", gz.display()))?;
    Ok(text)
}

/// A stream's `meta.json` (testdata/README.md).
#[derive(Clone, Debug)]
pub struct Meta {
    /// Its name.
    pub name: String,
    /// The chain.
    pub chain_id: u64,
    /// The book.
    pub book: Address,
    /// The book's deployer: its first owner (EVENTS.md 4.16).
    pub deployer: Address,
    /// The periphery sources, as configured (EVENTS.md 2).
    pub config: DeploymentConfig,
    /// The Uncross contract the stream was fetched with, by an earlier periphery build: Uncross is not a source
    /// (EVENTS.md 2, 3.3), and its logs are left out of the stream.
    pub uncross: Option<Address>,
    /// The FlipStrategyFactory the stream was fetched with when it is that earlier build's, older than the pair model's
    /// and one that MUST NOT be configured (CONFIG.md 5; EVENTS.md 3.5): `config` has no flip factory, and its logs and
    /// its strategies' are left out of the stream.
    pub earlier_flip_factory: Option<Address>,
    /// The stream's first block.
    pub from_block: u64,
    /// Its last block.
    pub to_block: u64,
}

/// One block of a stream.
#[derive(Clone, Debug)]
pub struct Block {
    /// Its number.
    pub number: u64,
    /// Its hash.
    pub hash: B256,
    /// Its parent's hash.
    pub parent_hash: B256,
    /// Its time, unix seconds.
    pub time: u64,
    /// Its fetched logs, in log index order.
    pub logs: Vec<RawLog>,
    /// The senders of the transactions the epilogue needs (EVENTS.md 7.1).
    pub senders: BTreeMap<B256, Address>,
}

/// One line of `ts-book-hashes.jsonl`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OracleHash {
    /// The block.
    pub block: u64,
    /// Its hash.
    pub hash: B256,
    /// The oracle's book hash after it.
    pub book_hash: U256,
}

fn field<'a>(value: &'a Value, name: &str) -> Result<&'a Value, Error> {
    value.get(name).ok_or_else(|| format!("no field {name}"))
}

fn text<'a>(value: &'a Value, name: &str) -> Result<&'a str, Error> {
    field(value, name)?
        .as_str()
        .ok_or_else(|| format!("{name} is not a string"))
}

fn number(value: &Value, name: &str) -> Result<u64, Error> {
    field(value, name)?
        .as_u64()
        .ok_or_else(|| format!("{name} is not an integer"))
}

fn parse<T: FromStr>(text: &str, what: &str) -> Result<T, Error> {
    T::from_str(text).map_err(|_| format!("{what}: cannot parse {text}"))
}

/// A stream's directory.
pub fn stream_dir(name: &str) -> PathBuf {
    testdata().join("streams").join(name)
}

/// A stream's `meta.json`. A stream whose sources name an Uncross contract was fetched from an earlier periphery build,
/// the one that had Uncross, whose FlipStrategyFactory is older than the pair model's; every other stream was fetched
/// with a FlipStrategyFactory of the pair model, whose strategies have the ABI and events of v1-periphery's
/// (EVENTS.md 3.4, 3.5; testdata/README.md).
pub fn meta(name: &str) -> Result<Meta, Error> {
    let value: Value = serde_json::from_str(&read_text(&stream_dir(name).join("meta.json"))?)
        .map_err(|e| format!("{name}/meta.json: {e}"))?;
    let sources = field(&value, "sources")?;
    let book = field(sources, "book")?;
    let source = |name: &str| -> Result<Option<Address>, Error> {
        match sources.get(name) {
            Some(source) => Ok(Some(parse(text(source, "address")?, name)?)),
            None => Ok(None),
        }
    };
    let chain_id = number(&value, "chainId")?;
    let book: Address = parse(text(book, "address")?, "book")?;
    let flip_factory = source("flipFactory")?;
    let uncross = source("uncross")?;
    let earlier = uncross.is_some();
    let config = DeploymentConfig {
        chain_id,
        book,
        router: source("router")?,
        broker_factory: source("brokerFactory")?,
        flip_factory: flip_factory.filter(|_| !earlier),
    };
    Ok(Meta {
        name: name.to_owned(),
        chain_id,
        book,
        config,
        uncross,
        earlier_flip_factory: flip_factory.filter(|_| earlier),
        deployer: parse(text(&value, "deployer")?, "deployer")?,
        from_block: number(&value, "fromBlock")?,
        to_block: number(&value, "toBlock")?,
    })
}

fn log(value: &Value) -> Result<RawLog, Error> {
    let topics = field(value, "topics")?
        .as_array()
        .ok_or("topics is not a list")?
        .iter()
        .map(|topic| parse::<B256>(topic.as_str().unwrap_or_default(), "topic"))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(RawLog {
        address: parse(text(value, "address")?, "address")?,
        topics,
        data: hex::decode(text(value, "data")?).map_err(|e| format!("data: {e}"))?,
        log_index: u32::try_from(number(value, "logIndex")?).map_err(|e| e.to_string())?,
        tx_hash: parse(text(value, "txHash")?, "txHash")?,
        tx_index: u32::try_from(number(value, "txIndex")?).map_err(|e| e.to_string())?,
    })
}

fn block(value: &Value) -> Result<Block, Error> {
    let logs = field(value, "logs")?
        .as_array()
        .ok_or("logs is not a list")?
        .iter()
        .map(log)
        .collect::<Result<Vec<_>, _>>()?;
    let mut senders = BTreeMap::new();
    for (tx, from) in field(value, "senders")?
        .as_object()
        .ok_or("senders is not an object")?
    {
        senders.insert(
            parse(tx, "sender's tx")?,
            parse(from.as_str().unwrap_or_default(), "sender")?,
        );
    }
    Ok(Block {
        number: number(value, "number")?,
        hash: parse(text(value, "hash")?, "hash")?,
        parent_hash: parse(text(value, "parentHash")?, "parentHash")?,
        time: number(value, "time")?,
        logs,
        senders,
    })
}

fn lines(path: &Path) -> Result<Vec<Value>, Error> {
    read_text(path)?
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).map_err(|e| format!("{}: {e}", path.display())))
        .collect()
}

/// A stream's blocks file (`blocks.jsonl`, `orphan.jsonl`), as EVENTS.md 2's filters fetch it: a stream fetched with
/// the Uncross contract's logs loses them, Uncross not being a source (EVENTS.md 2, 3.3), and one fetched with an
/// earlier build's FlipStrategyFactory loses the logs of that factory and of every strategy it made, the factory not
/// being configured (CONFIG.md 5; EVENTS.md 2: F6 and F7).
pub fn blocks(name: &str, file: &str) -> Result<Vec<Block>, Error> {
    let meta = meta(name)?;
    let read = |file: &str| -> Result<Vec<Block>, Error> {
        lines(&stream_dir(name).join(file))?
            .iter()
            .map(block)
            .collect()
    };
    let mut blocks = read(file)?;
    let mut unfetched: BTreeSet<Address> = meta.uncross.into_iter().collect();
    if let Some(factory) = meta.earlier_flip_factory {
        unfetched.insert(factory);
        // A strategy is made once: the canonical blocks name every one an orphan's logs could come from.
        let canonical = if file == "blocks.jsonl" {
            blocks.clone()
        } else {
            read("blocks.jsonl")?
        };
        for log in canonical
            .iter()
            .chain(&blocks)
            .flat_map(|block| &block.logs)
        {
            if log.address == factory
                && log.topics.first() == Some(&topics::STRATEGY_CREATED)
                && let Some(strategy) = log.topics.get(3)
            {
                unfetched.insert(Address::from_slice(&strategy[12..]));
            }
        }
    }
    for block in &mut blocks {
        block.logs.retain(|log| !unfetched.contains(&log.address));
    }
    Ok(blocks)
}

/// A stream's oracle hashes file (`ts-book-hashes.jsonl`, `ts-book-hashes-orphan.jsonl`).
pub fn oracle_hashes(name: &str, file: &str) -> Result<Vec<OracleHash>, Error> {
    lines(&stream_dir(name).join(file))?
        .iter()
        .map(|value| {
            Ok(OracleHash {
                block: number(value, "block")?,
                hash: parse(text(value, "hash")?, "hash")?,
                book_hash: parse(text(value, "bookHash")?, "bookHash")?,
            })
        })
        .collect()
}

/// The state of a stream's book before its first block: its constructor's settings (EVENTS.md 4.16), the cursor
/// the block before (SYNC.md 7.1).
pub fn initial_state(meta: &Meta) -> DeploymentState {
    let cursor = Cursor {
        block: meta.from_block.saturating_sub(1),
        hash: B256::ZERO,
        time: 0,
        finalized_block: meta.from_block.saturating_sub(1),
        finalized_hash: B256::ZERO,
    };
    DeploymentState::new(meta.config, meta.deployer, cursor)
}

/// A block's logs of the book only.
pub fn book_logs(meta: &Meta, block: &Block) -> Vec<RawLog> {
    block
        .logs
        .iter()
        .filter(|log| log.address == meta.book)
        .cloned()
        .collect()
}
