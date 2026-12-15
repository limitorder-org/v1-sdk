//! The bounds TRANSACTIONS 5 recomputes from calldata (check 6; BACKEND_API 3.5's table; TRANSACTIONS 2, "Price": a
//! bound derived from the ticks is enforced too): every entry's tick within the limit, the confirmed rounding of A and
//! maxLeft, what a take can pay at most at its worst entry tick, and an order's whole escrow.

use alloy_primitives::{U256, U512};

use super::Refusal;
use crate::protocol::amount::{div_wide, mul_wide, narrow, pow10_wide};
use crate::protocol::grid::{Stored, price, quote_up};
use crate::protocol::ids::Tick;
use crate::protocol::intent::ConfirmedBounds;
use crate::protocol::take_list::{ListItem, TakeList};

const PPM: u64 = 1_000_000;
/// The decade at which a mantissa is quote wei.
const UNIT_DECADE: u32 = 43;

fn bound(which: &'static str) -> Refusal {
    Refusal::Bound { which }
}

fn unconfirmed(bound: &'static str) -> Refusal {
    Refusal::Unconfirmed { bound }
}

/// Every entry tick of a list.
fn entry_ticks(list: &TakeList) -> impl Iterator<Item = u32> + '_ {
    list.items().flat_map(|item| match item {
        ListItem::Pool(e) => vec![e.tick],
        ListItem::Batch(g) => g.ticks,
    })
}

/// Check 6: every list entry's tick within `limitTick` (a buy's at or below it, a sell's at or above it); the worst
/// entry tick. A list naming nothing is refused: it executes nothing.
pub(crate) fn within_limit(
    list: &TakeList,
    buy: bool,
    limit: Option<Tick>,
) -> Result<Tick, Refusal> {
    let limit = limit.ok_or(unconfirmed("limitTick"))?;
    let mut worst: Option<u32> = None;
    for t in entry_ticks(list) {
        let ok = if buy { t <= limit.0 } else { t >= limit.0 };
        if !ok {
            return Err(bound("limitTick"));
        }
        worst = Some(worst.map_or(t, |w| if buy { w.max(t) } else { w.min(t) }));
    }
    worst.map(Tick).ok_or(bound("list"))
}

/// The fixed amount of a take request and which rounding the user confirmed for it (BACKEND_API 3.2, 3.5).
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

/// BACKEND_API 3.5: `A > 0`; exact out `X ≤ A ≤ X + maxExtraOut` and `maxLeft ≤ A − X`; a quote buy `A ≤ Q` and with
/// FOK `A − maxLeft ≥ Q − maxUnspent`; a base sell `A ≤ X`, `X − A ≤ maxUnsold` and with FOK `maxLeft = 0`.
pub(crate) fn rounding(
    fixed: Fixed,
    a: U256,
    max_left: U256,
    fok: bool,
    bounds: &ConfirmedBounds,
) -> Result<(), Refusal> {
    if a.is_zero() {
        return Err(bound("A > 0"));
    }
    if !fok && !max_left.is_zero() {
        return Err(Refusal::Param {
            field: "maxLeft",
            nested: None,
        });
    }
    let ok = match fixed {
        Fixed::BaseOut(x) | Fixed::QuoteOut(x) => {
            let extra = bounds.max_extra_out.ok_or(unconfirmed("maxExtraOut"))?;
            // a ≥ x is checked before each difference.
            a >= x && a.saturating_sub(x) <= extra && (!fok || max_left <= a.saturating_sub(x))
        }
        Fixed::QuoteIn(q) => {
            let unspent = bounds.max_unspent.ok_or(unconfirmed("maxUnspent"))?;
            // Clamps at 0: a tolerance past A, or an unspent bound past Q, asks less, never more.
            a <= q && (!fok || a.saturating_sub(max_left) >= q.saturating_sub(unspent))
        }
        Fixed::BaseIn(x) => {
            let unsold = bounds.max_unsold.ok_or(unconfirmed("maxUnsold"))?;
            // a ≤ x is checked before the difference.
            a <= x && x.saturating_sub(a) <= unsold && (!fok || max_left.is_zero())
        }
    };
    if ok { Ok(()) } else { Err(bound("rounding")) }
}

fn arith(_: crate::protocol::error::ArithmeticError) -> Refusal {
    bound("arithmetic")
}

fn ceil_div_wide(a: U512, b: U512) -> Result<U512, Refusal> {
    let (q, inexact) = div_wide(a, b).map_err(arith)?;
    if inexact {
        q.checked_add(U512::from(1u8)).ok_or(bound("arithmetic"))
    } else {
        Ok(q)
    }
}

/// `A × P(t) × 10^43` as an integer: `A × m × 10^d`.
fn value_num(amount: U256, t: Tick) -> Result<U512, Refusal> {
    let p = price(t);
    mul_wide(
        mul_wide(U512::from(amount), U512::from(p.mantissa)).map_err(arith)?,
        pow10_wide(p.decade).map_err(arith)?,
    )
    .map_err(arith)
}

/// The most a base-mode buy of `amount` pays when every fill is at `worst` or better: `ceil(Q) + ceil(Q × f)` with Q =
/// `amount × P(worst)` (OLO_INDEXING 3, one rounding on the exact sum; TRANSACTIONS 2, "a bound derived from the
/// ticks").
pub(crate) fn max_pay(amount: U256, worst: Tick, fee_ppm: u32) -> Result<U256, Refusal> {
    let q_num = value_num(amount, worst)?;
    let den = pow10_wide(UNIT_DECADE).map_err(arith)?;
    let quote = ceil_div_wide(q_num, den)?;
    let fee_den = mul_wide(den, U512::from(PPM)).map_err(arith)?;
    let fee = ceil_div_wide(
        mul_wide(q_num, U512::from(fee_ppm)).map_err(arith)?,
        fee_den,
    )?;
    narrow(
        quote.checked_add(fee).ok_or(bound("arithmetic"))?,
        "max pay",
    )
    .map_err(arith)
}

/// The most base a quote-mode sell of `budget` can sell when every fill is at `worst` or better: its budget Q* = A /
/// (1 − f) over P(worst) (OLO_INDEXING 3; 1 − f taken as 1 ppm at a fee of 100%, as the book's budget takes it).
pub(crate) fn max_sell(budget: U256, worst: Tick, fee_ppm: u32) -> Result<U256, Refusal> {
    let rest = PPM.saturating_sub(u64::from(fee_ppm)).max(1);
    let p = price(worst);
    let top = mul_wide(
        mul_wide(U512::from(budget), U512::from(PPM)).map_err(arith)?,
        pow10_wide(UNIT_DECADE).map_err(arith)?,
    )
    .map_err(arith)?;
    let den = mul_wide(
        mul_wide(U512::from(rest), U512::from(p.mantissa)).map_err(arith)?,
        pow10_wide(p.decade).map_err(arith)?,
    )
    .map_err(arith)?;
    narrow(div_wide(top, den).map_err(arith)?.0, "max sell").map_err(arith)
}

/// An order's whole escrow (OLO_INDEXING 1.2): an ask's stored base, a bid's `quoteUp(stored, t)`.
pub(crate) fn escrow(amount: U256, t: Tick, is_bid: bool) -> Result<U256, Refusal> {
    let stored = Stored::of(amount).map_err(arith)?.amount().map_err(arith)?;
    if is_bid {
        quote_up(stored, t).map_err(arith)
    } else {
        Ok(stored)
    }
}
