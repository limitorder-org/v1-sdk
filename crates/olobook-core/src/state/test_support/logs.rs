//! Book logs assembled by hand for the reducer's tests, each as EVENTS.md 3.1 lays it out (topics, then the data's
//! ABI words), and a chain that applies them block by block, one transaction per list.

use alloy_primitives::{Address, B256, U256, keccak256};

use crate::protocol::batch_word::{MainWord, SubOrder};
use crate::protocol::events::RawLog;
use crate::protocol::ids::Tick;
use crate::protocol::topics as t;
use crate::state::DeploymentConfig;
use crate::state::apply::{BlockInput, BlockOutput};
use crate::state::deployment::DeploymentState;
use crate::state::error::ApplyError;
use crate::state::types::Cursor;

/// A log's topics and data, before it has a position.
pub(crate) type Ev = (Vec<B256>, Vec<u8>);

pub(crate) const T0: u64 = 1_700_000_000;

pub(crate) fn book() -> Address {
    Address::repeat_byte(0xb0)
}

pub(crate) fn deployer() -> Address {
    Address::repeat_byte(0xde)
}

/// The base and quote tokens of the test markets: base sorts below quote.
pub(crate) fn base_token() -> Address {
    Address::repeat_byte(0xa1)
}

pub(crate) fn quote_token() -> Address {
    Address::repeat_byte(0xb2)
}

pub(crate) fn alice() -> Address {
    Address::repeat_byte(0x11)
}

pub(crate) fn bob() -> Address {
    Address::repeat_byte(0x22)
}

fn topic(value: U256) -> B256 {
    B256::from(value.to_be_bytes::<32>())
}

fn address_topic(a: Address) -> B256 {
    a.into_word()
}

fn words(values: &[U256]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_be_bytes::<32>()).collect()
}

fn address_word(a: Address) -> U256 {
    U256::from_be_slice(a.as_slice())
}

/// The data of a `bytes` parameter after `head` static words: its offset, length and padded bytes (EVENTS.md 1.5).
fn with_bytes(head: &[U256], bytes: &[u8]) -> Vec<u8> {
    let offset = U256::from(32 * (head.len() + 1));
    let mut data = words(head);
    data.extend(words(&[offset, U256::from(bytes.len())]));
    data.extend_from_slice(bytes);
    data.resize(data.len().div_ceil(32) * 32, 0);
    data
}

/// C (OLO_INDEXING 1.1): base | quote << 32 | spacing << 64 | minQuote << 74 | proprietary << 170 | makerBps << 174
/// | feePpm << 188 | version << 208 | marketId << 224.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Config {
    pub(crate) base_id: u32,
    pub(crate) quote_id: u32,
    pub(crate) spacing: u32,
    pub(crate) min_quote: u64,
    pub(crate) proprietary: bool,
    pub(crate) maker_bps: u32,
    pub(crate) fee_ppm: u32,
    pub(crate) version: u16,
    pub(crate) market_id: u32,
}

impl Config {
    pub(crate) fn word(&self) -> U256 {
        U256::from(self.base_id)
            | (U256::from(self.quote_id) << 32)
            | (U256::from(self.spacing) << 64)
            | (U256::from(self.min_quote) << 74)
            | (U256::from(u8::from(self.proprietary)) << 170)
            | (U256::from(self.maker_bps) << 174)
            | (U256::from(self.fee_ppm) << 188)
            | (U256::from(self.version) << 208)
            | (U256::from(self.market_id) << 224)
    }
}

/// The maker packed word's fields (EVENTS.md 3.1.1); market 1, version 1 unless named.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Word {
    pub(crate) tick: u32,
    pub(crate) is_bid: bool,
    pub(crate) q: u8,
    pub(crate) amount: u64,
    pub(crate) pos: u32,
    pub(crate) version: u16,
    pub(crate) market: u32,
    pub(crate) old_tick: u32,
}

impl Word {
    /// An order of `amount` base wei at q 0.
    pub(crate) fn new(tick: u32, is_bid: bool, amount: u64, pos: u32) -> Self {
        Self {
            tick,
            is_bid,
            q: 0,
            amount,
            pos,
            version: 1,
            market: 1,
            old_tick: 0,
        }
    }

    /// A `Modified`'s word that keeps the order at its tick: the old tick the same.
    pub(crate) fn same_tick(self) -> Self {
        Self {
            old_tick: self.tick,
            ..self
        }
    }

    /// The word: tick | isBid << 26 | q << 27 | amount << 32 | pos << 144 | version << 176 | marketId << 192 | old
    /// tick << 224.
    pub(crate) fn word(&self) -> U256 {
        U256::from(self.tick)
            | (U256::from(u8::from(self.is_bid)) << 26)
            | (U256::from(self.q) << 27)
            | (U256::from(self.amount) << 32)
            | (U256::from(self.pos) << 144)
            | (U256::from(self.version) << 176)
            | (U256::from(self.market) << 192)
            | (U256::from(self.old_tick) << 224)
    }
}

pub(crate) fn placed(maker: Address, word: U256) -> Ev {
    (vec![t::PLACED, address_topic(maker)], words(&[word]))
}

pub(crate) fn modified(maker: Address, word: U256) -> Ev {
    (vec![t::MODIFIED, address_topic(maker)], words(&[word]))
}

pub(crate) fn cancelled(maker: Address, word: U256) -> Ev {
    (vec![t::CANCELLED, address_topic(maker)], words(&[word]))
}

pub(crate) fn claimed(maker: Address, word: U256, amount: U256) -> Ev {
    (
        vec![t::CLAIMED, address_topic(maker)],
        words(&[word, amount]),
    )
}

pub(crate) fn ops(maker: Address, stream: &[u8]) -> Ev {
    (vec![t::OPS, address_topic(maker)], with_bytes(&[], stream))
}

/// A market key: `marketId << 16 | version` (OLO_INDEXING 1.1).
pub(crate) fn market_key(market: u32, version: u16) -> U256 {
    (U256::from(market) << 16) | U256::from(version)
}

/// A `Take`'s fields (EVENTS.md 3.1).
#[derive(Clone, Debug)]
pub(crate) struct TakeEv {
    pub(crate) key: U256,
    pub(crate) taker: Address,
    pub(crate) buy: bool,
    pub(crate) count: u32,
    pub(crate) base: u64,
    pub(crate) quote: u64,
    pub(crate) fee: u64,
    pub(crate) fills: Vec<u8>,
}

impl TakeEv {
    pub(crate) fn ev(&self) -> Ev {
        self.of([self.base, self.quote, self.fee].map(U256::from))
    }

    /// The same take of a base, a quote and a fee past 64 bits.
    pub(crate) fn of(&self, [base, quote, fee]: [U256; 3]) -> Ev {
        let packed = U256::from(u8::from(self.buy)) | (U256::from(self.count) << 8);
        let topics = vec![t::TAKE, topic(self.key), address_topic(self.taker)];
        (topics, with_bytes(&[packed, base, quote, fee], &self.fills))
    }
}

/// A fills segment of pool records `(pos, q, units)` (EVENTS.md 3.1.4).
pub(crate) fn pool_fills(records: &[(u32, u8, u32)]) -> Vec<u8> {
    let body: Vec<u8> = records
        .iter()
        .flat_map(|(pos, q, units)| [&pos.to_be_bytes()[..], &[*q], &units.to_be_bytes()].concat())
        .collect();
    segment(0, &body)
}

/// A fills segment of one batch group `(maker, slot, [(index, q, units)])`.
pub(crate) fn batch_fills(maker: Address, slot: u16, records: &[(u8, u8, u32)]) -> Vec<u8> {
    let mut body = [
        maker.as_slice(),
        &slot.to_be_bytes(),
        &[u8::try_from(records.len()).unwrap()],
    ]
    .concat();
    for (index, q, units) in records {
        body.extend([*index, *q]);
        body.extend(units.to_be_bytes());
    }
    segment(1, &body)
}

fn segment(kind: u8, body: &[u8]) -> Vec<u8> {
    let len = u32::try_from(body.len()).unwrap().to_be_bytes();
    [&[kind, len[1], len[2], len[3]][..], body].concat()
}

/// The batch packed word (EVENTS.md 3.1.2): kind | acted << 8 | slot << 128 | version << 144 | marketId << 160.
pub(crate) fn batch_packed(kind: u8, acted: u8, slot: u16, version: u16, market: u32) -> U256 {
    U256::from(kind)
        | (U256::from(acted) << 8)
        | (U256::from(slot) << 128)
        | (U256::from(version) << 144)
        | (U256::from(market) << 160)
}

/// A main word: USED, and each `(index, tick, q, units, is_bid)` (OLO_INDEXING 2).
pub(crate) fn main_word(subs: &[(usize, u32, u8, u32, bool)]) -> U256 {
    let mut word = MainWord {
        used: true,
        subs: [SubOrder::default(); 4],
        sides: [false; 4],
    };
    for (i, tick, q, units, is_bid) in subs {
        word.subs[*i] = SubOrder {
            tick: Tick(*tick),
            q: *q,
            open_units: *units,
        };
        word.sides[*i] = *is_bid;
    }
    word.encode().unwrap()
}

/// A settlement word: USED, and each `(index, base units)` (OLO_INDEXING 2).
pub(crate) fn settlement_word(bases: &[(usize, u32)]) -> U256 {
    let mut word = U256::from(1u8) << 255;
    for (i, base) in bases {
        word |= U256::from(*base) << (30 * i);
    }
    word
}

pub(crate) fn batch_updated(maker: Address, packed: U256, word: U256, set: U256) -> Ev {
    (
        vec![t::BATCH_UPDATED, address_topic(maker)],
        words(&[packed, word, set]),
    )
}

pub(crate) fn market_listed(market: u32, base: Address, quote: Address, config: U256) -> Ev {
    let data = words(&[address_word(base), address_word(quote), config]);
    (vec![t::MARKET_LISTED, topic(U256::from(market))], data)
}

pub(crate) fn proprietary_market_listed(market: u32, lister: Address, policy: Address) -> Ev {
    let topics = vec![
        t::PROPRIETARY_MARKET_LISTED,
        topic(U256::from(market)),
        address_topic(lister),
    ];
    (topics, words(&[address_word(policy)]))
}

pub(crate) fn market_config_set(market: u32, version: u16, config: U256) -> Ev {
    let topics = vec![t::MARKET_CONFIG_SET, topic(U256::from(market))];
    (topics, words(&[U256::from(version), config]))
}

pub(crate) fn pool_warmed(key: U256, from: u32, n: u64) -> Ev {
    (
        vec![t::POOL_WARMED, topic(key)],
        words(&[U256::from(from), U256::from(n)]),
    )
}

pub(crate) fn deposit(user: Address, token: Address, amount: u64) -> Ev {
    let topics = vec![t::DEPOSIT, address_topic(user), address_topic(token)];
    (topics, words(&[U256::from(amount)]))
}

pub(crate) fn fees_collected(token: Address, to: Address, amount: u64) -> Ev {
    let topics = vec![t::FEES_COLLECTED, address_topic(token)];
    (topics, words(&[address_word(to), U256::from(amount)]))
}

pub(crate) fn listing_fee_set(fee: u64) -> Ev {
    (vec![t::LISTING_FEE_SET], words(&[U256::from(fee)]))
}

pub(crate) fn global_fee_floor_set(ppm: u32) -> Ev {
    (vec![t::GLOBAL_FEE_FLOOR_SET], words(&[U256::from(ppm)]))
}

pub(crate) fn global_maker_share_set(bps: u32) -> Ev {
    (vec![t::GLOBAL_MAKER_SHARE_SET], words(&[U256::from(bps)]))
}

pub(crate) fn fee_recipient_set(recipient: Address) -> Ev {
    (
        vec![t::FEE_RECIPIENT_SET],
        words(&[address_word(recipient)]),
    )
}

pub(crate) fn pair_fee_floor_set(token0: Address, token1: Address, ppm: u32) -> Ev {
    let topics = vec![
        t::PAIR_FEE_FLOOR_SET,
        address_topic(token0),
        address_topic(token1),
    ];
    (topics, words(&[U256::from(ppm)]))
}

pub(crate) fn pair_fee_floor_lifted(token0: Address, token1: Address) -> Ev {
    (
        vec![
            t::PAIR_FEE_FLOOR_LIFTED,
            address_topic(token0),
            address_topic(token1),
        ],
        Vec::new(),
    )
}

pub(crate) fn pair_maker_share_set(token0: Address, token1: Address, bps: u32) -> Ev {
    let topics = vec![
        t::PAIR_MAKER_SHARE_SET,
        address_topic(token0),
        address_topic(token1),
    ];
    (topics, words(&[U256::from(bps)]))
}

pub(crate) fn pair_maker_share_lifted(token0: Address, token1: Address) -> Ev {
    (
        vec![
            t::PAIR_MAKER_SHARE_LIFTED,
            address_topic(token0),
            address_topic(token1),
        ],
        Vec::new(),
    )
}

pub(crate) fn owner_proposed(pending: Address) -> Ev {
    (vec![t::OWNER_PROPOSED, address_topic(pending)], Vec::new())
}

pub(crate) fn owner_set(owner: Address) -> Ev {
    (vec![t::OWNER_SET, address_topic(owner)], Vec::new())
}

/// A chain of blocks from block 100, each 12 seconds after the last.
pub(crate) struct Chain {
    pub(crate) state: DeploymentState,
    pub(crate) number: u64,
    /// Seconds added to every later block's time.
    pub(crate) waited: u64,
    /// The senders the epilogue reads (EVENTS.md 7.1), by transaction.
    pub(crate) senders: std::collections::BTreeMap<B256, Address>,
    /// What each applied block produced, by number.
    pub(crate) outputs: std::collections::BTreeMap<u64, BlockOutput>,
}

impl Chain {
    /// The book before its first log, at block 99.
    pub(crate) fn new() -> Self {
        Self::with(DeploymentConfig::book_only(56, book()))
    }

    /// The deployment `config` before its book's first log, at block 99.
    pub(crate) fn with(config: DeploymentConfig) -> Self {
        let cursor = Cursor {
            block: 99,
            hash: B256::with_last_byte(99),
            time: T0,
            finalized_block: 99,
            finalized_hash: B256::with_last_byte(99),
        };
        Self {
            state: DeploymentState::new(config, deployer(), cursor),
            number: 99,
            waited: 0,
            senders: std::collections::BTreeMap::new(),
            outputs: std::collections::BTreeMap::new(),
        }
    }

    /// The next block's number and time.
    pub(crate) fn next(&self) -> (u64, u64) {
        let number = self.number + 1;
        (number, T0 + 12 * (number - 99) + self.waited)
    }

    /// The hash of transaction `index` of block `number`.
    pub(crate) fn tx(number: u64, index: usize) -> B256 {
        keccak256([number.to_be_bytes(), (index as u64).to_be_bytes()].concat())
    }

    /// Applies the next block: each list one transaction, its logs numbered in order. On an error the chain stays at
    /// its block.
    pub(crate) fn block(&mut self, txs: &[Vec<Ev>]) -> Result<BlockOutput, ApplyError> {
        let txs: Vec<Vec<(Address, Ev)>> = txs
            .iter()
            .map(|tx| tx.iter().map(|ev| (book(), ev.clone())).collect())
            .collect();
        self.block_from(&txs)
    }

    /// Applies the next block, each log with its emitter.
    pub(crate) fn block_from(
        &mut self,
        txs: &[Vec<(Address, Ev)>],
    ) -> Result<BlockOutput, ApplyError> {
        let (number, time) = self.next();
        let mut logs = Vec::new();
        for (index, tx) in txs.iter().enumerate() {
            for (address, (topics, data)) in tx {
                logs.push(RawLog {
                    address: *address,
                    topics: topics.clone(),
                    data: data.clone(),
                    log_index: u32::try_from(logs.len()).unwrap(),
                    tx_hash: Self::tx(number, index),
                    tx_index: u32::try_from(index).unwrap(),
                });
            }
        }
        let out = self.state.apply_block(&BlockInput {
            number,
            hash: B256::from(U256::from(number)),
            time,
            logs: &logs,
            senders: &self.senders,
        })?;
        self.number = number;
        self.outputs.insert(number, out.clone());
        Ok(out)
    }

    /// What block `number` produced.
    pub(crate) fn output(&self, number: u64) -> &BlockOutput {
        &self.outputs[&number]
    }

    /// Applies the next block, which must succeed.
    pub(crate) fn ok(&mut self, txs: &[Vec<Ev>]) -> BlockOutput {
        self.block(txs)
            .unwrap_or_else(|error| panic!("block {}: {error}", self.number + 1))
    }

    /// Applies the next block, which must fail with an inconsistent log, and checks it left the state exactly as it
    /// was (EVENTS.md 1.5; CONTRIBUTING.md R10). Returns the error.
    pub(crate) fn refused(&mut self, txs: &[Vec<Ev>]) -> ApplyError {
        let before = self.state.clone();
        let error = self.block(txs).expect_err("the block must be refused");
        assert_eq!(self.state.book(), before.book());
        assert_eq!(self.state.hashes(), before.hashes());
        assert_eq!(self.state.recompute_hashes(), Ok(before.hashes()));
        error
    }
}
