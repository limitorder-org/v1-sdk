//! The bounds the user confirmed against what the chain enforces (TRANSACTIONS 1, "The bounds each request reads"; 2,
//! what each entry enforces, the bounds derived from the ticks included; 5, check 6; BACKEND_API 3.5), in three parts
//! that the builder (`engine::build`) and the checks before signing (`verify`) both run, each on its own call: the
//! builder on the call it built, the checks on the call they decoded, neither taking the other's word.
//!
//! - [`reads`]: which bounds a request requires, takes when given, or does not read, by its row (BACKEND_API 3.1), and
//!   whether it reads a `recipient`, a `maxFlips`, a `nativeIn`, a `nativeOut`, a `version` and a `release` the user
//!   names. It is the one place that sorts requests for them.
//! - [`enforced`]: what the chain holds of one main call, from its own parameters and the one fact a caller supplies,
//!   an amended order's side. What it can spend is kept per token, the wallet's and the book account's alike.
//! - [`compare`]: every confirmed bound against those. A bound the request requires and the user did not confirm is
//!   missing; one the request does not read, or that the call does not bound, is unenforceable; one the call goes past,
//!   to the unit, is exceeded.
//!
//! `version` is no bound here: it names the version a take fills, held by the market word's tag (TRANSACTIONS 5, check
//! 5), and a request that never takes is refused with one.

mod held;

pub(crate) use held::{
    Held, Spend, Underived, batch_escrows, enforced, escrow, rest_buy_max_in, take_bounds,
};

use alloy_primitives::U256;
use std::collections::BTreeSet;

use crate::protocol::ids::TokenId;
use crate::protocol::intent::{Action, ConfirmedBounds, Fixed, Funding, Illegal, Intent, Row};

/// How a request reads one bound (TRANSACTIONS 1's table).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Read {
    /// A build without it is refused; the checks before signing do not sign.
    Required,
    /// Held when given.
    Optional,
    /// Refused when given, never built or signed as if it were absent.
    Unread,
}

/// The bounds a request reads (TRANSACTIONS 1's table).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Reads {
    /// `limitTick`.
    pub(crate) limit_tick: Read,
    /// `maxIn`.
    pub(crate) max_in: Read,
    /// `minOut`.
    pub(crate) min_out: Read,
    /// `deadline`.
    pub(crate) deadline: Read,
    /// A take's fixed amount: the rounding bound it names is required, the other two unread. None reads no rounding.
    pub(crate) rounding: Option<Fixed>,
}

/// The bounds `intent`'s request reads: TRANSACTIONS 1's table, row by row of BACKEND_API 3.1. What the user names and
/// the request never reads is refused by its name: a `recipient`, a `maxFlips` or native ETH in or out on any but a
/// router row; a `version` among the `confirmed` bounds of a request that never takes, a LIMIT_MAKER too, where a LIMIT
/// GTC may have one whether or not it crosses, which only the view tells; and, without a clone, a `release` on any but a
/// cancel or a claim (through one, `Intent::clone_settlement` holds it to the clone's entry).
pub(crate) fn reads(intent: &Intent, confirmed: &ConfirmedBounds) -> Result<Reads, Illegal> {
    use Read::{Optional, Required, Unread};
    let row = intent.row()?;
    let routed = matches!(row, Row::RouterSwap { .. });
    let takes = routed || matches!(row, Row::BookTake { .. } | Row::LimitGtc);
    let unread = [
        ("recipient", !routed && intent.recipient.is_some()),
        ("maxFlips", !routed && intent.max_flips.is_some()),
        ("nativeIn", !routed && intent.native_in),
        ("nativeOut", !routed && intent.native_out),
        ("version", !takes && confirmed.version.is_some()),
        (
            "release",
            row != Row::Settle && intent.via.is_none() && intent.release.is_some(),
        ),
    ];
    if let Some((parameter, _)) = unread.into_iter().find(|(_, named)| *named) {
        return Err(Illegal { parameter });
    }
    let none = Reads {
        limit_tick: Unread,
        max_in: Unread,
        min_out: Unread,
        deadline: Unread,
        rounding: None,
    };
    Ok(match (row, intent.action) {
        (Row::RouterSwap { .. }, Action::Order { side, amount, .. }) => Reads {
            limit_tick: Required,
            max_in: Required,
            min_out: Required,
            deadline: Optional,
            rounding: Some(Fixed::of(side, amount)),
        },
        (Row::BookTake { .. }, Action::Order { side, amount, .. }) => Reads {
            limit_tick: Required,
            max_in: Optional,
            min_out: Optional,
            rounding: Some(Fixed::of(side, amount)),
            ..none
        },
        (Row::LimitGtc | Row::LimitMaker, _) => Reads {
            limit_tick: Required,
            max_in: Optional,
            ..none
        },
        (Row::Amend, _) => Reads {
            max_in: Required,
            ..none
        },
        (Row::Deposit, _) => Reads {
            max_in: Optional,
            ..none
        },
        (Row::Settle | Row::Ladder | Row::Withdraw, _) => none,
        // `row` gives a take's rows to an order alone.
        (Row::RouterSwap { .. } | Row::BookTake { .. }, _) => {
            return Err(Illegal { parameter: "type" });
        }
    })
}

/// Whether the main call pulls from the wallet, so that its approvals are the SDK's to check (TRANSACTIONS 4): a
/// deposit always, a withdrawal never, a router swap unless it pays native ETH, any other entry unless the book
/// account alone pays (`book_only`). What it may spend is bounded whatever the answer (TRANSACTIONS 1: `maxIn` holds
/// whether or not the build needs an approval).
pub(crate) fn pulls(intent: &Intent) -> bool {
    match intent.action {
        Action::Deposit { .. } => true,
        Action::Withdraw { .. } => false,
        Action::Order { .. }
        | Action::Amend { .. }
        | Action::Cancel { .. }
        | Action::Claim { .. }
        | Action::Ladder { .. } => intent.funding != Funding::BookOnly && !intent.native_in,
    }
}

/// Whether a hard `minOut` on `output` is refused because the token takes a fee on transfer (TRANSACTIONS 2, "Output
/// tokens that take a fee on transfer"): only its nominal amount is enforced. The builder and the checks before signing
/// both ask it, each of the list it was given.
pub(crate) fn fee_on_transfer_refuses(
    output: TokenId,
    min_out: U256,
    fee_on_transfer: &BTreeSet<TokenId>,
) -> bool {
    fee_on_transfer.contains(&output) && !min_out.is_zero()
}

/// A confirmed bound the call does not meet (TRANSACTIONS 1; 5, check 6), named as the request names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Mismatch {
    /// The bounds the request requires that the user did not confirm, every one, in TRANSACTIONS 1's order.
    Missing(Vec<&'static str>),
    /// A bound the user confirmed that the request does not read, or that the call does not bound.
    Unenforceable(&'static str),
    /// A bound the call goes past.
    Exceeded(&'static str),
}

/// Every bound by its name, how the request reads it, and whether the user confirmed it.
fn each(reads: &Reads, confirmed: &ConfirmedBounds) -> [(&'static str, Read, bool); 7] {
    let rounding = |name: &'static str| {
        if reads.rounding.map(Fixed::rounding_bound) == Some(name) {
            Read::Required
        } else {
            Read::Unread
        }
    };
    [
        (
            "limitTick",
            reads.limit_tick,
            confirmed.limit_tick.is_some(),
        ),
        ("maxIn", reads.max_in, confirmed.max_in.is_some()),
        ("minOut", reads.min_out, confirmed.min_out.is_some()),
        ("deadline", reads.deadline, confirmed.deadline.is_some()),
        (
            "maxExtraOut",
            rounding("maxExtraOut"),
            confirmed.max_extra_out.is_some(),
        ),
        (
            "maxUnspent",
            rounding("maxUnspent"),
            confirmed.max_unspent.is_some(),
        ),
        (
            "maxUnsold",
            rounding("maxUnsold"),
            confirmed.max_unsold.is_some(),
        ),
    ]
}

/// The bounds the user confirmed against those the request reads, before anything of the call is read: a bound it
/// does not read, given, is unenforceable, whatever else the request lacks; then a bound it requires, absent, is
/// missing (TRANSACTIONS 1).
pub(crate) fn given(reads: &Reads, confirmed: &ConfirmedBounds) -> Result<(), Mismatch> {
    let bounds = each(reads, confirmed);
    if let Some((name, ..)) = bounds
        .iter()
        .find(|(_, how, set)| *how == Read::Unread && *set)
    {
        return Err(Mismatch::Unenforceable(name));
    }
    let mut missing: Vec<&'static str> = bounds
        .iter()
        .filter(|(_, how, set)| *how == Read::Required && !*set)
        .map(|(name, ..)| *name)
        .collect();
    // A take fills the version the user confirmed (TRANSACTIONS 1: no constraint, yet required of every take).
    if reads.rounding.is_some() && confirmed.version.is_none() {
        missing.push("version");
    }
    if !missing.is_empty() {
        return Err(Mismatch::Missing(missing));
    }
    Ok(())
}

fn within(ok: bool, name: &'static str) -> Result<(), Mismatch> {
    if ok {
        Ok(())
    } else {
        Err(Mismatch::Exceeded(name))
    }
}

/// Every bound `confirmed` holds against what the chain enforces of the call, `held`, as `reads` reads them ([`given`]
/// first): the worst tick within `limitTick` (a buy's at or below it, a sell's at or above it); the most the call can
/// spend at most `maxIn`, which bounds one token, so a call that can spend two has none (TRANSACTIONS 1); the least it
/// receives at least `minOut`; the router's deadline at most the user's; and the rounding BACKEND_API 3.5 names for
/// the take, refused by that bound's name.
pub(crate) fn compare(
    reads: &Reads,
    confirmed: &ConfirmedBounds,
    held: &Held,
) -> Result<(), Mismatch> {
    given(reads, confirmed)?;
    if let Some(limit) = confirmed.limit_tick {
        let (tick, buy) = held.limit.ok_or(Mismatch::Unenforceable("limitTick"))?;
        within(if buy { tick <= limit } else { tick >= limit }, "limitTick")?;
    }
    if let Some(max_in) = confirmed.max_in {
        let spent = held.spend.one().ok_or(Mismatch::Unenforceable("maxIn"))?;
        within(spent <= max_in, "maxIn")?;
    }
    if let Some(min_out) = confirmed.min_out {
        let least = held.min_out.ok_or(Mismatch::Unenforceable("minOut"))?;
        within(least >= min_out, "minOut")?;
    }
    if let Some(deadline) = confirmed.deadline {
        let at = held.deadline.ok_or(Mismatch::Unenforceable("deadline"))?;
        within(at <= deadline, "deadline")?;
    }
    match reads.rounding {
        Some(fixed) => rounding(fixed, confirmed, held),
        None => Ok(()),
    }
}

/// BACKEND_API 3.5's rounding, its bound confirmed ([`given`]): exact out `X ≤ A ≤ X + maxExtraOut` and with FOK
/// `maxLeft ≤ A − X`; a quote buy `A ≤ Q` and with FOK `A − maxLeft ≥ Q − maxUnspent`; a base sell `A ≤ X`, `X − A ≤
/// maxUnsold` and with FOK `maxLeft = 0`.
fn rounding(fixed: Fixed, confirmed: &ConfirmedBounds, held: &Held) -> Result<(), Mismatch> {
    let name = fixed.rounding_bound();
    let take = held.take.ok_or(Mismatch::Unenforceable(name))?;
    let (a, left) = (take.amount, take.max_left);
    let ok = match fixed {
        Fixed::BaseOut(x) | Fixed::QuoteOut(x) => {
            let extra = confirmed
                .max_extra_out
                .ok_or(Mismatch::Missing(vec![name]))?;
            // a ≥ x is checked before each difference.
            a >= x && a.saturating_sub(x) <= extra && (!take.fok || left <= a.saturating_sub(x))
        }
        Fixed::QuoteIn(q) => {
            let unspent = confirmed.max_unspent.ok_or(Mismatch::Missing(vec![name]))?;
            // Clamps at 0: a tolerance past A, or an unspent bound past Q, asks less, never more.
            a <= q && (!take.fok || a.saturating_sub(left) >= q.saturating_sub(unspent))
        }
        Fixed::BaseIn(x) => {
            let unsold = confirmed.max_unsold.ok_or(Mismatch::Missing(vec![name]))?;
            // a ≤ x is checked before the difference.
            a <= x && x.saturating_sub(a) <= unsold && (!take.fok || left.is_zero())
        }
    };
    within(ok, name)
}

#[cfg(test)]
mod tests;
