//! The transaction epilogue's attribution rules and SYNC.md 5.4's flags, worked by hand: a Transfer that a Deposit
//! moved last is that Deposit's alone (EVENTS.md 7.4); after a post-settle log one matched Transfer is not enough to
//! know a router take's flows (7.3); the router's withdrawals are part of its external flow; an unattributed transfer
//! makes a clone's flow unknown, and a flash it borrowed unexpected.

use alloy_primitives::{Address, U256};

use super::logs::*;
use super::ops::{deposit as deposit_op, stream};
use super::periphery::{clone, deployed, owner, router, router_buy};
use super::periphery_logs::*;
use super::pool::{P1, buy};
use crate::protocol::ids::TokenId;
use crate::state::Flow;

fn payer() -> Address {
    Address::repeat_byte(0x33)
}

/// Spec: EVENTS 7.4 (a Deposit moves its Transfer last, just before it logs: a Transfer of exactly its token, user
/// and amount, the last before it, is its alone, even after C's post-settle Ops; O's Deposit is no clone's call, so
/// no row, and no unknown transfer)
#[test]
fn a_deposit_is_the_only_candidate_of_its_transfer() {
    let mut chain = deployed();
    let out = chain
        .block_from(&[vec![
            by(book(), ops(clone(), &stream(&[], &[deposit_op(1, 7)]))),
            by(quote_token(), transfer(owner(), book(), 1_000)),
            by(book(), deposit(owner(), quote_token(), 1_000)),
        ]])
        .unwrap();
    assert_eq!(out.rows.broker_transfers, vec![]);
    let broker = chain.state.book().broker(clone()).unwrap();
    assert_eq!(broker.unknown_transfers, 0);
}

/// Spec: EVENTS 7.3 (after a post-settle log, the Claimed, a lone Transfer of the take's output could be the claim's:
/// the flows are known only when both steps match, so they are unknown and both addresses null), SYNC 5.4 (the
/// router's pairs of both tokens are then undetermined)
#[test]
fn after_a_post_settle_log_one_match_is_unknown() {
    let mut chain = deployed();
    chain.ok(&[vec![placed(
        alice(),
        Word::new(P1, false, 2_000_000, 1).word(),
    )]]);
    chain.ok(&[vec![buy(1, 500_000)]]);
    let claim = claimed(
        alice(),
        Word::new(P1, false, 500_000, 1).word(),
        U256::from(500_000u32),
    );
    chain
        .senders
        .insert(Chain::tx(chain.number + 1, 0), payer());
    let out = chain
        .block_from(&[vec![
            by(book(), claim),
            by(base_token(), transfer(book(), payer(), 500_000)),
            by(book(), router_buy()),
        ]])
        .unwrap();
    let take = &out.rows.takes[0];
    assert_eq!(
        (take.flows_known, take.in_from, take.out_to),
        (Some(false), None, None)
    );
    for token in [TokenId(1), TokenId(2)] {
        assert!(out.flows[&(router(), token)].unknown);
    }
}

/// Spec: SYNC 5.4 (the router's X: + paid of a take with `in_from`, − got of one with `out_to`, − a Withdraw of its
/// own; its G: − paid 500,150 quote, + got 500,000 base)
#[test]
fn the_routers_withdrawal_is_its_external_flow() {
    let mut chain = deployed();
    chain.ok(&[vec![placed(
        alice(),
        Word::new(P1, false, 2_000_000, 1).word(),
    )]]);
    chain
        .senders
        .insert(Chain::tx(chain.number + 1, 0), payer());
    let out = chain
        .block_from(&[vec![
            by(quote_token(), transfer(payer(), book(), 500_150)),
            by(base_token(), transfer(book(), payer(), 500_000)),
            by(book(), router_buy()),
            by(quote_token(), transfer(book(), payer(), 25)),
            by(book(), withdraw(router(), quote_token(), payer(), 25)),
        ]])
        .unwrap();
    assert_eq!(out.rows.takes[0].flows_known, Some(true));
    let u = |n: u64| U256::from(n);
    let quote = Flow {
        gross_out: u(500_150),
        external_in: u(500_150),
        external_out: u(25),
        ..Flow::default()
    };
    let base = Flow {
        gross_in: u(500_000),
        external_out: u(500_000),
        ..Flow::default()
    };
    assert_eq!(
        out.flows,
        [
            ((router(), TokenId(1)), base),
            ((router(), TokenId(2)), quote)
        ]
        .into()
    );
}

/// Spec: SYNC 5.4 (`skipped_unknown`: a clone's row not attributed leaves its X undetermined; `skipped_unexpected`: a
/// flash the clone borrowed, which no deployed contract allows), EVENTS 7.4
#[test]
fn unattributed_transfers_and_flashes_are_flagged() {
    let mut chain = deployed();
    let out = chain
        .block_from(&[vec![
            by(book(), ops(clone(), &stream(&[], &[deposit_op(2, 5)]))),
            by(quote_token(), transfer(owner(), book(), 2_000_000)),
            by(
                book(),
                placed(owner(), Word::new(P1, true, 2_000_000, 1).word()),
            ),
        ]])
        .unwrap();
    assert!(!out.rows.broker_transfers[0].attributed);
    let unknown = Flow {
        unknown: true,
        ..Flow::default()
    };
    assert_eq!(out.flows, [((clone(), TokenId(2)), unknown)].into());
    let out = chain
        .block_from(&[vec![by(book(), flash(clone(), quote_token(), 1))]])
        .unwrap();
    let unexpected = Flow {
        unexpected: true,
        ..Flow::default()
    };
    assert_eq!(out.flows, [((clone(), TokenId(2)), unexpected)].into());
}

/// A buy of 500,000 at P = 1 from the ask at position 1 by `taker`: quote 500,000, fee 150 (300 ppm).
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

/// Spec: EVENTS 7.3 ("A multicall TAKE op": a Take whose caller is not the router counts as post-settle for the
/// Transfers after it, so a router take L after it is known only when both steps match, which they do here; after
/// the router's own Take, every Transfer of W(L) must be L's, and the first is not)
#[test]
fn a_take_not_the_routers_may_settle_after_it() {
    let tx = |previous: Address| {
        vec![
            by(book(), take_by(previous)),
            // The multicall's settle after its Take, or a Transfer no step explains.
            by(quote_token(), transfer(previous, book(), 500_150)),
            by(quote_token(), transfer(payer(), book(), 500_150)),
            by(base_token(), transfer(book(), payer(), 500_000)),
            by(book(), router_buy()),
        ]
    };
    let mut chain = deployed();
    chain.ok(&[vec![placed(
        alice(),
        Word::new(P1, false, 2_000_000, 1).word(),
    )]]);
    let next = chain.number + 1;
    chain.senders.insert(Chain::tx(next, 0), payer());
    let out = chain.block_from(&[tx(bob())]).unwrap();
    let take = &out.rows.takes[1];
    assert_eq!(
        (take.flows_known, take.in_from, take.out_to),
        (Some(true), Some(payer()), Some(payer()))
    );
    let next = chain.number + 1;
    chain.senders.insert(Chain::tx(next, 0), payer());
    let out = chain.block_from(&[tx(router())]).unwrap();
    let take = &out.rows.takes[1];
    assert_eq!(
        (take.flows_known, take.in_from, take.out_to),
        (Some(false), None, None)
    );
}

/// Spec: EVENTS 7.4 (a Transfer's candidates: `b` when post-settle or a Take or Placed, which a multicall TAKE op's
/// stream settles after: a clone's Stream of TAKE ops alone logs its Take and no Ops, and its AUTO pull from the owner
/// follows; the same for a Placed of a TAKE op with REST; each the clone's call alone, so its row is attributed)
#[test]
fn a_clones_stream_settles_after_its_take_and_placed() {
    let mut chain = deployed();
    chain.ok(&[vec![placed(
        alice(),
        Word::new(P1, false, 2_000_000, 1).word(),
    )]]);
    let out = chain
        .block_from(&[
            vec![
                by(book(), take_by(clone())),
                by(quote_token(), transfer(owner(), book(), 500_150)),
            ],
            vec![
                by(
                    book(),
                    placed(clone(), Word::new(P1, true, 1_000_000, 9).word()),
                ),
                by(quote_token(), transfer(owner(), book(), 1_000_000)),
            ],
        ])
        .unwrap();
    let rows: Vec<_> = out
        .rows
        .broker_transfers
        .iter()
        .map(|r| (r.clone, r.token_id, r.amount, r.attributed))
        .collect();
    assert_eq!(
        rows,
        vec![
            (clone(), TokenId(2), U256::from(500_150u32), true),
            (clone(), TokenId(2), U256::from(1_000_000u32), true),
        ]
    );
}
