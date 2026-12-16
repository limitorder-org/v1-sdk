//! What a request executes as on a list (OLO_INDEXING 6, "Building a take"; BACKEND_API 3.2's table): exact in base
//! sends E with maxLeft 0; exact out base sends B', the smallest amount the list fills to at least the target, with
//! maxLeft `B' − X`; exact in quote sends the budget (or the paid fixed point when the list cannot take it) with
//! maxLeft the larger of what it leaves and the list's largest stop bound; exact out quote sends A_w, the largest
//! budget up to the target plus the stop bound that fills as A' does, raised to the target plus s_min where that still
//! receives the target and costs little, with maxLeft the budget less the target. Every search walks the list as the
//! book does (`walk`); the conventions the document leaves open (the stop bounds, a tick's worth, the searches)
//! are the reference implementation's.

use alloy_primitives::U256;
use num_bigint::BigUint;

use crate::engine::error::{EngineError, TakeRefusal};
use crate::engine::num;
use crate::engine::overlay::Overlay;
use crate::engine::walk::{SimFill, TakeOutcome, capacity, take, walked_base};
use crate::protocol::grid::MAX_TICK;
use crate::protocol::ids::Tick;
use crate::protocol::params::{Tag, TakeParams, mode};
use crate::protocol::take_list::TakeList;

/// The largest take amount, 2^112 − 1.
pub(crate) const MAX_AMOUNT: U256 = U256::from_limbs([u64::MAX, (1 << 48) - 1, 0, 0]);
/// FOK's largest tolerance, 2^77 − 1.
pub(crate) const MAX_LEFT: U256 = U256::from_limbs([u64::MAX, (1 << 13) - 1, 0, 0]);
const PPM: u64 = 1_000_000;

/// The amount a take request fixes (BACKEND_API 3.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fixed {
    /// A sell of `quantity` base: exact in.
    BaseIn(U256),
    /// A buy of `quantity` base: exact out.
    BaseOut(U256),
    /// A buy for `quoteOrderQty` quote: exact in.
    QuoteIn(U256),
    /// A sell for `quoteOrderQty` quote: exact out.
    QuoteOut(U256),
}

impl Fixed {
    /// A buy of base.
    pub fn buy(self) -> bool {
        matches!(self, Self::BaseOut(_) | Self::QuoteIn(_))
    }

    /// Quote mode.
    pub fn quote_mode(self) -> bool {
        matches!(self, Self::QuoteIn(_) | Self::QuoteOut(_))
    }

    /// Exact out.
    pub fn exact_out(self) -> bool {
        matches!(self, Self::BaseOut(_) | Self::QuoteOut(_))
    }

    /// The amount.
    pub fn amount(self) -> U256 {
        match self {
            Self::BaseIn(a) | Self::BaseOut(a) | Self::QuoteIn(a) | Self::QuoteOut(a) => a,
        }
    }
}

/// A request on a list as the take sends it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Executable {
    /// The amount A.
    pub amount: U256,
    /// FOK's tolerance (past 2^77 − 1 only when even the quoted book's left does not fit).
    pub max_left: U256,
    /// The rounding the user accepts (BACKEND_API 3.2's last column): extra base, unspent quote, unsold base or extra
    /// quote.
    pub residual: U256,
    /// Whether the list meets the request (an exact output its target; an exact input all of it or all but dust).
    pub complete: bool,
    /// The take of A with FOK at maxLeft on the view.
    pub take: Result<TakeOutcome, TakeRefusal>,
}

/// A list's market word, version tag, side and fee: what every walk of it shares.
#[derive(Clone, Copy, Debug)]
pub(crate) struct On<'v, 'a> {
    pub(crate) view: &'v Overlay<'a>,
    pub(crate) k: U256,
    pub(crate) tag: Tag,
    pub(crate) buy: bool,
}

impl On<'_, '_> {
    /// The list walked at `amount`, base or quote mode, no FOK, on a copy of the view.
    pub(crate) fn walk(
        &self,
        list: &TakeList,
        amount: U256,
        quote: bool,
    ) -> Result<TakeOutcome, TakeRefusal> {
        self.send(
            list,
            amount,
            if quote { mode::QUOTE } else { 0 },
            U256::ZERO,
        )
    }

    fn send(
        &self,
        list: &TakeList,
        amount: U256,
        mode_byte: u8,
        max_left: U256,
    ) -> Result<TakeOutcome, TakeRefusal> {
        let p = TakeParams {
            buy_base: self.buy,
            amount,
            mode: mode_byte,
            max_left,
            router: 0,
            tag: self.tag,
        };
        take(&mut self.view.clone(), self.k, &p, list)
    }

    fn fee_ppm(&self) -> u32 {
        self.tag.fee_ppm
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

    /// The largest unit stop bound of fills.
    fn quote_stop(&self, fills: &[SimFill], buy: bool) -> Result<U256, EngineError> {
        fills.iter().try_fold(U256::ZERO, |b, f| {
            Ok(b.max(self.unit_stop(f.q, f.tick, buy)?))
        })
    }

    /// The smallest sell stop bound of the listed orders (`all`, each filled whole) that `fills` leave units of.
    fn kept_stop(&self, all: &[SimFill], fills: &[SimFill]) -> Result<Option<U256>, EngineError> {
        let mut best: Option<U256> = None;
        for listed in all {
            let taken = fills
                .iter()
                .filter(|f| f.order == listed.order)
                .fold(0u64, |n, f| n.saturating_add(u64::from(f.units)));
            // At most a few fills of u32 units each: the sum stays far below u64::MAX.
            if taken >= u64::from(listed.units) {
                continue;
            }
            let stop = self.unit_stop(listed.q, listed.tick, false)?;
            best = Some(best.map_or(stop, |b| b.min(stop)));
        }
        Ok(best)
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

    /// The base a base-mode walk of `amount` fills, a revert at its end aside.
    fn base_filled(&self, list: &TakeList, amount: U256) -> Result<U256, TakeRefusal> {
        let p = TakeParams {
            buy_base: self.buy,
            amount,
            mode: 0,
            max_left: U256::ZERO,
            router: 0,
            tag: self.tag,
        };
        walked_base(self.view, self.k, &p, list)
    }

    /// What a quote-mode sell of budget `a` receives (0 when it reverts).
    fn received(&self, list: &TakeList, a: U256) -> U256 {
        self.walk(list, a, true)
            .map_or(U256::ZERO, |t| t.quote_amount)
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

/// The smallest a ≥ x with `pred(a)`, searched by doubling steps up to MAX_AMOUNT; `None` when `pred(MAX_AMOUNT)` fails.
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

impl On<'_, '_> {
    /// The take sent: `amount` with FOK at `tolerance`, tightened to 2^77 − 1 while the quoted book's left fits.
    fn sent(
        &self,
        list: &TakeList,
        amount: U256,
        tolerance: U256,
        quote: bool,
    ) -> (U256, Result<TakeOutcome, TakeRefusal>) {
        let mut max_left = tolerance;
        if max_left > MAX_LEFT {
            let left = self
                .walk(list, amount, quote)
                .map(|t| left_of(amount, quote, &t));
            if left.is_ok_and(|l| l <= MAX_LEFT) {
                max_left = MAX_LEFT;
            }
        }
        let mode_byte = mode::FOK | if quote { mode::QUOTE } else { 0 };
        (max_left, self.send(list, amount, mode_byte, max_left))
    }

    /// Whether a walk of `a` over `beyond` (the list and the book's next order) fills `base` and no more.
    fn stops_beyond(&self, beyond: Option<&TakeList>, a: U256, quote: bool, base: U256) -> bool {
        beyond.is_some_and(|b| self.walk(b, a, quote).is_ok_and(|t| t.base == base))
    }

    /// The request on `list`, `None` when nothing executes. `widen` false sends A' itself for an exact quote output.
    pub(crate) fn executable(
        &self,
        list: &TakeList,
        fixed: Fixed,
        widen: bool,
        beyond: Option<&TakeList>,
    ) -> Result<Option<Executable>, EngineError> {
        let (cap, all) = capacity(self.view, self.k, self.tag, self.buy, list)?;
        if cap.is_zero() {
            return Ok(None);
        }
        match fixed {
            Fixed::BaseIn(a) => {
                // The walk's base, a revert at its end aside (the take sent then reverts).
                let e = self.base_filled(list, a)?;
                if e.is_zero() {
                    return Ok(None);
                }
                let complete = e == a || e < cap || self.stops_beyond(beyond, a, false, e);
                let (max_left, take) = self.sent(list, e, U256::ZERO, false);
                Ok(Some(Executable {
                    amount: e,
                    max_left,
                    // e ≤ a: the walk fills at most its amount.
                    residual: a.saturating_sub(e),
                    complete,
                    take,
                }))
            }
            Fixed::BaseOut(b) => Ok(Some(self.base_out(list, b, cap))),
            Fixed::QuoteIn(a) => self.quote_in(list, a, cap, &all, beyond),
            Fixed::QuoteOut(x) => self.quote_out(list, x, &all, widen),
        }
    }

    fn base_out(&self, list: &TakeList, b: U256, cap: U256) -> Executable {
        if cap < b {
            let (max_left, take) = self.sent(list, cap, U256::ZERO, false);
            return Executable {
                amount: cap,
                max_left,
                residual: U256::ZERO,
                complete: false,
                take,
            };
        }
        let filled = |a: U256| self.base_filled(list, a).is_ok_and(|e| e >= b);
        let over = smallest(b, cap, filled);
        // over ≥ b: the subtraction does not saturate.
        let (max_left, take) = self.sent(list, over, over.saturating_sub(b), false);
        Executable {
            amount: over,
            max_left,
            residual: over.saturating_sub(b),
            complete: true,
            take,
        }
    }

    fn quote_in(
        &self,
        list: &TakeList,
        a: U256,
        cap: U256,
        all: &[SimFill],
        beyond: Option<&TakeList>,
    ) -> Result<Option<Executable>, EngineError> {
        let t = match self.walk(list, a, true) {
            Ok(t) if !t.base.is_zero() => t,
            Ok(_) | Err(_) => return Ok(None),
        };
        let paid = t.quote_amount;
        let complete = paid == a || t.base < cap || self.stops_beyond(beyond, a, true, t.base);
        let fixed = self
            .walk(list, paid, true)
            .is_ok_and(|again| again.base == t.base && again.quote_amount == paid);
        // paid ≤ a (OLO_INDEXING 3, note 4): no subtraction here saturates.
        let amount = if (complete && a.saturating_sub(paid) <= MAX_LEFT) || !fixed {
            a
        } else {
            paid
        };
        let left = amount.saturating_sub(paid);
        let stop = self.quote_stop(all, true)?;
        let (max_left, take) = self.sent(list, amount, left.max(stop), true);
        Ok(Some(Executable {
            amount,
            max_left,
            // paid ≤ a (OLO_INDEXING 3, note 4).
            residual: a.saturating_sub(paid),
            complete,
            take,
        }))
    }

    fn quote_out(
        &self,
        list: &TakeList,
        x: U256,
        all: &[SimFill],
        widen: bool,
    ) -> Result<Option<Executable>, EngineError> {
        let receives = |a: U256| self.received(list, a) >= x;
        let Some(over) = search_up(x, receives) else {
            let whole = self.received(list, MAX_AMOUNT);
            if whole.is_zero() {
                return Ok(None);
            }
            let Some(a) = search_up(whole, |a| self.received(list, a) >= whole) else {
                return Ok(None);
            };
            // a ≥ whole by the search: no saturation.
            let (max_left, take) = self.sent(list, a, a.saturating_sub(whole), true);
            return Ok(Some(Executable {
                amount: a,
                max_left,
                residual: U256::ZERO,
                complete: false,
                take,
            }));
        };
        let amount = if widen {
            self.widened(list, x, over, all)?
        } else {
            over
        };
        // amount ≥ x: the budget receives at least x.
        let (max_left, take) = self.sent(list, amount, amount.saturating_sub(x), true);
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

    /// A_w, then the raise to the target plus s_min.
    fn widened(
        &self,
        list: &TakeList,
        x: U256,
        over: U256,
        all: &[SimFill],
    ) -> Result<U256, EngineError> {
        let stop = self.quote_stop(all, false)?;
        // Amounts below 2^112 and a stop bound below 2^77 after the min: no saturation.
        let hi = x.saturating_add(stop.min(MAX_LEFT)).min(MAX_AMOUNT);
        let mut amount = over;
        if hi > over {
            let reference = self.walk(list, over, true);
            let same = |a: U256| match (self.walk(list, a, true), &reference) {
                (Ok(t), Ok(r)) => t.fills == r.fills,
                _ => false,
            };
            amount = if same(hi) {
                hi
            } else {
                largest_same(over, hi, same)
            };
        }
        for _ in 0..4 {
            let Ok(at) = self.walk(list, amount, true) else {
                break;
            };
            let Some(s) = self.kept_stop(all, &at.fills)? else {
                break;
            };
            // x below 2^112 and a stop bound below 2^256 / 2: the sum is compared with MAX_AMOUNT next.
            let raised = x.saturating_add(s);
            if raised <= amount || raised > MAX_AMOUNT {
                break;
            }
            let Ok(up) = self.walk(list, raised, true) else {
                break;
            };
            if up.quote_amount < x {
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
