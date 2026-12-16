//! Transfers of value 0 (EVENTS.md 7.3, "Transfers of value 0"), worked by hand: the book never moves an amount of 0,
//! while most tokens let anyone log one, from or to any address; so one has no candidate, writes no row, is in no
//! router take's window and counts in no rule, in either direction.

use super::logs::*;
use super::periphery::{clone, owner, router_buy};
use super::periphery_logs::*;
use super::pool::P1;
use super::transfer_candidates::unknown;
use super::transfer_pulls::{bidding, grown_by};
use crate::protocol::ids::TokenId;

/// Spec: EVENTS 7.3 (a Transfer of value 0 is no book call's), 7.4 (it has no candidate and writes no row: a third
/// party flips C, whose Modified can move quote either way, logs `transferFrom(O, book, 0)`, then places a bid of its
/// own); SYNC 5.4 (C's quote flow stays determined)
#[test]
fn a_zero_transfer_into_the_book_beside_a_flip_is_no_ones() {
    let mut chain = bidding();
    let out = chain
        .block_from(&[vec![
            by(book(), grown_by(clone())),
            by(quote_token(), transfer(owner(), book(), 0)),
            by(
                book(),
                placed(bob(), Word::new(P1, true, 1_000_000, 8).word()),
            ),
        ]])
        .unwrap();
    assert_eq!(out.rows.broker_transfers, vec![]);
    assert_eq!(unknown(&chain, clone()), 0);
    assert!(!out.flows[&(clone(), TokenId(2))].unknown);
}

/// Spec: EVENTS 7.3, 7.4 (the same out of the book: after C's Modified, a third party logs `transferFrom(book, O, 0)`,
/// sends 5 quote of its own to the book's address, and calls `withdrawTo(quote, 0, O)`, which logs a Withdraw of 0
/// and no Transfer: the Transfer of 0 has no candidate, and the 5 quote is no owner's)
#[test]
fn a_zero_transfer_out_of_the_book_beside_a_flip_is_no_ones() {
    let mut chain = bidding();
    let out = chain
        .block_from(&[vec![
            by(book(), grown_by(clone())),
            by(quote_token(), transfer(book(), owner(), 0)),
            by(quote_token(), transfer(bob(), book(), 5)),
            by(book(), withdraw(bob(), quote_token(), owner(), 0)),
        ]])
        .unwrap();
    assert_eq!(out.rows.broker_transfers, vec![]);
    assert_eq!(unknown(&chain, clone()), 0);
}

/// Spec: EVENTS 7.4 (the exact rule reads the last Transfer above 0 before `a`: Bob's `withdrawTo` pushes 500,000 quote
/// to O, a hook logs a Transfer of 0 from the book to O before the Withdraw, and the push is still the Withdraw's
/// alone, though C's Modified before it can move quote out to O)
#[test]
fn a_zero_transfer_does_not_hide_an_exact_match() {
    let mut chain = bidding();
    let out = chain
        .block_from(&[vec![
            by(book(), grown_by(clone())),
            by(quote_token(), transfer(book(), owner(), 500_000)),
            by(quote_token(), transfer(book(), owner(), 0)),
            by(book(), withdraw(bob(), quote_token(), owner(), 500_000)),
        ]])
        .unwrap();
    assert_eq!(out.rows.broker_transfers, vec![]);
    assert_eq!(unknown(&chain, clone()), 0);
}

/// Spec: EVENTS 7.3 (W(L) holds the Transfers above 0 alone: a Transfer of 0 logged before the router's pull leaves its
/// window the take's two Transfers, so its flows are known, from O and to O)
#[test]
fn a_zero_transfer_is_in_no_window() {
    let mut chain = bidding();
    let next = chain.number + 1;
    chain.senders.insert(Chain::tx(next, 0), owner());
    let out = chain
        .block_from(&[vec![
            by(quote_token(), transfer(bob(), book(), 0)),
            by(quote_token(), transfer(owner(), book(), 500_150)),
            by(base_token(), transfer(book(), owner(), 500_000)),
            by(book(), router_buy()),
        ]])
        .unwrap();
    let take = &out.rows.takes[0];
    assert_eq!(
        (take.flows_known, take.in_from, take.out_to),
        (Some(true), Some(owner()), Some(owner()))
    );
}
