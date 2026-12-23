//! The periphery's effects that change state or rows, worked by hand (EVENTS.md 5.3 to 5.6, 7.2): an uncross, a
//! caller's two takes, a clone's PausedSet, its delegate's permissions and inflows by generation, a new seat that resets
//! them, the owner checks of Initialized and BrokerCreated, and a strategy of a broker outside the deployment. A
//! strategy's pairs and flips are `pairs`.

use alloy_primitives::{Address, U256};

use super::logs::*;
use super::periphery::{clone, deployed, kinds, owner};
use super::periphery_logs::*;
use super::pool::{P1, P2};
use super::scenario_a::{factory, flip_factory};
use crate::protocol::ids::MarketId;
use crate::state::error::{ApplyError, InputFault};
use crate::state::rows::AnomalyKind;
use crate::state::types::Inflow;

/// Spec: EVENTS 3.3 (an uncross is the caller's own multicall of two TAKE ops: its takes are the caller's), 7.1 (a
/// sender only for a router take), 7.2 (`owner = sender` only when the taker is the router: a contract's take is its
/// own)
#[test]
fn an_uncross_is_its_callers_takes() {
    let caller = Address::repeat_byte(0x7c);
    let mut chain = deployed();
    chain.ok(&[vec![
        placed(alice(), Word::new(P1, false, 1_000_000, 1).word()),
        placed(bob(), Word::new(P2, true, 1_000_000, 2).word()),
    ]]);
    let sell = TakeEv {
        key: market_key(1, 1),
        taker: caller,
        buy: false,
        count: 1,
        base: 1_000_000,
        quote: 2_000_000,
        fee: 600,
        fills: pool_fills(&[(2, 0, 1_000_000)]),
    };
    let buy = TakeEv {
        key: market_key(1, 1),
        taker: caller,
        buy: true,
        count: 1,
        base: 1_000_000,
        quote: 1_000_000,
        fee: 300,
        fills: pool_fills(&[(1, 0, 1_000_000)]),
    };
    // No sender given: none is needed.
    let out = chain
        .block_from(&[vec![by(book(), sell.ev()), by(book(), buy.ev())]])
        .unwrap();
    assert_eq!(kinds(&out.rows.anomalies), vec![]);
    let owners: Vec<_> = out.rows.takes.iter().map(|t| t.owner).collect();
    assert_eq!(owners, vec![caller, caller]);
}

/// Spec: EVENTS 5.4 (PausedSet sets `brokers.paused`; MarketPermission and DelegateInflowSet count only for the
/// seat's generation; DelegateAdded seats anew: permissions and inflows empty)
#[test]
fn a_seat_follows_its_generation() {
    let mut chain = deployed();
    let who = Address::repeat_byte(0x5e);
    let token = quote_token();
    chain
        .block_from(&[vec![by(clone(), paused_set(true))]])
        .unwrap();
    assert!(chain.state.book().broker(clone()).unwrap().paused);
    chain
        .block_from(&[vec![
            by(clone(), delegate_added(who, 10, 2, 9, false)),
            by(clone(), market_permission(who, 1, 1, true)),
            by(clone(), inflow_set(who, token, 100, 1, true)),
        ]])
        .unwrap();
    let seat = chain.state.book().delegate((clone(), who)).unwrap();
    assert_eq!(seat.market_permissions, Default::default());
    assert_eq!(seat.inflow, Default::default());
    chain
        .block_from(&[vec![
            by(clone(), market_permission(who, 2, 1, true)),
            by(clone(), inflow_set(who, token, 100, 2, true)),
        ]])
        .unwrap();
    let seat = chain.state.book().delegate((clone(), who)).unwrap();
    assert_eq!(seat.market_permissions, [(MarketId(1), true)].into());
    let inflow = Inflow {
        remaining: U256::from(100u8),
        set: true,
    };
    assert_eq!(seat.inflow, [(token, inflow)].into());
    chain
        .block_from(&[vec![by(clone(), delegate_added(who, 20, 3, 1, true))]])
        .unwrap();
    let seat = chain.state.book().delegate((clone(), who)).unwrap();
    assert_eq!(
        (seat.generation, seat.expiry, seat.actions, seat.all_markets),
        (3, 20, 1, true)
    );
    assert!(seat.market_permissions.is_empty() && seat.inflow.is_empty());
}

/// Spec: EVENTS 5.4 (Initialized: its owner is the clone's), 5.3 (BrokerCreated: the registration's owner is the
/// event's), 5.5 (a StrategyCreated whose broker is no registered clone registered nothing, no strategy and no F7
/// address: an anomaly; the strategy's own logs are no source, so a block given one is refused as an input), 2.1 (the
/// prologue registers no strategy of a broker that is no registered clone)
#[test]
fn owners_are_checked_and_unknown_brokers_kept_apart() {
    let mut chain = deployed();
    let other = Address::repeat_byte(0x0b);
    let out = chain
        .block_from(&[vec![by(clone(), clone_initialized(other))]])
        .unwrap();
    assert_eq!(
        kinds(&out.rows.anomalies),
        vec![AnomalyKind::RegistrationMismatch]
    );
    let out = chain
        .block_from(&[vec![by(factory(), broker_created(other, clone()))]])
        .unwrap();
    assert_eq!(
        kinds(&out.rows.anomalies),
        vec![AnomalyKind::RegistrationMismatch]
    );
    assert_eq!(chain.state.book().broker(clone()).unwrap().owner, owner());
    let own = Address::repeat_byte(0xbb);
    let s = Address::repeat_byte(0x5b);
    // No F7 address for `s`: its own logs are never fetched, only the factory's.
    let out = chain
        .block_from(&[vec![by(flip_factory(), strategy_created(other, own, s))]])
        .unwrap();
    assert_eq!(
        kinds(&out.rows.anomalies),
        vec![AnomalyKind::RegistrationMismatch]
    );
    assert_eq!(chain.state.book().strategy(s), None);
    // `create(broker)` logs the strategy's Initialized first: given with its creation, it is a log of no source
    let s2 = Address::repeat_byte(0x5c);
    let error = chain
        .block_from(&[vec![
            by(s2, strategy_initialized(other, own)),
            by(flip_factory(), strategy_created(other, own, s2)),
        ]])
        .unwrap_err();
    assert!(
        matches!(error, ApplyError::Input { fault: InputFault::UnexpectedEmitter { log_index: 0, address }, .. } if address == s2),
        "{error:?}"
    );
    assert_eq!(chain.state.book().strategy(s2), None);
}
