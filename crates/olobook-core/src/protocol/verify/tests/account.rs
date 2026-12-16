//! TRANSACTIONS 5 on deposits and withdrawals (TRANSACTIONS 2, "Deposits and withdrawals"): checks 2 (the book, or the
//! user's own clone through `via`), 3 (value 0), 4 (a deposit's `deposit` or `depositToBook`, a withdrawal's
//! `withdraw`; never `withdrawTo` or a stream), 5 (the token and exactly the amount), 8 (a deposit's one group, to the
//! book or the clone, at most the amount; a withdrawal's none).

use super::*;
use crate::protocol::ops_stream::{Op, OpsStream};

const AMOUNT: u64 = 1_000;

fn account(action: Action, via: Option<Address>) -> Intent {
    Intent {
        via,
        ..intent(action, Funding::Wallet)
    }
}

fn deposit(via: Option<Address>) -> Intent {
    account(
        Action::Deposit {
            token: QUOTE,
            amount: u(AMOUNT),
        },
        via,
    )
}

fn withdraw(via: Option<Address>) -> Intent {
    account(
        Action::Withdraw {
            token: QUOTE,
            amount: u(AMOUNT),
        },
        via,
    )
}

fn book_call(call: BookCall) -> UnsignedTx {
    tx(TxKind::Main, BOOK, &Call::Book(call))
}

fn clone_call(call: BrokerCall) -> UnsignedTx {
    tx(TxKind::Main, CLONE, &Call::Broker(call))
}

fn param(field: &'static str) -> Result<Verified, Refusal> {
    Err(Refusal::Param {
        field,
        nested: None,
    })
}

const NOT_ALLOWED: Result<Verified, Refusal> =
    Err(Refusal::Entry("an entry the intent does not allow"));

/// Spec: TRANSACTIONS 5 (check 4: a deposit intent allows the book's `deposit` without a clone and the clone's
/// `depositToBook` through `via`; check 5: the token and exactly the amount; check 8: one group of its token to the book
/// or the clone, at most the amount, all ones when unlimited); TRANSACTIONS 4 (a deposit's need is its amount)
#[test]
fn a_deposit_is_its_entry_with_its_token_and_amount() {
    let none = ConfirmedBounds::default();
    let (token, amount) = (QUOTE, u(AMOUNT));
    let main = book_call(BookCall::Deposit { token, amount });
    let ok = check(
        &deposit(None),
        &none,
        &[approve(QUOTE, BOOK, amount), main.clone()],
    )
    .unwrap();
    let need = Need {
        token: QUOTE,
        spender: BOOK,
        amount,
    };
    assert_eq!(ok.needs, vec![need]);
    assert!(check(&deposit(None), &none, std::slice::from_ref(&main)).is_ok());
    let unlimited = Intent {
        approval: ApprovalMode::Unlimited,
        ..deposit(None)
    };
    assert!(
        check(
            &unlimited,
            &none,
            &[approve(QUOTE, BOOK, U256::MAX), main.clone()]
        )
        .is_ok()
    );
    let through = clone_call(BrokerCall::DepositToBook { token, amount });
    assert!(
        check(
            &deposit(Some(CLONE)),
            &none,
            &[approve(QUOTE, CLONE, amount), through.clone()]
        )
        .is_ok()
    );
    let other_token = book_call(BookCall::Deposit {
        token: BASE,
        amount,
    });
    assert_eq!(check(&deposit(None), &none, &[other_token]), param("token"));
    for wrong in [AMOUNT - 1, AMOUNT + 1] {
        let off = book_call(BookCall::Deposit {
            token,
            amount: u(wrong),
        });
        assert_eq!(
            check(&deposit(None), &none, &[off]),
            param("amount"),
            "amount {wrong}"
        );
    }
    assert_eq!(
        check(
            &deposit(None),
            &none,
            &[book_call(BookCall::Withdraw { token, amount })]
        ),
        NOT_ALLOWED
    );
    let to = Address::repeat_byte(0x66);
    let paid_away = book_call(BookCall::WithdrawTo { token, amount, to });
    assert_eq!(check(&deposit(None), &none, &[paid_away]), NOT_ALLOWED);
    let stream = OpsStream {
        header: Vec::new(),
        ops: vec![Op::Deposit {
            token_id: TokenId(2),
            amount,
        }],
    };
    let multicall = book_call(BookCall::Multicall {
        settle: 0x02,
        stream,
    });
    assert_eq!(check(&deposit(None), &none, &[multicall]), NOT_ALLOWED);
    assert_eq!(check(&deposit(Some(CLONE)), &none, &[main]), NOT_ALLOWED);
}

/// Spec: TRANSACTIONS 5 (check 2: the book, or the user's own clone through `via`; check 3: value 0; check 8: a group
/// of the deposit's token to its entry's target, at most its amount)
#[test]
fn a_deposits_target_value_and_approval() {
    let none = ConfirmedBounds::default();
    let (token, amount) = (QUOTE, u(AMOUNT));
    let main = book_call(BookCall::Deposit { token, amount });
    let through = clone_call(BrokerCall::DepositToBook { token, amount });
    assert_eq!(
        check(&deposit(None), &none, std::slice::from_ref(&through)),
        Err(Refusal::Target { index: 0 })
    );
    let mut valued = main.clone();
    valued.value = u(1);
    assert_eq!(
        check(&deposit(None), &none, &[valued]),
        Err(Refusal::Value { index: 0 })
    );
    let over = approve(QUOTE, BOOK, amount + u(1));
    assert_eq!(
        check(&deposit(None), &none, &[over, main.clone()]),
        Err(Refusal::Approval("amount"))
    );
    let to_clone = approve(QUOTE, CLONE, amount);
    assert_eq!(
        check(&deposit(None), &none, &[to_clone, main.clone()]),
        Err(Refusal::Approval("spender"))
    );
    let to_book = approve(QUOTE, BOOK, amount);
    assert_eq!(
        check(&deposit(Some(CLONE)), &none, &[to_book, through]),
        Err(Refusal::Approval("spender"))
    );
    let other = approve(BASE, BOOK, amount);
    assert_eq!(
        check(&deposit(None), &none, &[other, main.clone()]),
        Err(Refusal::Approval("a token the main does not pay"))
    );
    let twice = approve(QUOTE, BOOK, amount);
    assert_eq!(
        check(&deposit(None), &none, &[twice.clone(), twice, main]),
        Err(Refusal::Shape("a token twice"))
    );
}

/// Spec: TRANSACTIONS 5 (check 4: a withdrawal intent allows the book's `withdraw` without a clone and the clone's
/// `withdraw` through `via`, never `withdrawTo`; check 5: the token and exactly the amount; check 8: it pulls nothing,
/// so it has no group; check 2: the clone only through `via`)
#[test]
fn a_withdrawal_is_its_entry_and_has_no_approval() {
    let none = ConfirmedBounds::default();
    let (token, amount) = (QUOTE, u(AMOUNT));
    let main = book_call(BookCall::Withdraw { token, amount });
    assert_eq!(
        check(&withdraw(None), &none, std::slice::from_ref(&main)).map(|v| v.needs),
        Ok(vec![])
    );
    let through = clone_call(BrokerCall::Withdraw { token, amount });
    assert!(
        check(
            &withdraw(Some(CLONE)),
            &none,
            std::slice::from_ref(&through)
        )
        .is_ok()
    );
    assert_eq!(
        check(
            &withdraw(None),
            &none,
            &[approve(QUOTE, BOOK, amount), main.clone()]
        ),
        Err(Refusal::Approval("a token the main does not pay"))
    );
    let to = Address::repeat_byte(0x66);
    let paid_away = book_call(BookCall::WithdrawTo { token, amount, to });
    assert_eq!(check(&withdraw(None), &none, &[paid_away]), NOT_ALLOWED);
    assert_eq!(
        check(
            &withdraw(None),
            &none,
            &[book_call(BookCall::Deposit { token, amount })]
        ),
        NOT_ALLOWED
    );
    let other_token = book_call(BookCall::Withdraw {
        token: BASE,
        amount,
    });
    assert_eq!(
        check(&withdraw(None), &none, &[other_token]),
        param("token")
    );
    let more = book_call(BookCall::Withdraw {
        token,
        amount: u(AMOUNT + 1),
    });
    assert_eq!(check(&withdraw(None), &none, &[more]), param("amount"));
    assert_eq!(
        check(&withdraw(None), &none, &[through]),
        Err(Refusal::Target { index: 0 })
    );
    assert_eq!(check(&withdraw(Some(CLONE)), &none, &[main]), NOT_ALLOWED);
}
