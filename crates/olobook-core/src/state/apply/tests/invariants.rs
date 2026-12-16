//! STATE.md 2's invariants, checked in debug builds after every block: a state loaded with one of them broken (its
//! rows changed by hand) refuses the next block and stays as it was.

use alloy_primitives::{Address, B256, U256};
use std::collections::BTreeMap;

use super::logs::*;
use super::market::listed;
use super::pool::{P1, P2};
use crate::protocol::ids::TokenId;
use crate::state::tables::StateRows;
use crate::state::{ApplyError, BlockInput, DeploymentState};

/// A pool ask and a posted batch ask, both resting.
fn resting() -> Chain {
    let mut chain = listed();
    let post = batch_updated(
        alice(),
        batch_packed(0, 0b0001, 3, 1, 1),
        main_word(&[(0, P2, 0, 1_000_000, false)]),
        settlement_word(&[(0, 1_000_000)]),
    );
    chain.ok(&[vec![
        placed(alice(), Word::new(P1, false, 2_000_000, 1).word()),
        post,
    ]]);
    chain
}

/// The state `rows` hold, at `chain`'s cursor and with its windows.
fn loaded(chain: &Chain, rows: &StateRows) -> DeploymentState {
    let book = chain.state.book();
    let windows = book.windows().map(|(m, w)| (*m, w.clone())).collect();
    DeploymentState::from_rows(*chain.state.config(), *book.cursor(), rows, windows).unwrap()
}

/// Applies an empty block after the state's cursor.
fn next_block(state: &mut DeploymentState) -> Result<(), ApplyError> {
    let cursor = *state.book().cursor();
    let senders = BTreeMap::<B256, Address>::new();
    let block = BlockInput {
        number: cursor.block + 1,
        hash: B256::repeat_byte(0x77),
        time: cursor.time + 12,
        logs: &[],
        senders: &senders,
    };
    state.apply_block(&block).map(|_| ())
}

/// Spec: STATE 2 (the invariants, checked in debug builds after every block: a record's `claimed_total + unclaimed
/// = filled_total`; a slot's record agrees with its words at a live index, and a live record sits at a live index;
/// every market's tokens are registered; a block that leaves one broken is undone)
#[cfg(debug_assertions)]
#[test]
fn a_broken_invariant_refuses_the_next_block() {
    let chain = resting();
    assert_eq!(chain.state.broken_invariant(), None);
    let refused = |rows: StateRows, what: &'static str| {
        let mut state = loaded(&chain, &rows);
        assert_eq!(state.broken_invariant(), Some(what));
        let before = *state.book().cursor();
        assert_eq!(
            next_block(&mut state),
            Err(ApplyError::BrokenInvariant {
                block: before.block + 1,
                what
            })
        );
        assert_eq!(*state.book().cursor(), before);
    };
    let mut rows = chain.state.to_rows();
    rows.pool_orders[0].claimed_total = U256::from(1u8);
    refused(
        rows,
        "a record's claimed and unclaimed amounts do not add up to its fills",
    );
    let mut rows = chain.state.to_rows();
    rows.batch_orders[0].open = U256::from(999_999u32);
    refused(
        rows,
        "a slot's record does not agree with its words at a live index",
    );
    // The main word with USED alone (bit 1): index 0 empty while its record rests.
    let mut rows = chain.state.to_rows();
    rows.batch_slots[0].word = U256::from(2u8);
    refused(
        rows,
        "a slot's live record is at an index its main word holds empty",
    );
    let mut rows = chain.state.to_rows();
    rows.markets[0].quote_id = TokenId(9);
    refused(rows, "a market's base or quote is not a registered token");
    let mut intact = loaded(&chain, &chain.state.to_rows());
    assert_eq!(next_block(&mut intact), Ok(()));
}
