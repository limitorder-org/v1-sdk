//! SYNC.md 5.4 checked end to end: every checked account's flows over the devnet stream against its book balance at
//! the head.

use alloy_primitives::{Address, U256};
use olobook_conformance::Block;
use olobook_core::protocol::ids::TokenId;
use olobook_core::protocol::topics::TRANSFER;
use olobook_core::state::{DeploymentState, Flows};
use std::collections::BTreeSet;

use crate::at_head::{Node, as_word, call, words};

/// SYNC.md 5.4 over the whole stream: for every checked account (each registered clone, the router) and every token
/// that logs its Transfers, `A1 − A0 = G + X`, with `A0 = 0` before the book's first block and `A1` the book's
/// balance at the head, whenever X is determined and no call outside the table was seen. The mock tokens of the
/// periphery's devnet log no Transfer (testdata/README.md, "Known limits"), so no X of theirs can be seen: a token is
/// kept when the stream holds a Transfer of its own.
pub(crate) fn reconcile(node: &Node, state: &DeploymentState, flows: &Flows, frozen: &[Block]) {
    let book = state.config().book;
    let mut accounts: Vec<Address> = state.book().brokers().map(|(a, _)| *a).collect();
    accounts.extend(state.config().router);
    let logging: BTreeSet<Address> = frozen
        .iter()
        .flat_map(|b| &b.logs)
        .filter(|log| log.topics.first() == Some(&TRANSFER))
        .map(|log| log.address)
        .collect();
    let tokens: Vec<TokenId> = (state.book().tokens())
        .filter(|(_, token)| logging.contains(&token.address))
        .map(|(t, _)| *t)
        .collect();
    let pairs: Vec<(Address, TokenId)> = accounts
        .iter()
        .flat_map(|a| tokens.iter().map(move |t| (*a, *t)))
        .collect();
    let calls: Vec<_> = pairs
        .iter()
        .map(|(a, t)| {
            let args = [U256::from(t.0), as_word(*a)];
            call(book, "balanceOf(uint256,address)", &args)
        })
        .collect();
    let (mut checked, mut skipped, mut active) = (0, 0, 0);
    for (pair, result) in pairs.iter().zip(node.batch(&calls)) {
        let balance = words(&result)[0];
        let flow = flows.get(pair).copied().unwrap_or_default();
        if flow.unknown || flow.unexpected {
            skipped += 1;
            continue;
        }
        let out = balance + flow.gross_out + flow.external_out;
        let into = flow.gross_in + flow.external_in;
        assert_eq!(
            out, into,
            "SYNC.md 5.4 for {pair:?}: balance {balance}, flows {flow:?}"
        );
        checked += 1;
        if !into.is_zero() {
            active += 1;
        }
    }
    assert!(active > 0, "no checked pair moved");
    let left_out = state.book().tokens().count() - tokens.len();
    eprintln!(
        "SYNC.md 5.4 over the stream: {checked} pairs reconcile ({active} moved), {skipped} not determined; {left_out} tokens log no \
         Transfer"
    );
}
