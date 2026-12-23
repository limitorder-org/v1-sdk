//! The absolute bounds a quote suggests for its build (BACKEND_API 3.4, `suggestedBounds`; 3.5). The build of the same
//! request at the same view must meet them whatever gas costs by then, when it may pick other orders and fall back to
//! the take by price alone (TRANSACTIONS 3, "When gas moves"): each bound is wide enough for the take quoted and for
//! that one, as the build would make it under the very limit suggested.

use alloy_primitives::U256;

use super::{TakeQuote, TakeRequest, quote_by_price, worst_of};
use crate::derived::prices::average_price;
use crate::derived::rational::Rational;
use crate::engine::error::EngineError;
use crate::engine::ladder::{limit_tick, maker_tick};
use crate::engine::overlay::Overlay;
use crate::engine::walk::TakeOutcome;
use crate::protocol::amount::{div_rem, mul};
use crate::protocol::ids::Tick;
use crate::protocol::intent::{ConfirmedBounds, Fixed};
use crate::protocol::params::mode;

/// Bps in a whole.
const BPS: u32 = 10_000;

/// A take's worst fill: a buy's highest tick, a sale's lowest; none when nothing fills.
pub(crate) fn worst_fill(buy: bool, take: &TakeOutcome) -> Option<Tick> {
    let ticks = take.fills.iter().map(|fill| fill.tick);
    if buy { ticks.max() } else { ticks.min() }
}

/// The looser of two limits: a buy's higher, a sale's lower.
fn looser(buy: bool, a: Tick, b: Tick) -> Tick {
    if buy { a.max(b) } else { a.min(b) }
}

/// The `limitTick` a quote suggests for `slippage_bps` (BACKEND_API 3.4): the maker tick of its average price moved by
/// it against the user, never tighter than its worst fill, nor than that of the take price alone picks, never past the
/// limit the request itself names.
pub(crate) fn limit_of(
    view: &Overlay<'_>,
    req: &TakeRequest,
    quoted: &TakeQuote,
    slippage_bps: u32,
) -> Result<Tick, EngineError> {
    let buy = req.fixed.buy();
    let spacing = view
        .state()
        .book()
        .market(req.market)
        .ok_or(EngineError::UnknownMarket(req.market))?
        .spacing;
    let mut worst = worst_fill(buy, &quoted.outcome).ok_or(EngineError::NothingExecutable)?;
    if let Ok(by_price) = quote_by_price(view, req, quoted.version)
        && let Some(tick) = worst_fill(buy, &by_price.outcome)
    {
        worst = looser(buy, worst, tick);
    }
    let average = average_price(quoted.outcome.base, quoted.outcome.quote)?;
    // A sale's slippage of 100% or more leaves a price of 0.
    let kept = if buy {
        BPS.saturating_add(slippage_bps)
    } else {
        BPS.saturating_sub(slippage_bps)
    };
    let moved = average
        .mul(&Rational::integer(kept))?
        .div(&Rational::integer(BPS))?;
    // A sale at any price at all: every maker tick is at or above it.
    let limit = if moved.is_zero() {
        maker_tick(Tick(0), spacing, buy)
    } else {
        limit_tick(&moved, spacing, buy).map_or(worst, |tick| looser(buy, tick, worst))
    };
    Ok(match req.limit_tick {
        // Every fill is within the request's limit: the tighter of the two is no tighter than the worst fill.
        Some(own) if looser(buy, own, limit) == limit => own,
        Some(_) | None => limit,
    })
}

/// What the build of `req` needs of its rounding bound when it is sent `take` (BACKEND_API 3.5): an exact output's
/// `A − X`; a budget's `maxLeft` with FOK, else what it leaves unspent; what a sale leaves unsold.
fn rounding(fixed: Fixed, take: &TakeQuote) -> U256 {
    match fixed {
        // A ≥ X: the take receives X.
        Fixed::BaseOut(x) | Fixed::QuoteOut(x) => take.params.amount.saturating_sub(x),
        Fixed::QuoteIn(q) if take.params.mode & mode::FOK != 0 => {
            // A ≤ Q, and the check is A − maxLeft ≥ Q − maxUnspent.
            q.saturating_sub(take.params.amount.saturating_sub(take.params.max_left))
        }
        Fixed::QuoteIn(_) | Fixed::BaseIn(_) => take.residual,
    }
}

/// `amount × (10,000 − slippage) / 10,000`, rounded up: the least output that a slippage leaves of `amount`
/// (BACKEND_API 3.4; TRANSACTIONS 3, "Swaps", "Bounds"), none of it at 10,000 or more.
pub(crate) fn at_least(amount: U256, slippage_bps: u32) -> Result<U256, EngineError> {
    of_bps(amount, BPS.saturating_sub(slippage_bps))
}

/// `amount × (10,000 + slippage) / 10,000`, rounded up: the most input that a slippage makes of `amount`.
fn at_most(amount: U256, slippage_bps: u32) -> Result<U256, EngineError> {
    of_bps(amount, BPS.saturating_add(slippage_bps))
}

fn of_bps(amount: U256, bps: u32) -> Result<U256, EngineError> {
    let (part, rest) = div_rem(mul(amount, U256::from(bps))?, U256::from(BPS))?;
    // A quotient by 10,000 is far below 2^256.
    Ok(part.saturating_add(U256::from(u8::from(!rest.is_zero()))))
}

/// The bounds `quoted`, a quote of `req`, suggests for its build (BACKEND_API 3.4): the version, `limitTick` for
/// `slippage_bps`, the rounding the request needs, and for a router row (`wallet`) `maxIn` and `minOut`. What the
/// request leaves open is held to the slippage: an exact input's least output to the lesser of the two takes', an exact
/// output's most input to the larger. What it fixes is the most that either take pays, or the least that either gives,
/// at that tick, with its own amount and what it leaves of it. The deadline is the user's to add.
pub fn suggested_bounds(
    view: &Overlay<'_>,
    req: &TakeRequest,
    quoted: &TakeQuote,
    slippage_bps: u32,
    wallet: bool,
) -> Result<ConfirmedBounds, EngineError> {
    let limit = limit_of(view, req, quoted, slippage_bps)?;
    // The take by price alone as the build makes it, under the limit.
    let within = TakeRequest {
        limit_tick: Some(limit),
        ..req.clone()
    };
    // One that would fill less than the take quoted, cut short at the most orders a take names, asks for bounds that
    // would hold nothing: no build falls back to it. One short for want of orders within the limit is held: what it
    // leaves can be dust to an order just past that (`dust.rs`).
    let by_price = quote_by_price(view, &within, quoted.version)
        .ok()
        .filter(|take| {
            take.complete || !quoted.complete || take.outcome.fills.len() < req.max_orders
        });
    let takes = || std::iter::once(quoted).chain(&by_price);
    let fixed = req.fixed;
    let round = takes().map(|take| rounding(fixed, take)).max();
    let mut bounds = ConfirmedBounds {
        limit_tick: Some(limit),
        version: Some(quoted.version),
        ..ConfirmedBounds::default()
    };
    match fixed {
        Fixed::BaseOut(_) | Fixed::QuoteOut(_) => bounds.max_extra_out = round,
        Fixed::QuoteIn(_) => bounds.max_unspent = round,
        Fixed::BaseIn(_) => bounds.max_unsold = round,
    }
    if wallet {
        for take in takes() {
            let (paid, given) = take.amounts();
            let (pays, gives) = at_limit(fixed, take, limit)?;
            let (pays, gives) = if fixed.exact_out() {
                (at_most(paid, slippage_bps)?, gives)
            } else {
                (pays, at_least(given, slippage_bps)?)
            };
            bounds.max_in = bounds.max_in.max(Some(pays));
            bounds.min_out = Some(bounds.min_out.map_or(gives, |least| least.min(gives)));
        }
    }
    Ok(bounds)
}

/// The most `take` pays and the least it gives with every fill at `limit`: an exact output with the tolerance that its
/// FOK leaves it, which every one from the wallet has (BACKEND_API 3.1).
fn at_limit(fixed: Fixed, take: &TakeQuote, limit: Tick) -> Result<(U256, U256), EngineError> {
    let p = &take.params;
    let (quote, base) = worst_of(
        p.buy_base,
        fixed.quote_mode(),
        p.amount,
        p.max_left,
        limit,
        p.tag.fee_ppm,
    )?;
    Ok(if p.buy_base {
        (quote, base)
    } else {
        (base, quote)
    })
}
