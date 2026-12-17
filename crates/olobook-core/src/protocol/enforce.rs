//! The bounds the user confirmed against what the chain enforces (TRANSACTIONS 1, "The bounds each request reads"; 2,
//! what each entry enforces, the bounds derived from the ticks included; 5, check 6; BACKEND_API 3.5), in three parts
//! that the builder (`engine::build`) and the checks before signing (`verify`) both run, each on its own call: the
//! builder on the call it built, the checks on the call they decoded, neither taking the other's word.
//!
//! - [`reads`]: which bounds a request requires, takes when given, or does not read, by its row (BACKEND_API 3.1). It is
//!   the one place that sorts requests for their bounds.
//! - [`enforced`]: what the chain holds of one main call, from its own parameters and the one fact a caller supplies,
//!   an amended order's side. What it can spend is kept per token, the wallet's and the book account's alike.
//! - [`compare`]: every confirmed bound against those. A bound the request requires and the user did not confirm is
//!   missing; one the request does not read, or that the call does not bound, is unenforceable; one the call goes past,
//!   to the unit, is exceeded.
//!
//! `version` is no bound here: it names the version a take fills, held by the market word's tag (TRANSACTIONS 5, check
//! 5).

mod held;

pub(crate) use held::{Held, Spend, Underived, enforced, take_bounds};

use alloy_primitives::U256;

use crate::protocol::intent::{
    Action, Amount, ConfirmedBounds, Funding, Illegal, Intent, Row, Side,
};

/// How a request reads one bound (TRANSACTIONS 1's table).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Read {
    /// A build without it is a preview; the checks before signing do not sign.
    Required,
    /// Held when given.
    Optional,
    /// Refused when given, never built or signed as if it were absent.
    Unread,
}

/// The amount a take fixes, and so the one rounding bound it reads (BACKEND_API 3.2, 3.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Fixed {
    /// A sell of `quantity`: exact in, maxUnsold.
    BaseIn(U256),
    /// A buy of `quantity`: exact out, maxExtraOut.
    BaseOut(U256),
    /// A buy for `quoteOrderQty`: exact in, maxUnspent.
    QuoteIn(U256),
    /// A sell for `quoteOrderQty`: exact out, maxExtraOut.
    QuoteOut(U256),
}

impl Fixed {
    /// The amount a request of `side` fixes.
    pub(crate) fn of(side: Side, amount: Amount) -> Self {
        match (side, amount) {
            (Side::Buy, Amount::Quantity(x)) => Self::BaseOut(x),
            (Side::Buy, Amount::QuoteOrderQty(q)) => Self::QuoteIn(q),
            (Side::Sell, Amount::Quantity(x)) => Self::BaseIn(x),
            (Side::Sell, Amount::QuoteOrderQty(x)) => Self::QuoteOut(x),
        }
    }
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

/// The bounds `intent`'s request reads: TRANSACTIONS 1's table, row by row of BACKEND_API 3.1.
pub(crate) fn reads(intent: &Intent) -> Result<Reads, Illegal> {
    use Read::{Optional, Required, Unread};
    let none = Reads {
        limit_tick: Unread,
        max_in: Unread,
        min_out: Unread,
        deadline: Unread,
        rounding: None,
    };
    Ok(match (intent.row()?, intent.action) {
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

/// A confirmed bound the call does not meet (TRANSACTIONS 1; 5, check 6), named as the request names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mismatch {
    /// A bound the request requires that the user did not confirm.
    Missing(&'static str),
    /// A bound the user confirmed that the request does not read, or that the call does not bound.
    Unenforceable(&'static str),
    /// A bound the call goes past.
    Exceeded(&'static str),
}

/// A bound's confirmed value as the request reads it: refused when required and absent or unread and given.
fn read<T>(name: &'static str, how: Read, confirmed: Option<T>) -> Result<Option<T>, Mismatch> {
    match (how, confirmed) {
        (Read::Required, None) => Err(Mismatch::Missing(name)),
        (Read::Unread, Some(_)) => Err(Mismatch::Unenforceable(name)),
        (Read::Optional | Read::Unread, None) => Ok(None),
        (Read::Required | Read::Optional, Some(value)) => Ok(Some(value)),
    }
}

fn within(ok: bool, name: &'static str) -> Result<(), Mismatch> {
    if ok {
        Ok(())
    } else {
        Err(Mismatch::Exceeded(name))
    }
}

/// Every bound `confirmed` holds against what the chain enforces of the call, `held`, as `reads` reads them: the
/// worst tick within `limitTick` (a buy's at or below it, a sell's at or above it); the most the call can spend at most
/// `maxIn`, which bounds one token, so a call that can spend two has none (TRANSACTIONS 1); the least it receives at
/// least `minOut`; the router's deadline at most the user's; and the rounding BACKEND_API 3.5 names for the take.
pub(crate) fn compare(
    reads: &Reads,
    confirmed: &ConfirmedBounds,
    held: &Held,
) -> Result<(), Mismatch> {
    if let Some(limit) = read("limitTick", reads.limit_tick, confirmed.limit_tick)? {
        let (tick, buy) = held.limit.ok_or(Mismatch::Unenforceable("limitTick"))?;
        within(if buy { tick <= limit } else { tick >= limit }, "limitTick")?;
    }
    if let Some(max_in) = read("maxIn", reads.max_in, confirmed.max_in)? {
        let spent = held.spend.one().ok_or(Mismatch::Unenforceable("maxIn"))?;
        within(spent <= max_in, "maxIn")?;
    }
    if let Some(min_out) = read("minOut", reads.min_out, confirmed.min_out)? {
        let least = held.min_out.ok_or(Mismatch::Unenforceable("minOut"))?;
        within(least >= min_out, "minOut")?;
    }
    if let Some(deadline) = read("deadline", reads.deadline, confirmed.deadline)? {
        let at = held.deadline.ok_or(Mismatch::Unenforceable("deadline"))?;
        within(at <= deadline, "deadline")?;
    }
    rounding(reads.rounding, confirmed, held)
}

/// BACKEND_API 3.5's rounding: exact out `X ≤ A ≤ X + maxExtraOut` and with FOK `maxLeft ≤ A − X`; a quote buy `A ≤ Q`
/// and with FOK `A − maxLeft ≥ Q − maxUnspent`; a base sell `A ≤ X`, `X − A ≤ maxUnsold` and with FOK `maxLeft = 0`.
/// The two bounds the take does not name, and all three for a request that takes no fixed amount, are unread.
fn rounding(
    fixed: Option<Fixed>,
    confirmed: &ConfirmedBounds,
    held: &Held,
) -> Result<(), Mismatch> {
    let named = |name: &'static str| {
        let reads_it = match fixed {
            Some(Fixed::BaseOut(_) | Fixed::QuoteOut(_)) => name == "maxExtraOut",
            Some(Fixed::QuoteIn(_)) => name == "maxUnspent",
            Some(Fixed::BaseIn(_)) => name == "maxUnsold",
            None => false,
        };
        if reads_it {
            Read::Required
        } else {
            Read::Unread
        }
    };
    let extra = read("maxExtraOut", named("maxExtraOut"), confirmed.max_extra_out)?;
    let unspent = read("maxUnspent", named("maxUnspent"), confirmed.max_unspent)?;
    let unsold = read("maxUnsold", named("maxUnsold"), confirmed.max_unsold)?;
    let Some(fixed) = fixed else {
        return Ok(());
    };
    let take = held.take.ok_or(Mismatch::Unenforceable("rounding"))?;
    let (a, left) = (take.amount, take.max_left);
    let ok = match (fixed, extra, unspent, unsold) {
        (Fixed::BaseOut(x) | Fixed::QuoteOut(x), Some(extra), _, _) => {
            // a ≥ x is checked before each difference.
            a >= x && a.saturating_sub(x) <= extra && (!take.fok || left <= a.saturating_sub(x))
        }
        (Fixed::QuoteIn(q), _, Some(unspent), _) => {
            // Clamps at 0: a tolerance past A, or an unspent bound past Q, asks less, never more.
            a <= q && (!take.fok || a.saturating_sub(left) >= q.saturating_sub(unspent))
        }
        (Fixed::BaseIn(x), _, _, Some(unsold)) => {
            // a ≤ x is checked before the difference.
            a <= x && x.saturating_sub(a) <= unsold && (!take.fok || left.is_zero())
        }
        // `read` above refused each required bound absent.
        (Fixed::BaseOut(_) | Fixed::QuoteOut(_), None, _, _)
        | (Fixed::QuoteIn(_), _, None, _)
        | (Fixed::BaseIn(_), _, _, None) => false,
    };
    within(ok, "rounding")
}

#[cfg(test)]
mod tests;
