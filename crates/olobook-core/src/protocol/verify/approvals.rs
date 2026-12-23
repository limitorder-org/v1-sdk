//! The response's shape and check 8 (TRANSACTIONS 4, 5; BACKEND_API 3.6): for each
//! token the main pulls from the user's wallet, a group `[approve_reset?, approve]`, the base token's group before the
//! quote token's, then the main, last. A token whose allowance already covers its need has no group, and a token the
//! main does not pull from the wallet has none either. Each group is held to its own token's need: refused when its
//! token is not one the main pulls, when a token has two groups, when the groups are out of order, or when any one
//! group does not match its need, whatever the other group is.

use alloy_primitives::{Address, U256};

use super::{Facts, Need, Refusal, TxKind, UnsignedTx};
use crate::protocol::calls::{Call, Target, decode_call};
use crate::protocol::intent::{ApprovalMode, Intent};

/// The shape's message: what a response must be.
const SHAPE: &str = "not [(approve_reset?, approve) per token, main]";

/// One token's group: the index of its reset, if any, and of its approve.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Group {
    reset: Option<usize>,
    approve: usize,
}

/// The whole response first (TRANSACTIONS 5): one main, last; before it only groups, each an `approve` with at most
/// an `approve_reset` right before it.
fn groups(txs: &[UnsignedTx]) -> Result<Vec<Group>, Refusal> {
    let Some((main, before)) = txs.split_last() else {
        return Err(Refusal::Shape(SHAPE));
    };
    if main.kind != TxKind::Main {
        return Err(Refusal::Shape(SHAPE));
    }
    let mut out = Vec::new();
    let mut at = 0usize;
    while let Some(tx) = before.get(at) {
        // `at` indexes `before`: below its length, no sum saturates.
        let next = at.saturating_add(1);
        match tx.kind {
            TxKind::Approve => {
                out.push(Group {
                    reset: None,
                    approve: at,
                });
                at = next;
            }
            TxKind::ApproveReset => {
                if before.get(next).map(|t| t.kind) != Some(TxKind::Approve) {
                    return Err(Refusal::Shape(SHAPE));
                }
                out.push(Group {
                    reset: Some(at),
                    approve: next,
                });
                // Past the reset and its approve: two below the length.
                at = next.saturating_add(1);
            }
            TxKind::Main => return Err(Refusal::Shape("a second main")),
        }
    }
    Ok(out)
}

/// The response's shape alone, before any transaction is decoded.
pub(super) fn shape(txs: &[UnsignedTx]) -> Result<(), Refusal> {
    groups(txs).map(|_| ())
}

/// An approve's spender and amount, the transaction valueless.
fn approve_of(index: usize, tx: &UnsignedTx) -> Result<(Address, U256), Refusal> {
    if !tx.value.is_zero() {
        return Err(Refusal::Value { index });
    }
    match decode_call(Target::Token, &tx.data).map_err(|error| Refusal::Decode { index, error })? {
        Call::Approve { spender, amount } => Ok((spender, amount)),
        Call::Book(_) | Call::Router(_) | Call::Broker(_) | Call::Strategy(_) => {
            Err(Refusal::Approval("not an approve"))
        }
    }
}

/// Check 8 on every group: its token one the main pulls from the wallet, each token once, the base token's group
/// first; its approve to the token's own address, to the main's target, at most the need (all ones only when the user
/// asked for unlimited, TRANSACTIONS 4); its reset, when it has one, of the same token and spender, amount 0.
pub(super) fn approvals(
    intent: &Intent,
    facts: &Facts,
    txs: &[UnsignedTx],
    needs: &[Need],
) -> Result<(), Refusal> {
    let mut last: Option<bool> = None;
    for group in groups(txs)? {
        let tx = txs.get(group.approve).ok_or(Refusal::Shape(SHAPE))?;
        let (spender, amount) = approve_of(group.approve, tx)?;
        let need = needs
            .iter()
            .find(|n| n.token == tx.to)
            .ok_or(Refusal::Approval("a token the main does not pay"))?;
        // The main pulls its market's base or quote token: false orders the base first.
        let quote = tx.to != facts.market.base_address;
        match last {
            Some(seen) if seen == quote => return Err(Refusal::Shape("a token twice")),
            Some(seen) if seen && !quote => return Err(Refusal::Shape("the groups' order")),
            Some(_) | None => last = Some(quote),
        }
        if spender != need.spender {
            return Err(Refusal::Approval("spender"));
        }
        let unlimited = intent.approval == ApprovalMode::Unlimited && amount == U256::MAX;
        if amount > need.amount && !unlimited {
            return Err(Refusal::Approval("amount"));
        }
        if let Some(index) = group.reset {
            let reset = txs.get(index).ok_or(Refusal::Shape(SHAPE))?;
            let (reset_spender, reset_amount) = approve_of(index, reset)?;
            if reset.to != tx.to || reset_spender != spender || !reset_amount.is_zero() {
                return Err(Refusal::Approval("reset"));
            }
        }
    }
    Ok(())
}
