//! A stream's `flip_pair_events` rows held to its logs (EVENTS.md 5.6; SCHEMA.md 4.9): each `PairSet` and
//! `PairCancelled` of a registered strategy writes one row at its log, the pair and its word as the log gives them,
//! its kind from the strategy's own logs before it (a pair id not live: hosted; a newer version than the live pair's:
//! moved; else updated; a `PairCancelled`: cancelled), and, where no Ops log of the clone comes before it in its
//! transaction, its legs' amounts from the book's logs of that transaction: after a `PairSet`, the last `Placed` or
//! `Modified` of the clone's leg (0 for a hosted pair's leg with none); for a `PairCancelled`, the clone's `Cancelled`
//! of the leg (0 with none). The words are read as EVENTS.md 3.1.1 and 3.5 lay them out, not by the core's decoders.

use alloy_primitives::{Address, B256, U256, b256};
use olobook_conformance::{blocks, initial_state, meta};
use olobook_core::protocol::events::RawLog;
use olobook_core::state::BlockInput;
use olobook_core::state::rows::{FlipPairEventRow, PairEventKind};
use std::collections::BTreeMap;

/// `PairSet(uint32 indexed pairId, uint256 pair)`.
const PAIR_SET: B256 = b256!("0x809a2afd0dd16c83fed1408d710e835175f9ce9df58e16776bce74b78bc171b2");
/// `PairCancelled(uint32 indexed pairId, uint256 pair)`.
const PAIR_CANCELLED: B256 =
    b256!("0xde1e1325b6b53d85fff35c805511080fbe803a603595f834cf4cf945bf8a9bfe");
/// `Placed(address indexed maker, uint256 packed)`.
const PLACED: B256 = b256!("0x7f83844ee16ab57c95950569409b49b833951c60a7115c84e39987ff2e753728");
/// `Modified(address indexed maker, uint256 packed)`.
const MODIFIED: B256 = b256!("0x432339483776f6e7267e74f376bd6eaf0155e0b9c400b17b8e1d6fbeac911f11");
/// `Cancelled(address indexed maker, uint256 packed)`.
const CANCELLED: B256 = b256!("0x36ea5cd5608625e789af0282eecdb4eae1cb7c1cf6d0ec3f9a84f35be850260b");
/// `Ops(address indexed maker, bytes stream)`.
const OPS: B256 = b256!("0x86f39e3ee163e612125dabc54fde9c7173712b1f2d6729c0aee67d15908ce802");

/// Bits `from` to `from + bits − 1` of `word`.
fn field(word: U256, from: usize, bits: usize) -> u64 {
    ((word >> from) & ((U256::from(1u8) << bits) - U256::from(1u8))).to::<u64>()
}

fn word(log: &RawLog) -> U256 {
    U256::from_be_slice(&log.data[..32])
}

fn maker(log: &RawLog) -> Address {
    Address::from_slice(&log.topics[1][12..])
}

/// A pair word (EVENTS.md 3.5): `(market, version, bid pos, ask pos, bid tick, ask tick)`.
type PairWord = (u64, u64, u64, u64, u64, u64);

fn pair_word(log: &RawLog) -> PairWord {
    let w = word(log);
    (
        field(w, 176, 32),
        field(w, 208, 16),
        field(w, 0, 32),
        field(w, 32, 32),
        field(w, 64, 26),
        field(w, 90, 26),
    )
}

/// A maker word's `(market, version, pos, a bid, tick)` and its amount (EVENTS.md 3.1.1).
fn order(log: &RawLog) -> ((u64, u64, u64, bool, u64), U256) {
    let w = word(log);
    let at = (
        field(w, 192, 32),
        field(w, 176, 16),
        field(w, 144, 32),
        field(w, 26, 1) == 1,
        field(w, 0, 26),
    );
    (at, (w >> 32) & ((U256::from(1u8) << 112) - U256::from(1u8)))
}

/// The amount the book logs of `tx` before `pair` give the leg on `is_bid`'s side, or none where they do not say.
fn leg_amount(
    tx: &[&RawLog],
    (pair, kind, clone): (&RawLog, PairEventKind, Address),
    is_bid: bool,
) -> Option<U256> {
    let before: Vec<&RawLog> = tx
        .iter()
        .copied()
        .filter(|log| log.log_index < pair.log_index)
        .collect();
    let ops = |log: &RawLog| log.topics.first() == Some(&OPS) && maker(log) == clone;
    if before.iter().any(|log| ops(log)) {
        return None;
    }
    let (market, version, bid_pos, ask_pos, bid_tick, ask_tick) = pair_word(pair);
    let leg = if is_bid {
        (market, version, bid_pos, true, bid_tick)
    } else {
        (market, version, ask_pos, false, ask_tick)
    };
    let topics: &[B256] = if kind == PairEventKind::Cancelled {
        &[CANCELLED]
    } else {
        &[PLACED, MODIFIED]
    };
    let last = (before.iter().rev())
        .filter(|log| log.topics.first().is_some_and(|t| topics.contains(t)) && maker(log) == clone)
        .map(|log| order(log))
        .find(|(at, _)| *at == leg);
    match (last, kind) {
        (Some((_, amount)), _) => Some(amount),
        (None, PairEventKind::Hosted | PairEventKind::Cancelled) => Some(U256::ZERO),
        (None, PairEventKind::Updated | PairEventKind::Moved) => None,
    }
}

/// Replays a stream and holds each block's `flip_pair_events` rows to its logs; returns the rows of each kind,
/// hosted, updated, moved and cancelled, and the number of legs whose amount the logs gave.
pub(crate) fn pair_events(name: &str) -> ([usize; 4], usize) {
    let meta = meta(name).unwrap();
    let mut state = initial_state(&meta);
    // The strategies' live pairs, by the logs: each one's version.
    let mut live: BTreeMap<(Address, u32), u64> = BTreeMap::new();
    let (mut counts, mut legs) = ([0usize; 4], 0usize);
    for block in blocks(name, "blocks.jsonl").unwrap() {
        let input = BlockInput {
            number: block.number,
            hash: block.hash,
            time: block.time,
            logs: &block.logs,
            senders: &block.senders,
        };
        let out = state
            .apply_block(&input)
            .unwrap_or_else(|error| panic!("{name}: block {}: {error}", block.number));
        let mut rows = out.rows.flip_pair_events.iter();
        for log in &block.logs {
            let topic = log.topics.first();
            if !(topic == Some(&PAIR_SET) || topic == Some(&PAIR_CANCELLED)) {
                continue;
            }
            let Some(strategy) = state.book().strategy(log.address) else {
                continue;
            };
            let id = u32::from_be_bytes(log.topics[1][28..].try_into().unwrap());
            let key = (log.address, id);
            let p = pair_word(log);
            let kind = if topic == Some(&PAIR_CANCELLED) {
                live.remove(&key);
                PairEventKind::Cancelled
            } else {
                let kind = match live.get(&key) {
                    None => PairEventKind::Hosted,
                    Some(version) if p.1 > *version => PairEventKind::Moved,
                    Some(_) => PairEventKind::Updated,
                };
                live.insert(key, p.1);
                kind
            };
            let at = format!("{name}: block {}, log {}", block.number, log.log_index);
            let row: &FlipPairEventRow = rows.next().unwrap_or_else(|| panic!("{at}: a row"));
            assert_eq!(
                (row.block_number, row.log_index, row.tx_hash, row.block_time),
                (block.number, log.log_index, log.tx_hash, block.time),
                "{at}"
            );
            assert_eq!(
                (row.strategy, row.clone, row.owner, row.pair_id, row.kind),
                (log.address, strategy.broker, strategy.owner, id, kind),
                "{at}"
            );
            let logged = (
                u64::from(row.market_id.0),
                u64::from(row.version.0),
                u64::from(row.bid_pos.0),
                u64::from(row.ask_pos.0),
                u64::from(row.bid_tick.0),
                u64::from(row.ask_tick.0),
            );
            assert_eq!(logged, p, "{at}");
            let tx: Vec<&RawLog> = (block.logs.iter())
                .filter(|other| other.tx_hash == log.tx_hash)
                .collect();
            let of = (log, kind, strategy.broker);
            for (is_bid, amount) in [(true, row.bid_amount), (false, row.ask_amount)] {
                if let Some(expected) = leg_amount(&tx, of, is_bid) {
                    assert_eq!(amount, expected, "{at}: the leg of a bid {is_bid}");
                    legs += 1;
                }
            }
            counts[match kind {
                PairEventKind::Hosted => 0,
                PairEventKind::Updated => 1,
                PairEventKind::Moved => 2,
                PairEventKind::Cancelled => 3,
            }] += 1;
        }
        assert_eq!(rows.next(), None, "{name}: block {}", block.number);
    }
    (counts, legs)
}
