//! The comparison of the core's hosting state with the chain's own words of a stream's clones and strategies
//! (`hosting-words.jsonl`, testdata/README.md): STATE.md 2's brokers, delegates, strategies, live pairs and
//! leg bindings, as EVENTS.md 2.1, 5.3 to 5.6 build them, against `owner()`, `paused()`, `delegateOf`, `broker()`,
//! `policy()`, `nextPairId()`, `pairOf` and `legPairOf` read at the line's block. The logs chose the keys; every value
//! is the chain's. A line's `accounts` (`balanceOf(tokenId, clone)`) are the tests' own to read: the state keeps no
//! account balance (STATE.md 9.1).

use alloy_primitives::{Address, U256};
use olobook_core::protocol::ids::{MarketId, Pos, VersionNo};
use olobook_core::state::DeploymentState;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::str::FromStr;

fn address(value: &Value) -> Address {
    Address::from_str(value.as_str().unwrap()).unwrap()
}

fn int(value: &Value) -> u64 {
    value.as_u64().unwrap()
}

fn decimal(value: &Value) -> U256 {
    U256::from_str(value.as_str().unwrap()).unwrap()
}

fn id32(value: &Value) -> u32 {
    u32::try_from(int(value)).unwrap()
}

fn id16(value: &Value) -> u16 {
    u16::try_from(int(value)).unwrap()
}

fn flag(value: &Value) -> bool {
    value.as_bool().unwrap()
}

/// A line's block.
pub(crate) fn block(line: &Value) -> u64 {
    int(&line["block"])
}

/// Compares the state with one line of `hosting-words.jsonl`: the same clones, each its owner and pause; every seat its
/// clone's `delegateOf` gives, its expiry, generation, actions, `allMarkets` and `active` (the seat not retired); the
/// same strategies, each its clone and policy; every pair id below `nextPairId` in every version the strategy's logs
/// name, live there exactly when the state holds it there, with the chain's positions and ticks, and every pair the
/// state holds among them; every binding of the positions those logs name, and every binding the state holds among them.
/// A seat's market allowlist is not compared: `delegateOf` does not give it, and neither stream logs a
/// `MarketPermission`.
pub(crate) fn compare(state: &DeploymentState, line: &Value) {
    clones_and_seats(state, line);
    strategies_and_pairs(state, line);
    legs(state, line);
}

/// The clones, their owners and pauses, and every seat a `DelegateAdded` named.
fn clones_and_seats(state: &DeploymentState, line: &Value) {
    let at = block(line);
    let book = state.book();
    let chain: BTreeMap<Address, (Address, bool)> = (line["clones"].as_array().unwrap().iter())
        .map(|c| (address(&c[0]), (address(&c[1]), flag(&c[2]))))
        .collect();
    let ours: BTreeMap<Address, (Address, bool)> = (book.brokers())
        .map(|(clone, b)| (*clone, (b.owner, b.paused)))
        .collect();
    assert_eq!(
        ours, chain,
        "block {at}: the clones, their owners and pauses"
    );

    for seat in line["seats"].as_array().unwrap() {
        let key = (address(&seat[0]), address(&seat[1]));
        let d = book
            .delegate(key)
            .unwrap_or_else(|| panic!("block {at}: no seat {key:?}"));
        let ours = (
            u64::from(d.actions),
            d.expiry,
            d.generation,
            !d.retired,
            d.all_markets,
        );
        let chain = (
            int(&seat[4]),
            decimal(&seat[2]).to::<u64>(),
            decimal(&seat[3]).to::<u64>(),
            flag(&seat[5]),
            flag(&seat[6]),
        );
        assert_eq!(ours, chain, "block {at}: delegateOf of {key:?}");
    }
    let seats: BTreeSet<(Address, Address)> = (line["seats"].as_array().unwrap().iter())
        .map(|s| (address(&s[0]), address(&s[1])))
        .collect();
    let held: BTreeSet<(Address, Address)> = book.delegates().map(|(key, _)| *key).collect();
    assert_eq!(held, seats, "block {at}: the seats");
}

/// The strategies, their clones and policies, and every pair id below `nextPairId` in every version their logs named.
fn strategies_and_pairs(state: &DeploymentState, line: &Value) {
    let at = block(line);
    let book = state.book();
    let chain: BTreeMap<Address, (Address, bool, U256)> = (line["strategies"].as_array().unwrap())
        .iter()
        .map(|s| {
            (
                address(&s[0]),
                (address(&s[1]), flag(&s[2]), decimal(&s[3])),
            )
        })
        .collect();
    let ours: BTreeMap<Address, (Address, bool, U256)> = (book.strategies())
        .map(|(s, f)| (*s, (f.broker, f.enabled, f.min_eligible_filled)))
        .collect();
    assert_eq!(
        ours, chain,
        "block {at}: the strategies, their clones and policies"
    );

    let mut live = BTreeSet::new();
    for p in line["pairs"].as_array().unwrap() {
        let (strategy, market, version, id) = (
            address(&p[0]),
            MarketId(id32(&p[1])),
            VersionNo(id16(&p[2])),
            id32(&p[3]),
        );
        let held = book
            .flip_pair((strategy, id))
            .filter(|pair| pair.market_id == market && pair.version == version);
        if !flag(&p[8]) {
            assert!(
                held.is_none(),
                "block {at}: pairOf {strategy} {id} in {market}:{version:?} is not live"
            );
            continue;
        }
        let pair = held.unwrap_or_else(|| {
            panic!("block {at}: no pair {strategy} {id} in {market}:{version:?}")
        });
        let ours = (
            pair.bid_pos.0,
            pair.ask_pos.0,
            pair.bid_tick.0,
            pair.ask_tick.0,
        );
        let chain = (id32(&p[4]), id32(&p[5]), id32(&p[6]), id32(&p[7]));
        assert_eq!(ours, chain, "block {at}: pairOf {strategy} {id}");
        live.insert((strategy, id));
    }
    let held: BTreeSet<(Address, u32)> = book.flip_pairs().map(|(key, _)| *key).collect();
    assert_eq!(held, live, "block {at}: the live pairs");
}

/// The binding of every position the strategies' logs named, and every binding the state holds among them.
fn legs(state: &DeploymentState, line: &Value) {
    let at = block(line);
    let book = state.book();
    let mut read = BTreeSet::new();
    for leg in line["legs"].as_array().unwrap() {
        let key = (
            address(&leg[0]),
            MarketId(id32(&leg[1])),
            VersionNo(id16(&leg[2])),
            Pos(id32(&leg[3])),
        );
        let chain = flag(&leg[4]).then(|| id32(&leg[5]));
        assert_eq!(book.binding(key), chain, "block {at}: legPairOf of {key:?}");
        read.insert(key);
    }
    for (key, _) in book.bindings() {
        assert!(
            read.contains(key),
            "block {at}: a binding no strategy log names: {key:?}"
        );
    }
}
