//! TRANSACTIONS 5 on deposits and withdrawals (TRANSACTIONS 2, "Deposits and withdrawals"): check 4, a deposit intent
//! allows only the book's `deposit` (no clone) or the clone's `depositToBook` (through `via`), a withdrawal only the
//! book's `withdraw` or the clone's `withdraw`, so `withdrawTo`, a stream's DEPOSIT or WITHDRAW op and every other
//! entry are refused; check 5, the token the intent's and the amount exactly the intent's. Checks 2 and 3 are the
//! response's (the book, or the user's own clone; value 0). Check 7 has no recipient to read: the book's `withdraw`
//! pays `msg.sender`, held to `from` by check 1, and the clone's pays its `owner()`, held to `from` by check 2. For
//! check 8 a deposit pulls `amount` of its token from the wallet, to the book or the clone; a withdrawal pulls nothing,
//! so it has no approval group.

use alloy_primitives::{Address, U256};

use super::Refusal;
use crate::protocol::calls::{BookCall, BrokerCall, Call};
use crate::protocol::intent::Intent;

fn param(field: &'static str) -> Refusal {
    Refusal::Param {
        field,
        nested: None,
    }
}

/// The entry's token and amount, none for an entry the intent does not allow, held to the intent's.
fn named(entry: Option<(Address, U256)>, asked: (Address, U256)) -> Result<(), Refusal> {
    let (token, amount) = entry.ok_or(Refusal::Entry("an entry the intent does not allow"))?;
    if token != asked.0 {
        return Err(param("token"));
    }
    if amount != asked.1 {
        return Err(param("amount"));
    }
    Ok(())
}

/// A deposit of `asked`: the book's `deposit` without a clone, the clone's `depositToBook` through one; it pulls the
/// amount of its token (`enforce`).
pub(super) fn deposit(intent: &Intent, call: &Call, asked: (Address, U256)) -> Result<(), Refusal> {
    let entry = match (call, intent.via) {
        (Call::Book(BookCall::Deposit { token, amount }), None)
        | (Call::Broker(BrokerCall::DepositToBook { token, amount }), Some(_)) => {
            Some((*token, *amount))
        }
        (
            Call::Book(_)
            | Call::Broker(_)
            | Call::Router(_)
            | Call::Strategy(_)
            | Call::Approve { .. },
            _,
        ) => None,
    };
    named(entry, asked)
}

/// A withdrawal of `asked`: the book's `withdraw` without a clone, the clone's `withdraw` through one; it pulls nothing.
pub(super) fn withdraw(
    intent: &Intent,
    call: &Call,
    asked: (Address, U256),
) -> Result<(), Refusal> {
    let entry = match (call, intent.via) {
        (Call::Book(BookCall::Withdraw { token, amount }), None)
        | (Call::Broker(BrokerCall::Withdraw { token, amount }), Some(_)) => {
            Some((*token, *amount))
        }
        (
            Call::Book(_)
            | Call::Broker(_)
            | Call::Router(_)
            | Call::Strategy(_)
            | Call::Approve { .. },
            _,
        ) => None,
    };
    named(entry, asked)
}
