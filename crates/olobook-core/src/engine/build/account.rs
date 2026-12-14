//! Deposits and withdrawals (TRANSACTIONS 2, "Deposits and withdrawals", and 4; BACKEND_API 3.6, `POST
//! account/deposit/build` and `POST account/withdraw/build`): a deposit is the book's `deposit(token, amount)`, or
//! through the user's clone its `depositToBook(token, amount)`, pulling exactly `amount` from the wallet, so it needs
//! an approval of `amount` to the book or the clone; a withdrawal is the book's `withdraw(token, amount)`, paid to the
//! caller, or the clone's `withdraw(token, amount)`, paid to its owner through the book's `withdrawTo`, and pulls
//! nothing. Neither has a settle flag, a deadline or a market. Refused before the chain would refuse them: a token the
//! book never registered (UnknownToken), an amount of 0 (ZeroSize), a deposit past 2^255 − 1, or through a clone of
//! 2^128 or more (AmountOverflow; v1-core `OloBookAssets._deposit`, v1-periphery `Broker.depositToBook`).

use alloy_primitives::{Address, U256};

use super::{Build, BuildContext, BuildError, Enforced, Estimated, Need};
use crate::engine::overlay::Overlay;
use crate::protocol::calls::{BookCall, BrokerCall, Call};
use crate::protocol::ids::TokenId;
use crate::protocol::intent::{Illegal, Intent};

/// The most an account holds, 2^255 − 1 (core `AccountLib.AMOUNT_MASK`).
const ACCOUNT_LIMIT: U256 = U256::from_limbs([u64::MAX, u64::MAX, u64::MAX, u64::MAX >> 1]);
/// A clone's DEPOSIT op carries 128 bits.
const CLONE_DEPOSIT_LIMIT: U256 = U256::from_limbs([u64::MAX, u64::MAX, 0, 0]);

fn illegal(parameter: &'static str) -> BuildError {
    BuildError::Illegal(Illegal { parameter })
}

/// The registry id of `token`, refused when the book never registered it (UnknownToken).
fn token_id(view: &Overlay<'_>, token: Address) -> Result<TokenId, BuildError> {
    view.state()
        .book()
        .tokens()
        .find(|(_, t)| t.address == token)
        .map(|(id, _)| *id)
        .ok_or(illegal("token"))
}

/// A deposit of `amount` of `token`: its entry, and its need of `amount` to the entry's target.
pub(super) fn deposit(
    view: &Overlay<'_>,
    intent: &Intent,
    ctx: &BuildContext,
    order: (Address, U256),
) -> Result<Build, BuildError> {
    let (token, amount) = order;
    let id = token_id(view, token)?;
    let limit = if intent.via.is_some() {
        CLONE_DEPOSIT_LIMIT
    } else {
        ACCOUNT_LIMIT
    };
    if amount.is_zero() || amount > limit {
        return Err(illegal("amount"));
    }
    let (main, to) = match intent.via {
        None => (Call::Book(BookCall::Deposit { token, amount }), ctx.book),
        Some(clone) => (
            Call::Broker(BrokerCall::DepositToBook { token, amount }),
            clone,
        ),
    };
    Ok(Build {
        main,
        to,
        value: U256::ZERO,
        needs: vec![Need {
            token: id,
            spender: to,
            amount,
        }],
        enforced: Enforced {
            max_in: Some(amount),
            ..Enforced::default()
        },
        estimated: Estimated::default(),
    })
}

/// A withdrawal of `amount` of `token`: its entry; it pulls nothing.
pub(super) fn withdraw(
    view: &Overlay<'_>,
    intent: &Intent,
    ctx: &BuildContext,
    order: (Address, U256),
) -> Result<Build, BuildError> {
    let (token, amount) = order;
    token_id(view, token)?;
    // TRANSACTIONS 2: builders always name an amount below 2^256 − 1, so exactly `amount` leaves the account; a
    // clone's `withdraw` reads 2^256 − 1 as its whole balance, and the book's can never pay it.
    if amount.is_zero() || amount == U256::MAX {
        return Err(illegal("amount"));
    }
    let (main, to) = match intent.via {
        None => (Call::Book(BookCall::Withdraw { token, amount }), ctx.book),
        Some(clone) => (Call::Broker(BrokerCall::Withdraw { token, amount }), clone),
    };
    Ok(Build {
        main,
        to,
        value: U256::ZERO,
        needs: Vec::new(),
        enforced: Enforced::default(),
        estimated: Estimated::default(),
    })
}

#[cfg(test)]
mod tests;
