//! TRANSACTIONS 5, check 6, on calldata a backend changed within everything else the checks hold (the entry, the
//! market word, the side, the mode, every tick within the limit): the bounds recomputed from the calldata, never from
//! what a response says it enforces.

use super::*;

/// A book take of the OLO_ROUTER recipe's exact-out buy (B' = 1,120,000, FOK maxLeft 9,000) from the book account,
/// its list's one entry at `tick`.
fn book_take_at(tick: u32) -> Vec<UnsignedTx> {
    let p = TakeParams {
        tag: current(),
        ..recipe_swap().take
    };
    let op = MarketOp::Take {
        k: k(),
        list: list(&[(1, tick)]),
        p,
    };
    vec![tx(TxKind::Main, BOOK, &Call::Book(BookCall::Op(op)))]
}

/// Spec: TRANSACTIONS 5 (check 6: the most the main can spend, the wallet's and the book account's alike, at most
/// maxIn, recomputed from the calldata), 2 (a book take's maxIn the ticks' bound `ceil(A × P) + ceil(A × P × f)`: at
/// P 2.34567, 1,120,000 × 2.34567 = 2,627,150.4 up 2,627,151 and its fee 131.36 up 132, so 2,627,283; at P 2.34667,
/// 2,628,270.4 up 2,628,271 and 131.41 up 132, so 2,628,403), 1 (`book_only` too)
#[test]
fn a_worse_entry_within_the_limit_passes_no_confirmed_max_in() {
    let take = intent(buy_quantity(1_111_000), Funding::BookOnly);
    let confirmed = ConfirmedBounds {
        limit_tick: Some(Tick(ASK + 100)),
        max_in: Some(u(2_627_283)),
        min_out: Some(u(1_111_000)),
        deadline: None,
        ..take_bounds()
    };
    assert!(check(&take, &confirmed, &book_take_at(ASK)).is_ok());
    assert_eq!(
        check(&take, &confirmed, &book_take_at(ASK + 100)).map(|_| ()),
        Err(Refusal::Bound { which: "maxIn" })
    );
    let enough = ConfirmedBounds {
        max_in: Some(u(2_628_403)),
        ..confirmed
    };
    assert!(check(&take, &enough, &book_take_at(ASK + 100)).is_ok());
}

/// Spec: TRANSACTIONS 5 (check 6: a bound the user confirmed that the request does not read means it does not sign:
/// a deadline on a book take, whose entry has none), 1 ("—"), 3 ("Deadline")
#[test]
fn a_deadline_on_a_book_take_is_not_signed() {
    let take = intent(buy_quantity(1_111_000), Funding::BookOnly);
    let no_deadline = ConfirmedBounds {
        deadline: None,
        ..take_bounds()
    };
    assert!(check(&take, &no_deadline, &book_take_at(ASK)).is_ok());
    assert_eq!(
        check(&take, &take_bounds(), &book_take_at(ASK)).map(|_| ()),
        Err(Refusal::Bound { which: "deadline" })
    );
}
