//! Deposits and withdrawals built (TRANSACTIONS 2, "Deposits and withdrawals", 4; BACKEND_API 3.6) on OLO_INDEXING 6's
//! worked market: tokens 1 (base) and 2 (quote) registered by its listing.

use alloy_primitives::{Address, U256};
use std::collections::BTreeSet;

use crate::engine::build::{BuildContext, BuildError, Enforced, Need, build};
use crate::engine::fixtures::*;
use crate::engine::gas::GasPrices;
use crate::engine::overlay::Overlay;
use crate::protocol::calls::{BookCall, BrokerCall, Call};
use crate::protocol::ids::{MarketId, TokenId};
use crate::protocol::intent::{Action, ApprovalMode, ConfirmedBounds, Funding, Illegal, Intent};
use crate::state::test_support::logs::*;

const CLONE: Address = Address::repeat_byte(0xc1);

fn ctx() -> BuildContext {
    BuildContext {
        book: book(),
        router: Address::repeat_byte(0x77),
        weth: None,
        fee_on_transfer: BTreeSet::new(),
        seed: 9,
        gas: GasPrices::default(),
    }
}

fn intent(action: Action, via: Option<Address>) -> Intent {
    Intent {
        chain_id: 56,
        from: alice(),
        market: MarketId(0),
        action,
        funding: Funding::Wallet,
        via,
        release: None,
        approval: ApprovalMode::Exact,
        native_in: false,
        native_out: false,
        recipient: None,
        max_flips: None,
    }
}

fn deposit(amount: U256) -> Action {
    Action::Deposit {
        token: quote_token(),
        amount,
    }
}

fn withdraw(amount: U256) -> Action {
    Action::Withdraw {
        token: quote_token(),
        amount,
    }
}

fn refused(parameter: &'static str) -> BuildError {
    BuildError::Illegal(Illegal { parameter })
}

/// Spec: TRANSACTIONS 2 ("Deposits and withdrawals": the book's `deposit(token, amount)`, the clone's
/// `depositToBook(token, amount)` through `via`), 4 (a deposit's spender is the book, the clone through `via`; its need
/// `amount`); BACKEND_API 3.6 (a deposit's `enforced.maxIn` is its amount); OLO_INDEXING 1.3 (the quote token is id 2)
#[test]
fn a_deposit_is_the_books_or_the_clones_entry_and_needs_its_amount() {
    let chain = worked();
    let view = Overlay::new(&chain.state);
    let none = ConfirmedBounds::default();
    let amount = U256::from(1_000u64);
    let b = build(&view, &intent(deposit(amount), None), &none, &ctx()).unwrap();
    let token = quote_token();
    assert_eq!(b.main, Call::Book(BookCall::Deposit { token, amount }));
    assert_eq!((b.to, b.value), (book(), U256::ZERO));
    let need = |spender| Need {
        token: TokenId(2),
        spender,
        amount,
    };
    assert_eq!(b.needs, vec![need(book())]);
    let enforced = Enforced {
        max_in: Some(amount),
        ..Enforced::default()
    };
    assert_eq!(b.enforced, enforced);
    let c = build(&view, &intent(deposit(amount), Some(CLONE)), &none, &ctx()).unwrap();
    assert_eq!(
        c.main,
        Call::Broker(BrokerCall::DepositToBook { token, amount })
    );
    assert_eq!((c.to, c.needs), (CLONE, vec![need(CLONE)]));
}

/// Spec: TRANSACTIONS 2 ("Deposits and withdrawals": the book's `withdraw(token, amount)`, paid to the caller; the
/// clone's `withdraw(token, amount)`, paid to its owner; a withdrawal pulls nothing), 4 (no approval)
#[test]
fn a_withdrawal_is_the_books_or_the_clones_entry_and_needs_nothing() {
    let chain = worked();
    let view = Overlay::new(&chain.state);
    let none = ConfirmedBounds::default();
    let (token, amount) = (quote_token(), U256::from(1_000u64));
    let b = build(&view, &intent(withdraw(amount), None), &none, &ctx()).unwrap();
    assert_eq!(b.main, Call::Book(BookCall::Withdraw { token, amount }));
    assert_eq!((b.to, b.needs.len()), (book(), 0));
    let c = build(&view, &intent(withdraw(amount), Some(CLONE)), &none, &ctx()).unwrap();
    assert_eq!(c.main, Call::Broker(BrokerCall::Withdraw { token, amount }));
    assert_eq!((c.to, c.needs.len()), (CLONE, 0));
}

/// Spec: TRANSACTIONS 2 ("Deposits and withdrawals": refused before the chain refuses them, -1100 naming `token` or
/// `amount`: a token the book never registered, UnknownToken; an amount of 0, ZeroSize; a deposit past 2^255 − 1, or
/// through a clone of 2^128 or more, AmountOverflow); v1-core `OloBookAssets._deposit`, v1-periphery
/// `Broker.depositToBook`
#[test]
fn what_the_chain_refuses_is_not_built() {
    let chain = worked();
    let view = Overlay::new(&chain.state);
    let none = ConfirmedBounds::default();
    let run =
        |action, via| build(&view, &intent(action, via), &none, &ctx()).map(|b| b.needs.len());
    let stranger = Action::Deposit {
        token: Address::repeat_byte(0x99),
        amount: U256::from(1u8),
    };
    assert_eq!(run(stranger, None), Err(refused("token")));
    let stranger = Action::Withdraw {
        token: Address::repeat_byte(0x99),
        amount: U256::from(1u8),
    };
    assert_eq!(run(stranger, None), Err(refused("token")));
    assert_eq!(run(deposit(U256::ZERO), None), Err(refused("amount")));
    assert_eq!(
        run(withdraw(U256::ZERO), Some(CLONE)),
        Err(refused("amount"))
    );
    let account_most = (U256::from(1u8) << 255usize) - U256::from(1u8);
    assert_eq!(run(deposit(account_most), None), Ok(1));
    assert_eq!(
        run(deposit(account_most + U256::from(1u8)), None),
        Err(refused("amount"))
    );
    let op_most = (U256::from(1u8) << 128usize) - U256::from(1u8);
    assert_eq!(run(deposit(op_most), Some(CLONE)), Ok(1));
    assert_eq!(
        run(deposit(op_most + U256::from(1u8)), Some(CLONE)),
        Err(refused("amount"))
    );
}

/// Spec: TRANSACTIONS 2 ("Deposits and withdrawals": builders always name an amount below 2^256 − 1, so exactly
/// `amount` leaves the account; a clone's `withdraw` of 2^256 − 1 moves its whole balance, and the book's `withdraw`
/// cannot pay more than an account's 2^255 − 1)
#[test]
fn a_withdrawal_of_two_to_the_256_minus_one_is_not_built() {
    let chain = worked();
    let view = Overlay::new(&chain.state);
    let none = ConfirmedBounds::default();
    let run = |action, via| build(&view, &intent(action, via), &none, &ctx()).map(|b| b.main);
    assert_eq!(run(withdraw(U256::MAX), None), Err(refused("amount")));
    assert_eq!(
        run(withdraw(U256::MAX), Some(CLONE)),
        Err(refused("amount"))
    );
    let (token, amount) = (quote_token(), U256::MAX - U256::from(1u8));
    assert_eq!(
        run(withdraw(amount), Some(CLONE)),
        Ok(Call::Broker(BrokerCall::Withdraw { token, amount }))
    );
}
