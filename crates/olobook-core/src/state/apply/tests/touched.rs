//! The pairs each book event touches (EVENTS.md 1.6): a pool Cancelled and Modified and a BatchUpdated touch the
//! maker's base and quote (4.8, 4.9, 4.12); Deposit, Withdraw and Flash their `(user, token)` (4.14); an Ops log its
//! DEPOSIT and WITHDRAW pairs and the markets its other ops use (4.10). A Claimed's are in `pool_amounts`, a Take's in
//! `take`.

use alloy_primitives::{Address, U256};

use super::batch::call;
use super::logs::*;
use super::market::listed;
use super::ops::stream;
use super::periphery_logs::*;
use super::pool::P1;
use crate::protocol::ids::TokenId;

fn pairs(who: Address, ids: &[u32]) -> std::collections::BTreeSet<(Address, TokenId)> {
    ids.iter().map(|id| (who, TokenId(*id))).collect()
}

fn ask(amount: u64) -> Word {
    Word::new(P1, false, amount, 1)
}

/// Spec: EVENTS 4.8, 4.9 (Cancelled and Modified touch the maker's base and quote), 4.12 (so does BatchUpdated)
#[test]
fn order_events_touch_the_makers_pairs() {
    let mut chain = listed();
    chain.ok(&[vec![placed(alice(), ask(2_000_000).word())]]);
    let smaller = Word {
        old_tick: P1,
        ..ask(1_000_000)
    };
    let out = chain.ok(&[vec![modified(alice(), smaller.word())]]);
    assert_eq!(out.touched, pairs(alice(), &[1, 2]));
    let out = chain.ok(&[vec![cancelled(alice(), ask(1_000_000).word())]]);
    assert_eq!(out.touched, pairs(alice(), &[1, 2]));
    let word = main_word(&[(0, P1, 0, 1_000_000, false)]);
    let out = chain.ok(&[vec![call(
        0,
        0b0001,
        word,
        settlement_word(&[(0, 1_000_000)]),
    )]]);
    assert_eq!(out.touched, pairs(alice(), &[1, 2]));
}

/// Spec: EVENTS 4.14 (Deposit and Withdraw touch `(user, token)`, Flash `(borrower, token)`), 4.10 (an Ops log with a
/// WITHDRAW op alone touches that op's pair)
#[test]
fn balance_events_touch_their_pair() {
    let mut chain = listed();
    let out = chain.ok(&[vec![deposit(bob(), quote_token(), 5)]]);
    assert_eq!(out.touched, pairs(bob(), &[2]));
    let out = chain.ok(&[vec![withdraw(bob(), quote_token(), bob(), 5)]]);
    assert_eq!(out.touched, pairs(bob(), &[2]));
    let out = chain.ok(&[vec![flash(bob(), base_token(), 5)]]);
    assert_eq!(out.touched, pairs(bob(), &[1]));
    let withdraw_op = [
        &[6u8][..],
        &2u32.to_be_bytes(),
        &U256::from(5u8).to_be_bytes::<32>()[16..],
    ]
    .concat();
    let out = chain.ok(&[vec![ops(bob(), &stream(&[], &[withdraw_op]))]]);
    assert_eq!(out.touched, pairs(bob(), &[2]));
}
