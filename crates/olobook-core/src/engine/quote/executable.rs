//! What a request executes as on a list (OLO_INDEXING 6, "Building a take"; BACKEND_API 3.2's table): exact in base
//! sends E with maxLeft 0; exact out base sends B', the smallest amount the list fills to at least the target, with
//! maxLeft `B' − X`; exact in quote sends the budget (or the paid fixed point when the list cannot take it) with
//! maxLeft the larger of what it leaves and the list's largest stop bound; exact out quote sends A_w, the largest
//! budget up to the target plus the stop bound that fills as A' does, raised to the target plus s_min where that still
//! receives the target and costs little, with maxLeft the budget less the target. Every search walks the list as the
//! book does (`walk::Listed`); the conventions the document leaves open (the stop bounds, a tick's worth, the searches)
//! are the reference implementation's.

use alloy_primitives::U256;
use num_bigint::BigUint;
use std::collections::BTreeMap;

use super::dust::Dust;
use crate::engine::error::{EngineError, TakeRefusal};
use crate::engine::num;
use crate::engine::walk::{Listed, SimFill, Tail, TakeOutcome};
use crate::protocol::amount::widen;
use crate::protocol::grid::MAX_TICK;
use crate::protocol::ids::Tick;
use crate::protocol::intent::Fixed;
use crate::protocol::params::mode;
use crate::state::OrderKey;

/// The largest take amount, 2^112 − 1.
pub(crate) const MAX_AMOUNT: U256 = U256::from_limbs([u64::MAX, (1 << 48) - 1, 0, 0]);
/// FOK's largest tolerance, 2^77 − 1.
pub(crate) const MAX_LEFT: U256 = U256::from_limbs([u64::MAX, (1 << 13) - 1, 0, 0]);
const PPM: u64 = 1_000_000;

/// A request on a list as the take sends it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Executable {
    /// The amount A.
    pub(crate) amount: U256,
    /// FOK's tolerance (past 2^77 − 1 only when even the quoted book's left does not fit).
    pub(crate) max_left: U256,
    /// The rounding the user accepts (BACKEND_API 3.2's last column): extra base, unspent quote, unsold base or extra
    /// quote.
    pub(crate) residual: U256,
    /// Whether the list meets the request (an exact output its target; an exact input all of it, or all but dust as
    /// `dust.rs` has it).
    pub(crate) complete: bool,
    /// The take of A with FOK at maxLeft on the view.
    pub(crate) take: Result<TakeOutcome, TakeRefusal>,
}

/// A take's list: the orders it is to fill, and all it names, the backups too. The amount is worked out on the first,
/// so that no backup fills on the view for want of a unit; what the take then does is the walk of them all.
#[derive(Clone, Copy, Debug)]
pub(super) struct On<'l> {
    pub(super) fills: &'l Listed,
    pub(super) all: &'l Listed,
    /// What tells whether what it leaves is dust, by the average of the orders picked: an absorber takes up what is
    /// dust by it.
    pub(super) dust: &'l Dust<'l>,
}

fn mode_of(quote: bool) -> u8 {
    if quote { mode::QUOTE } else { 0 }
}

impl On<'_> {
    fn fee_ppm(&self) -> u32 {
        self.fills.fee_ppm()
    }

    /// A unit's stop bound in quote mode (OLO_INDEXING 3): with c = 10^q × P(t), a buy's `ceil(c × (1 + f))`, a sell's
    /// `ceil(c × (1 − f)) + 1`.
    pub(crate) fn unit_stop(&self, q: u8, tick: Tick, buy: bool) -> Result<U256, EngineError> {
        let c = num::mul(&num::pow10(u32::from(q)), &num::price_num(tick)?)?;
        let ppm = BigUint::from(PPM);
        let fee = BigUint::from(self.fee_ppm());
        let den = num::mul(&num::price_den(), &ppm)?;
        let stop = if buy {
            num::ceil_div(&num::mul(&c, &num::add(&ppm, &fee)?)?, &den)?
        } else {
            let part = num::ceil_div(&num::mul(&c, &num::sub_or_zero(&ppm, &fee))?, &den)?;
            num::add(&part, &num::one())?
        };
        Ok(num::to_u256(&stop)?)
    }

    /// The largest unit stop bound of the orders listed.
    fn quote_stop(&self, buy: bool) -> Result<U256, EngineError> {
        self.all.orders().iter().try_fold(U256::ZERO, |most, o| {
            Ok(most.max(self.unit_stop(o.order.q, o.order.tick, buy)?))
        })
    }

    /// The smallest sell stop bound of the listed orders that `fills` leave units of.
    fn kept_stop(&self, fills: &[SimFill]) -> Result<Option<U256>, EngineError> {
        let taken: BTreeMap<OrderKey, u32> = fills.iter().map(|f| (f.order, f.units)).collect();
        let mut least: Option<U256> = None;
        for listed in self.all.orders() {
            if taken.get(&listed.key) == Some(&listed.order.open) {
                continue;
            }
            let stop = self.unit_stop(listed.order.q, listed.order.tick, false)?;
            least = Some(least.map_or(stop, |s| s.min(stop)));
        }
        Ok(least)
    }

    /// What a one-tick better price adds to fills' exact quote, × 10^43.
    fn tick_worth(fills: &[SimFill]) -> Result<BigUint, EngineError> {
        let mut worth = BigUint::default();
        for f in fills.iter().filter(|f| f.tick < MAX_TICK) {
            let amount = num::mul(&BigUint::from(f.units), &num::pow10(u32::from(f.q)))?;
            // f.tick < MAX_TICK: the next tick exists and its price is higher.
            let next = Tick(f.tick.0.saturating_add(1));
            let step = num::sub_or_zero(&num::price_num(next)?, &num::price_num(f.tick)?);
            worth = num::add(&worth, &num::mul(&amount, &step)?)?;
        }
        Ok(worth)
    }
}

/// The smallest a in [lo, hi] with `pred(a)`, given `pred(hi)` (pred monotone).
fn smallest(lo: U256, hi: U256, pred: impl Fn(U256) -> bool) -> U256 {
    if pred(lo) {
        return lo;
    }
    let (mut a, mut b) = (lo, hi);
    while b.saturating_sub(a) > U256::from(1u8) {
        // a < b here: the midpoint is between them, and neither step saturates.
        let m = a.saturating_add(b.saturating_sub(a).wrapping_shr(1));
        if pred(m) { b = m } else { a = m }
    }
    b
}

/// The smallest a ≥ x with `pred(a)`, searched by doubling steps up to MAX_AMOUNT; `None` when `pred(MAX_AMOUNT)`
/// fails.
fn search_up(x: U256, pred: impl Fn(U256) -> bool) -> Option<U256> {
    if !pred(MAX_AMOUNT) {
        return None;
    }
    let mut d = x.wrapping_shr(10).max(U256::from(2u8));
    let mut lo = x;
    let mut hi = x.saturating_add(d);
    // Every step stays at or below MAX_AMOUNT + d, far below 2^256.
    while hi < MAX_AMOUNT && !pred(hi) {
        lo = hi;
        d = d.saturating_mul(U256::from(2u8));
        hi = x.saturating_add(d);
    }
    Some(smallest(lo, hi.min(MAX_AMOUNT), pred))
}

/// The left a take of `amount` leaves on the view: base mode the base not filled, quote mode the amount less what it
/// pays or receives.
fn left_of(amount: U256, quote: bool, t: &TakeOutcome) -> U256 {
    let done = if quote { t.quote_amount } else { t.base };
    amount.saturating_sub(done)
}

impl On<'_> {
    /// The take sent: `amount` with FOK at `tolerance`, tightened to 2^77 − 1 while the quoted book's left fits.
    fn sent(
        &self,
        amount: U256,
        tolerance: U256,
        quote: bool,
    ) -> (U256, Result<TakeOutcome, TakeRefusal>) {
        let mut max_left = tolerance;
        if max_left > MAX_LEFT {
            let left = self
                .all
                .take(amount, mode_of(quote), U256::ZERO)
                .map(|t| left_of(amount, quote, &t));
            if left.is_ok_and(|l| l <= MAX_LEFT) {
                max_left = MAX_LEFT;
            }
        }
        let mode_byte = mode::FOK | mode_of(quote);
        (max_left, self.all.take(amount, mode_byte, max_left))
    }

    /// The request on the list, `None` when nothing executes. `widen` false sends A' itself for an exact quote output.
    pub(crate) fn executable(
        &self,
        fixed: Fixed,
        widen: bool,
    ) -> Result<Option<Executable>, EngineError> {
        let cap = self.fills.capacity()?;
        if cap.is_zero() {
            return Ok(None);
        }
        match fixed {
            Fixed::BaseIn(a) => self.base_in(a),
            Fixed::BaseOut(b) => Ok(Some(self.base_out(b, cap)?)),
            Fixed::QuoteIn(a) => self.quote_in(a),
            Fixed::QuoteOut(x) => self.quote_out(x, widen),
        }
    }

    fn base_in(&self, a: U256) -> Result<Option<Executable>, EngineError> {
        // The walk's base, a revert at its end aside (the take sent then reverts).
        let end = self.fills.from(a, false)?.at(a)?;
        let e = end.base()?;
        if e.is_zero() {
            return Ok(None);
        }
        let complete = e == a || self.dust.is(end.left()?)?;
        let (max_left, take) = self.sent(e, U256::ZERO, false);
        Ok(Some(Executable {
            amount: e,
            max_left,
            // e ≤ a: the walk fills at most its amount.
            residual: a.saturating_sub(e),
            complete,
            take,
        }))
    }

    fn base_out(&self, b: U256, cap: U256) -> Result<Executable, EngineError> {
        if cap < b {
            let (max_left, take) = self.sent(cap, U256::ZERO, false);
            return Ok(Executable {
                amount: cap,
                max_left,
                residual: U256::ZERO,
                complete: false,
                take,
            });
        }
        let tail = self.fills.from(b, false)?;
        let filled = |a: U256| tail.at(a).and_then(|end| end.base()).is_ok_and(|e| e >= b);
        let over = smallest(b, cap, filled);
        // over ≥ b: the subtraction does not saturate.
        let (max_left, take) = self.sent(over, over.saturating_sub(b), false);
        Ok(Executable {
            amount: over,
            max_left,
            residual: over.saturating_sub(b),
            complete: true,
            take,
        })
    }

    fn quote_in(&self, a: U256) -> Result<Option<Executable>, EngineError> {
        let end = match self.all.from(a, true).and_then(|tail| tail.at(a)) {
            Ok(end) if !end.base()?.is_zero() => end,
            Ok(_) | Err(_) => return Ok(None),
        };
        let (base, paid) = (end.base()?, end.quote_amount()?);
        let complete = paid == a || self.dust.is(end.left()?)?;
        let fixed = self
            .all
            .take(paid, mode::QUOTE, U256::ZERO)
            .is_ok_and(|again| again.base == base && again.quote_amount == paid);
        // paid ≤ a (OLO_INDEXING 3, note 4): no subtraction here saturates.
        let amount = if (complete && a.saturating_sub(paid) <= MAX_LEFT) || !fixed {
            a
        } else {
            paid
        };
        let left = amount.saturating_sub(paid);
        let (max_left, take) = self.sent(amount, left.max(self.quote_stop(true)?), true);
        Ok(Some(Executable {
            amount,
            max_left,
            // paid ≤ a (OLO_INDEXING 3, note 4).
            residual: a.saturating_sub(paid),
            complete,
            take,
        }))
    }

    fn quote_out(&self, x: U256, widen: bool) -> Result<Option<Executable>, EngineError> {
        let received = |tail: &Tail<'_>, a: U256| {
            tail.at(a)
                .and_then(|end| end.quote_amount())
                .unwrap_or_default()
        };
        let tail = self.fills.from(x, true)?;
        let Some(over) = search_up(x, |a| received(&tail, a) >= x) else {
            let whole = received(&tail, MAX_AMOUNT);
            if whole.is_zero() {
                return Ok(None);
            }
            let tail = self.fills.from(whole, true)?;
            let Some(a) = search_up(whole, |a| received(&tail, a) >= whole) else {
                return Ok(None);
            };
            // a ≥ whole by the search: no saturation.
            let (max_left, take) = self.sent(a, a.saturating_sub(whole), true);
            return Ok(Some(Executable {
                amount: a,
                max_left,
                residual: U256::ZERO,
                complete: false,
                take,
            }));
        };
        let amount = if widen { self.widened(x, over)? } else { over };
        // amount ≥ x: the budget receives at least x.
        let (max_left, take) = self.sent(amount, amount.saturating_sub(x), true);
        let residual = take
            .as_ref()
            .map_or(U256::ZERO, |t| t.quote_amount.saturating_sub(x));
        Ok(Some(Executable {
            amount,
            max_left,
            residual,
            complete: true,
            take,
        }))
    }

    /// Whether a raise that fills `up`, where the take filled `at`, fills an order that may take up no dust.
    fn reaches_far(&self, at: &[SimFill], up: &[SimFill]) -> Result<bool, EngineError> {
        let near = self.dust.near()?;
        for fill in up {
            if at.iter().all(|other| other.order != fill.order)
                && !near.holds(widen(num::to_u256(&num::price_num(fill.tick)?)?))
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// A_w, then the raise to the target plus s_min, unless that fills an order further away.
    fn widened(&self, x: U256, over: U256) -> Result<U256, EngineError> {
        // Amounts below 2^112 and a stop bound below 2^77 after the min: no saturation.
        let hi = x
            .saturating_add(self.quote_stop(false)?.min(MAX_LEFT))
            .min(MAX_AMOUNT);
        let mut amount = over;
        if hi > over {
            let tail = self.all.from(over, true)?;
            let units = |a: U256| tail.at(a).map(|end| end.units);
            let reference = units(over);
            let same = |a: U256| match (units(a), &reference) {
                (Ok(units), Ok(reference)) => units == *reference,
                _ => false,
            };
            amount = if same(hi) {
                hi
            } else {
                largest_same(over, hi, same)
            };
        }
        let walk = |a: U256| self.all.take(a, mode::QUOTE, U256::ZERO);
        for _ in 0..4 {
            let Ok(at) = walk(amount) else {
                break;
            };
            let Some(s) = self.kept_stop(&at.fills)? else {
                break;
            };
            // x below 2^112 and a stop bound below 2^256 / 2: the sum is compared with MAX_AMOUNT next.
            let raised = x.saturating_add(s);
            if raised <= amount || raised > MAX_AMOUNT {
                break;
            }
            let Ok(up) = walk(raised) else {
                break;
            };
            if up.quote_amount < x || self.reaches_far(&at.fills, &up.fills)? {
                break;
            }
            let gain = num::mul(
                // up.quote_amount > at.quote_amount on this branch.
                &num::big(up.quote_amount.saturating_sub(at.quote_amount)),
                &num::price_den(),
            )?;
            let cheap = up.base <= at.base
                || up.quote_amount <= at.quote_amount
                || gain <= Self::tick_worth(&at.fills)?;
            if !cheap {
                break;
            }
            amount = raised;
        }
        Ok(amount)
    }
}

/// The largest a in [lo, hi] with `same(a)`, given `same(lo)`.
fn largest_same(lo: U256, hi: U256, same: impl Fn(U256) -> bool) -> U256 {
    let (mut a, mut b) = (lo, hi);
    while b.saturating_sub(a) > U256::from(1u8) {
        // a < b here: the midpoint is between them, and neither step saturates.
        let m = a.saturating_add(b.saturating_sub(a).wrapping_shr(1));
        if same(m) { a = m } else { b = m }
    }
    a
}
