//! The journal (STATE.md 6): rollbacks block by block, finalization, and random blocks applied, hashed and undone
//! (STATE.md 6.3, 9.1).

use super::*;

/// Spec: STATE 6.3 (a rollback restores every entity and the cursor, newest block first); STATE 9.1
#[test]
fn rollback_restores_the_state_block_by_block() {
    let mut state = seeded();
    let seeded_book = state.book().clone();
    let seeded_hashes = state.hashes();
    apply(&mut state, 101, &[log(0, example_word())]).unwrap();
    let after_101 = (state.book().clone(), state.hashes());
    // 4e14 base wei at P = 2.5e-9 are worth exactly minQuote 1e6 (OLO_INDEXING 1.2), stored as 4e8 units at q 6.
    let bid = placed_word(
        26_250_000,
        true,
        6,
        U256::from(400_000_000_000_000u64),
        8,
        1,
        2,
    );
    apply(&mut state, 103, &[log(2, bid)]).unwrap();
    assert_eq!(state.recompute_hashes(), Ok(state.hashes()));

    state.rollback_to(102).unwrap();
    assert_eq!((state.book().clone(), state.hashes()), after_101);
    state.rollback_to(100).unwrap();
    assert_eq!(state.book(), &seeded_book);
    assert_eq!(state.hashes(), seeded_hashes);
    state.rollback_to(99).unwrap();
    assert_eq!(state.book(), genesis().book());
    assert_eq!(state.hashes(), genesis().hashes());
    assert_eq!(
        state.rollback_to(98),
        Err(UndoError::BelowFinalized {
            block: 98,
            finalized: 99
        })
    );
}

/// Spec: STATE 6.1 ("The cursor": the finalized block moves forward only, and the records at or below it go)
#[test]
fn finalize_drops_records_and_bounds_rollbacks() {
    let mut state = seeded();
    apply(&mut state, 101, &[log(0, example_word())]).unwrap();
    apply(&mut state, 102, &[]).unwrap();
    assert_eq!(
        state.finalize(103, B256::ZERO),
        Err(UndoError::FinalizeAhead {
            block: 103,
            cursor: 102
        })
    );
    state.finalize(101, B256::with_last_byte(101)).unwrap();
    assert_eq!(state.book().cursor().finalized_block, 101);
    state.finalize(100, B256::ZERO).unwrap();
    assert_eq!(state.book().cursor().finalized_block, 101);
    assert_eq!(
        state.rollback_to(100),
        Err(UndoError::BelowFinalized {
            block: 100,
            finalized: 101
        })
    );
    let before = state.book().clone();
    state.rollback_to(101).unwrap();
    assert_eq!(state.book().cursor().block, 101);
    assert_eq!(
        state.book().positions().collect::<Vec<_>>(),
        before.positions().collect::<Vec<_>>()
    );
}

#[derive(Clone, Debug)]
struct Placement {
    pos: u32,
    is_bid: bool,
    tick: u32,
    q: u8,
    amount: u64,
    market: u32,
}

fn placement() -> impl Strategy<Value = Placement> {
    let order = prop_oneof![
        Just((26_250_000u32, 10u8, 10_000_000_000_000_000_000u64)),
        Just((34_200_000, 0, 1_000_000)),
        Just((26_250_000, 0, 1)),
        Just((3_599_999, 0, 1_000_000)),
    ];
    (
        0u32..4,
        any::<bool>(),
        order,
        prop_oneof![9 => Just(2u32), 1 => Just(3u32)],
    )
        .prop_map(|(pos, is_bid, (tick, q, amount), market)| Placement {
            pos,
            is_bid,
            tick,
            q,
            amount,
            market,
        })
}

proptest! {
    /// Spec: STATE 6.3 (apply then undo restores the state); STATE 9.1 (incremental hashes equal a recount);
    /// CONTRIBUTING R10 (a refused block leaves no trace)
    #[test]
    fn random_placements_apply_hash_and_undo(blocks in proptest::collection::vec(proptest::collection::vec(placement(), 0..4), 1..10)) {
        let mut state = seeded();
        let mut applied = vec![(100u64, state.book().clone(), state.hashes())];
        for (i, block) in blocks.iter().enumerate() {
            let number = 101 + u64::try_from(i).unwrap();
            let logs: Vec<RawLog> = block.iter().enumerate().map(|(j, p)| {
                log(u32::try_from(j).unwrap(), placed_word(p.tick, p.is_bid, p.q, U256::from(p.amount), p.pos, 1, p.market))
            }).collect();
            let before = (state.book().clone(), state.hashes());
            match apply(&mut state, number, &logs) {
                Ok(out) => {
                    prop_assert_eq!(out.hashes, state.hashes());
                    applied.push((number, state.book().clone(), state.hashes()));
                }
                Err(_) => prop_assert_eq!((state.book().clone(), state.hashes()), before),
            }
            prop_assert_eq!(state.recompute_hashes(), Ok(state.hashes()));
        }
        while let Some((number, book, hashes)) = applied.pop() {
            state.rollback_to(number).unwrap();
            prop_assert_eq!(state.book(), &book);
            prop_assert_eq!(state.hashes(), hashes);
        }
    }
}
