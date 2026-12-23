//! A clone's deposits valued (ALGORITHMS.md 11.2) and its home market (EVENTS.md 7.5), worked by hand. Tick
//! 34,100,000 is d = 37, j = 800,000: P = 900,000 × 10^−6 = 0.9; P1 (34,200,000) is P = 1.
//!
//! - C deposits 1,001 base before it has a home: no value, its totals `(1,001, 0, None, None)`.
//! - C's first pool order, an Ops PLACE at P = 0.9, sets its home; the same stream cancels it, so market 1 has no mid
//!   at the end of the transaction and V = P(home_tick) = 0.9: the deposit is worth floor(1,001 × 0.9) = 900, the
//!   withdrawals' value 0.
//! - A third token's deposit has no value, and the totals row it creates starts at `(amount, 0, None, None)`.
//! - With a resting bid at 0.9 and a resting ask at 1, the mid is 0.95: 1,001 base more is worth floor(950.95) = 950.
//! - C's later order in another market leaves its home as it is.

use alloy_primitives::{Address, U256};

use super::logs::*;
use super::market::config;
use super::ops::{cancel, deposit, k, place, stream};
use super::periphery_logs::*;
use super::pool::P1;
use super::scenario_a::{book_logs, clone, factory, listed_with_clone, owner, step};
use crate::protocol::ids::{MarketId, Tick, TokenId};
use crate::state::rows::TransferDirection;
use crate::state::types::HostingTotal;

const T09: u32 = 34_100_000;

fn third() -> Address {
    Address::repeat_byte(0xc3)
}

/// A second clone, of another owner.
fn other() -> Address {
    Address::repeat_byte(0xc2)
}

fn other_owner() -> Address {
    Address::repeat_byte(0x0b)
}

/// C deposits `amount` of `token` (registry id `id`) from O's wallet: an Ops DEPOSIT, then the Transfer it pulls.
fn deposited(chain: &mut Chain, token: Address, id: u32, amount: u64) -> Option<U256> {
    let out = step(
        chain,
        vec![
            by(book(), ops(clone(), &stream(&[], &[deposit(id, amount)]))),
            by(token, transfer(owner(), book(), amount)),
        ],
    );
    let [row] = out.rows.broker_transfers.as_slice() else {
        panic!("one broker transfer");
    };
    assert_eq!(
        (row.direction, row.attributed, row.amount),
        (TransferDirection::Deposit, true, U256::from(amount))
    );
    row.value_quote
}

fn totals(chain: &Chain, token: u32) -> HostingTotal {
    totals_of(chain, clone(), token)
}

fn totals_of(chain: &Chain, of: Address, token: u32) -> HostingTotal {
    *chain
        .state
        .book()
        .hosting_total((of, TokenId(token)))
        .unwrap()
}

fn hosting(
    deposited: u64,
    deposited_value: Option<u64>,
    withdrawn_value: Option<u64>,
) -> HostingTotal {
    HostingTotal {
        deposited: U256::from(deposited),
        withdrawn: U256::ZERO,
        deposited_value: deposited_value.map(U256::from),
        withdrawn_value: withdrawn_value.map(U256::from),
    }
}

/// Spec: ALGORITHMS 11.2 (V = P(home_tick) without a mid; a base amount `floor(amount × V)`; the totals of earlier
/// deposits valued by the home-setting transaction; a token not of m: no value, a new totals row `(amount, 0, None,
/// None)`; V = the mid, 0.95, when m has one), 2 (the mid), EVENTS 7.4, 7.5 (an Ops PLACE sets the home; it never
/// changes after)
#[test]
fn deposits_are_valued_in_the_home_market() {
    let mut chain = listed_with_clone();
    assert_eq!(deposited(&mut chain, base_token(), 1, 1_001), None);
    assert_eq!(totals(&chain, 1), hosting(1_001, None, None));

    let placed_and_cancelled = stream(&[k()], &[place(0, T09, true, 2_000_000, 1), cancel(0, 1)]);
    step(
        &mut chain,
        vec![by(book(), ops(clone(), &placed_and_cancelled))],
    );
    let broker = chain.state.book().broker(clone()).unwrap();
    assert_eq!(
        (broker.home_market_id, broker.home_tick),
        (Some(MarketId(1)), Some(Tick(T09)))
    );
    assert_eq!(totals(&chain, 1), hosting(1_001, Some(900), Some(0)));

    let market2 = super::logs::Config {
        base_id: 3,
        quote_id: 2,
        ..config(2, 1)
    };
    step(
        &mut chain,
        book_logs(vec![market_listed(
            2,
            third(),
            quote_token(),
            market2.word(),
        )]),
    );
    assert_eq!(deposited(&mut chain, third(), 3, 500), None);
    assert_eq!(totals(&chain, 3), hosting(500, None, None));

    step(
        &mut chain,
        book_logs(vec![
            placed(alice(), Word::new(T09, true, 2_000_000, 2).word()),
            placed(alice(), Word::new(P1, false, 1_000_000, 3).word()),
        ]),
    );
    assert_eq!(
        deposited(&mut chain, base_token(), 1, 1_001),
        Some(U256::from(950u32))
    );
    assert_eq!(totals(&chain, 1), hosting(2_002, Some(1_850), Some(0)));

    let elsewhere = Word {
        market: 2,
        ..Word::new(P1, false, 1_000_000, 1)
    };
    step(
        &mut chain,
        book_logs(vec![placed(clone(), elsewhere.word())]),
    );
    let broker = chain.state.book().broker(clone()).unwrap();
    assert_eq!(
        (broker.home_market_id, broker.home_tick),
        (Some(MarketId(1)), Some(Tick(T09)))
    );
}

/// Spec: ALGORITHMS 11.2 (the home-setting transaction values the totals of its own clone); EVENTS 7.4, 7.5 (a home
/// is the clone's own: another clone's totals keep no value until its own home is set)
#[test]
fn a_home_values_its_own_clones_totals_alone() {
    let mut chain = listed_with_clone();
    step(
        &mut chain,
        vec![
            by(other(), clone_initialized(other_owner())),
            by(factory(), broker_created(other_owner(), other())),
        ],
    );
    assert_eq!(deposited(&mut chain, base_token(), 1, 1_001), None);
    step(
        &mut chain,
        vec![
            by(book(), ops(other(), &stream(&[], &[deposit(1, 2_002)]))),
            by(base_token(), transfer(other_owner(), book(), 2_002)),
        ],
    );
    assert_eq!(totals_of(&chain, other(), 1), hosting(2_002, None, None));

    let placed_and_cancelled = stream(&[k()], &[place(0, T09, true, 2_000_000, 1), cancel(0, 1)]);
    step(
        &mut chain,
        vec![by(book(), ops(clone(), &placed_and_cancelled))],
    );
    assert_eq!(totals(&chain, 1), hosting(1_001, Some(900), Some(0)));
    assert_eq!(totals_of(&chain, other(), 1), hosting(2_002, None, None));
    let broker = chain.state.book().broker(other()).unwrap();
    assert_eq!((broker.home_market_id, broker.home_tick), (None, None));
}
