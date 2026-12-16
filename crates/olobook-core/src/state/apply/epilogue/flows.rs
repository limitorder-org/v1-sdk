//! A router take's flows (EVENTS.md 7.3): who paid its input and where its output went, read back from the
//! transaction's Transfers of a value above 0 just before it, and whether they are known.

use alloy_primitives::Address;

use crate::protocol::events::Transfer;
use crate::state::apply::context::{Settle, TxEntry};
use crate::state::apply::epilogue::calls::take_amounts;

/// A router take's `in_from`, `out_to` and `flows_known`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Flows {
    pub(crate) in_from: Option<Address>,
    pub(crate) out_to: Option<Address>,
    pub(crate) known: bool,
}

/// The flows of the take at `entries[take]` (EVENTS.md 7.3, "A take's flows"); `None` when it is no take.
pub(crate) fn flows(entries: &[TxEntry], book: Address, take: usize) -> Option<Flows> {
    let TxEntry::Book(call) = entries.get(take)? else {
        return None;
    };
    let (input, output, paid, got) = take_amounts(call)?;
    let before = entries.get(..take)?;
    // L's previous book log, and W(L): the Transfers above 0 after it (from the transaction's start without one); a
    // Transfer of value 0 is no book call's (EVENTS.md 7.3, "Transfers of value 0").
    let previous = before
        .iter()
        .rposition(|entry| matches!(entry, TxEntry::Book(_)));
    let from = previous.map_or(Some(0), |at| at.checked_add(1))?;
    let window: Vec<&Transfer> = before
        .get(from..)?
        .iter()
        .filter_map(|entry| match entry {
            TxEntry::Transfer { transfer, .. } if !transfer.value.is_zero() => Some(transfer),
            TxEntry::Transfer { .. } | TxEntry::Book(_) => None,
        })
        .collect();
    // L's previous book log settles after it when post-settle, or when a Take or Placed whose caller is not the router
    // (a multicall TAKE op's: EVENTS.md 7.3, "A multicall TAKE op"); L is the router's, so its caller is the router.
    let post = previous
        .and_then(|at| before.get(at))
        .is_some_and(|entry| match entry {
            TxEntry::Book(prev) => {
                prev.settle == Settle::Post || (prev.deferrable && prev.caller != call.caller)
            }
            TxEntry::Transfer { .. } => false,
        });
    // 1. Output: the last Transfer, book → x of the output token, value got.
    let out = window
        .last()
        .filter(|t| t.from == book && t.token == output && t.value == got);
    // 2. Input: the Transfer before that one (the last when 1 matched none), y → book of the input token, value paid.
    let candidate = if out.is_some() {
        window.len().checked_sub(2).and_then(|at| window.get(at))
    } else {
        window.last()
    };
    let into = candidate.filter(|t| t.to == book && t.token == input && t.value == paid);
    // 3. Known.
    let matched = [out.is_some(), into.is_some()]
        .into_iter()
        .filter(|m| *m)
        .count();
    let known = if post {
        out.is_some() && into.is_some()
    } else {
        matched == window.len()
    };
    Some(if known {
        Flows {
            in_from: into.map(|t| t.from),
            out_to: out.map(|t| t.to),
            known,
        }
    } else {
        Flows {
            in_from: None,
            out_to: None,
            known,
        }
    })
}
