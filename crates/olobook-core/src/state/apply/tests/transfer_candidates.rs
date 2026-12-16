//! A Broker transfer's candidates (EVENTS.md 7.4, "The call that moved a Transfer"), worked by hand: a registered
//! clone's call moves money only with its owner (VERIFICATION.md 1, A8), so another owner's clone's call is no
//! candidate, before the exact rule as everywhere else.

use alloy_primitives::{Address, U256};

use super::logs::*;
use super::periphery::{clone, deployed, factory, owner};
use super::periphery_logs::*;
use super::pool::{P1, P2};
use crate::protocol::ids::TokenId;
use crate::state::Flow;
use crate::state::rows::{BrokerTransferRow, TransferDirection};

/// A second owner, O2.
fn other_owner() -> Address {
    Address::repeat_byte(0x0b)
}

/// A second clone, D.
fn other_clone() -> Address {
    Address::repeat_byte(0xd1)
}

/// Clone C of owner O and market 1 (`deployed`), with D registered as a clone of `d_owner` when it is given (else D
/// is an address no factory made), Alice's ask of 2,000,000 at P = 1 at position 1, and D's at position 2.
fn with_d(d_owner: Option<Address>) -> Chain {
    let mut chain = deployed();
    if let Some(d_owner) = d_owner {
        chain
            .block_from(&[vec![
                by(other_clone(), clone_initialized(d_owner)),
                by(factory(), broker_created(d_owner, other_clone())),
            ]])
            .unwrap();
    }
    chain.ok(&[vec![
        placed(alice(), Word::new(P1, false, 2_000_000, 1).word()),
        placed(other_clone(), Word::new(P1, false, 2_000_000, 2).word()),
    ]]);
    chain
}

/// A buy of 500,000 base at P = 1 from Alice's ask at position 1 by `taker`: quote 500,000, fee 150 (300 ppm), so it
/// pays 500,150 quote and gets 500,000 base (EVENTS.md 7.3).
fn take_by(taker: Address) -> Ev {
    TakeEv {
        key: market_key(1, 1),
        taker,
        buy: true,
        count: 1,
        base: 500_000,
        quote: 500_000,
        fee: 150,
        fills: pool_fills(&[(1, 0, 500_000)]),
    }
    .ev()
}

/// The transaction a bulk of C's makes when a Flip op on D's strategy comes before C's take: D's Modified (its ask at
/// position 2 cut to 1,000,000 at its tick, settled in D's account), C's AUTO pull of 500,150 quote from O, C's Take.
fn flip_then_take() -> Vec<(Address, Ev)> {
    let cut = Word {
        old_tick: P1,
        ..Word::new(P1, false, 1_000_000, 2)
    };
    vec![
        by(book(), modified(other_clone(), cut.word())),
        by(quote_token(), transfer(owner(), book(), 500_150)),
        by(book(), take_by(clone())),
    ]
}

/// A row's clone, Transfer, token, amount, direction and attribution.
pub(super) type Shape = (Address, u32, TokenId, U256, TransferDirection, bool);

pub(super) fn shapes(rows: &[BrokerTransferRow]) -> Vec<Shape> {
    rows.iter()
        .map(|r| {
            (
                r.clone,
                r.log_index,
                r.token_id,
                r.amount,
                r.direction,
                r.attributed,
            )
        })
        .collect()
}

pub(super) fn unknown(chain: &Chain, clone: Address) -> u32 {
    chain.state.book().broker(clone).unwrap().unknown_transfers
}

/// Spec: EVENTS 7.4 (a registered clone's call moves money only with its owner, VERIFICATION 1 A8: D, of another
/// owner, cannot have moved O's pull, so C's Take is its one candidate and the row is attributed: a deposit of 500,150
/// quote); SYNC 5.4 (C's G: − paid 500,150 quote, + got 500,000 base; its X: + 500,150 quote, determined)
#[test]
fn another_owners_flip_leaves_the_take_attributed() {
    let mut chain = with_d(Some(other_owner()));
    let out = chain.block_from(&[flip_then_take()]).unwrap();
    assert_eq!(
        shapes(&out.rows.broker_transfers),
        vec![(
            clone(),
            1,
            TokenId(2),
            U256::from(500_150u32),
            TransferDirection::Deposit,
            true
        )]
    );
    assert_eq!(unknown(&chain, clone()), 0);
    let total = chain
        .state
        .book()
        .hosting_total((clone(), TokenId(2)))
        .unwrap();
    assert_eq!(total.deposited, U256::from(500_150u32));
    let quote = Flow {
        gross_out: U256::from(500_150u32),
        external_in: U256::from(500_150u32),
        ..Flow::default()
    };
    let base = Flow {
        gross_in: U256::from(500_000u32),
        ..Flow::default()
    };
    assert_eq!(out.flows[&(clone(), TokenId(2))], quote);
    assert_eq!(out.flows[&(clone(), TokenId(1))], base);
}

/// Spec: EVENTS 7.4 (D of the same owner O can have moved O's pull: both calls stay candidates, so each clone gets a
/// row, neither attributed, and each one unknown transfer)
#[test]
fn a_clone_of_the_same_owner_stays_a_candidate() {
    let mut chain = with_d(Some(owner()));
    let out = chain.block_from(&[flip_then_take()]).unwrap();
    let row = |clone| {
        (
            clone,
            1,
            TokenId(2),
            U256::from(500_150u32),
            TransferDirection::Deposit,
            false,
        )
    };
    assert_eq!(
        shapes(&out.rows.broker_transfers),
        vec![row(clone()), row(other_clone())]
    );
    assert_eq!(
        (unknown(&chain, clone()), unknown(&chain, other_clone())),
        (1, 1)
    );
}

/// Spec: EVENTS 7.4 (an address no configured factory made is no registered clone: its call stays a candidate, so
/// C's row is not attributed)
#[test]
fn an_unregistered_broker_stays_a_candidate() {
    let mut chain = with_d(None);
    let out = chain.block_from(&[flip_then_take()]).unwrap();
    assert_eq!(
        shapes(&out.rows.broker_transfers),
        vec![(
            clone(),
            1,
            TokenId(2),
            U256::from(500_150u32),
            TransferDirection::Deposit,
            false
        )]
    );
    assert_eq!(unknown(&chain, clone()), 1);
}

/// Spec: EVENTS 7.4 (the exact rule takes `a` alone only when it can move T: D's Take names an output of 500,000 base,
/// as C's OwnerWallet cancel pushes to O, but D, of another owner, cannot have pushed to O; so C's Cancelled, which
/// can move the market's base out, is the candidate, and the row is C's withdrawal of 500,000 base)
#[test]
fn exact_needs_a_call_that_can_move() {
    let mut chain = with_d(Some(other_owner()));
    // C's ask of 500,000 at P = 2 (quote 1,000,000, the market's minQuote) at position 3.
    let ask = Word::new(P2, false, 500_000, 3).word();
    chain.ok(&[vec![placed(clone(), ask)]]);
    let out = chain
        .block_from(&[vec![
            by(book(), cancelled(clone(), ask)),
            by(base_token(), transfer(book(), owner(), 500_000)),
            by(book(), take_by(other_clone())),
        ]])
        .unwrap();
    assert_eq!(
        shapes(&out.rows.broker_transfers),
        vec![(
            clone(),
            1,
            TokenId(1),
            U256::from(500_000u32),
            TransferDirection::Withdrawal,
            true
        )]
    );
    assert_eq!(unknown(&chain, clone()), 0);
    let total = chain
        .state
        .book()
        .hosting_total((clone(), TokenId(1)))
        .unwrap();
    assert_eq!(total.withdrawn, U256::from(500_000u32));
}
