//! Periphery and token logs assembled by hand for the reducer's tests, each as EVENTS.md 3.2 to 3.6 lays it out.

use alloy_primitives::{Address, U256};

use super::logs::Ev;
use crate::protocol::topics as t;

fn address_topic(a: Address) -> alloy_primitives::B256 {
    a.into_word()
}

fn topic(value: U256) -> alloy_primitives::B256 {
    alloy_primitives::B256::from(value.to_be_bytes::<32>())
}

fn words(values: &[U256]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_be_bytes::<32>()).collect()
}

fn address_word(a: Address) -> U256 {
    U256::from_be_slice(a.as_slice())
}

/// A log by another emitter than the book, for `Chain::block_from`.
pub(crate) fn by(emitter: Address, ev: Ev) -> (Address, Ev) {
    (emitter, ev)
}

pub(crate) fn withdraw(user: Address, token: Address, to: Address, amount: u64) -> Ev {
    let topics = vec![t::WITHDRAW, address_topic(user), address_topic(token)];
    (topics, words(&[address_word(to), U256::from(amount)]))
}

/// A token's `Transfer` (EVENTS.md 3.6), emitted by the token.
pub(crate) fn transfer(from: Address, to: Address, value: u64) -> Ev {
    transfer_of(from, to, U256::from(value))
}

/// The same of a value past 64 bits.
pub(crate) fn transfer_of(from: Address, to: Address, value: U256) -> Ev {
    let topics = vec![t::TRANSFER, address_topic(from), address_topic(to)];
    (topics, words(&[value]))
}

pub(crate) fn clone_initialized(owner: Address) -> Ev {
    (vec![t::CLONE_INITIALIZED, address_topic(owner)], Vec::new())
}

pub(crate) fn broker_created(owner: Address, clone: Address) -> Ev {
    (
        vec![
            t::BROKER_CREATED,
            address_topic(owner),
            address_topic(clone),
        ],
        Vec::new(),
    )
}

pub(crate) fn strategy_initialized(owner: Address, broker: Address) -> Ev {
    (
        vec![
            t::STRATEGY_INITIALIZED,
            address_topic(owner),
            address_topic(broker),
        ],
        Vec::new(),
    )
}

pub(crate) fn strategy_created(owner: Address, broker: Address, strategy: Address) -> Ev {
    let topics = vec![
        t::STRATEGY_CREATED,
        address_topic(owner),
        address_topic(broker),
        address_topic(strategy),
    ];
    (topics, Vec::new())
}

/// `PolicySet((bool enabled, uint112 minEligibleFilled))`.
pub(crate) fn policy_set(enabled: bool, min_eligible: u64) -> Ev {
    let values = [U256::from(u8::from(enabled)), U256::from(min_eligible)];
    (vec![t::POLICY_SET], words(&values))
}

/// A clone's `DelegateRetired(who, generation)`: `who` indexed, the generation in the data.
pub(crate) fn delegate_retired(who: Address, generation: u64) -> Ev {
    (
        vec![t::DELEGATE_RETIRED, address_topic(who)],
        words(&[U256::from(generation)]),
    )
}

/// `DelegateAdded`: seat = expiry | generation << 64 | actions << 128 | allMarkets << 144.
pub(crate) fn delegate_added(
    who: Address,
    expiry: u64,
    generation: u64,
    actions: u16,
    all_markets: bool,
) -> Ev {
    let seat = U256::from(expiry)
        | (U256::from(generation) << 64)
        | (U256::from(actions) << 128)
        | (U256::from(u8::from(all_markets)) << 144);
    (vec![t::DELEGATE_ADDED, address_topic(who)], words(&[seat]))
}

pub(crate) fn withdrew(owner: Address, token: Address, amount: u64) -> Ev {
    (
        vec![t::WITHDREW, address_topic(owner), address_topic(token)],
        words(&[U256::from(amount)]),
    )
}

/// A `Flipped` leg: tick 0-25 | isBid 26 | stored 27-138 | pos 144-175 | marketId 176-207 | version 208-223 |
/// fromVersion 224-239.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Leg {
    pub(crate) tick: u32,
    pub(crate) is_bid: bool,
    pub(crate) stored: u64,
    pub(crate) pos: u32,
    pub(crate) market: u32,
    pub(crate) version: u16,
    pub(crate) from_version: u16,
}

/// `Flipped(address indexed caller, uint32 indexed pairId, uint256 leg)`.
pub(crate) fn flipped(caller: Address, pair_id: u32, leg: Leg) -> Ev {
    let word = U256::from(leg.tick)
        | (U256::from(u8::from(leg.is_bid)) << 26)
        | (U256::from(leg.stored) << 27)
        | (U256::from(leg.pos) << 144)
        | (U256::from(leg.market) << 176)
        | (U256::from(leg.version) << 208)
        | (U256::from(leg.from_version) << 224);
    (
        vec![
            t::FLIPPED,
            address_topic(caller),
            topic(U256::from(pair_id)),
        ],
        words(&[word]),
    )
}

/// A pair word: bidPos 0-31 | askPos 32-63 | bidTick 64-89 | askTick 90-115 | marketId 176-207 | version 208-223.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Pair {
    pub(crate) bid_pos: u32,
    pub(crate) ask_pos: u32,
    pub(crate) bid_tick: u32,
    pub(crate) ask_tick: u32,
    pub(crate) market: u32,
    pub(crate) version: u16,
}

impl Pair {
    fn word(&self) -> U256 {
        U256::from(self.bid_pos)
            | (U256::from(self.ask_pos) << 32)
            | (U256::from(self.bid_tick) << 64)
            | (U256::from(self.ask_tick) << 90)
            | (U256::from(self.market) << 176)
            | (U256::from(self.version) << 208)
    }
}

/// `PairSet(uint32 indexed pairId, uint256 pair)`.
pub(crate) fn pair_set(pair_id: u32, pair: Pair) -> Ev {
    (
        vec![t::PAIR_SET, topic(U256::from(pair_id))],
        words(&[pair.word()]),
    )
}

/// `PairCancelled(uint32 indexed pairId, uint256 pair)`.
pub(crate) fn pair_cancelled(pair_id: u32, pair: Pair) -> Ev {
    (
        vec![t::PAIR_CANCELLED, topic(U256::from(pair_id))],
        words(&[pair.word()]),
    )
}

/// A clone's `PausedSet(bool paused)`.
pub(crate) fn paused_set(paused: bool) -> Ev {
    (vec![t::PAUSED_SET], words(&[U256::from(u8::from(paused))]))
}

/// A clone's `MarketPermission(who, generation, marketId, allowed)`: three indexed fields, `allowed` in the data.
pub(crate) fn market_permission(who: Address, generation: u64, market: u32, allowed: bool) -> Ev {
    let topics = vec![
        t::MARKET_PERMISSION,
        address_topic(who),
        topic(U256::from(generation)),
        topic(U256::from(market)),
    ];
    (topics, words(&[U256::from(u8::from(allowed))]))
}

/// A clone's `DelegateInflowSet(who, token, remaining, generation, set)`.
pub(crate) fn inflow_set(
    who: Address,
    token: Address,
    remaining: u64,
    generation: u64,
    set: bool,
) -> Ev {
    let topics = vec![
        t::DELEGATE_INFLOW_SET,
        address_topic(who),
        address_topic(token),
    ];
    let data = [
        U256::from(remaining),
        U256::from(generation),
        U256::from(u8::from(set)),
    ];
    (topics, words(&data))
}

/// The book's `Flash(borrower, token, amount)`.
pub(crate) fn flash(borrower: Address, token: Address, amount: u64) -> Ev {
    let topics = vec![t::FLASH, address_topic(borrower), address_topic(token)];
    (topics, words(&[U256::from(amount)]))
}
