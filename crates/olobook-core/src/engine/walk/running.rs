//! The arithmetic of a take's walk (OLO_INDEXING 3; v1-core `OloBookTakes`, whose `_accrue`, `_quoteBudget`,
//! `_quoteCap`, `_affordable` and `_finishTake` this follows step for step): the running sum aligned to its lowest
//! decade, the budget of quote mode and its cap at a decade, the whole units each order reached fills, and the end's
//! one rounding, SellBelowFee and FOK. What an order holds is the caller's to read: the view (`engine::walk`) or a list
//! resolved once (`listed`).

use alloy_primitives::{U256, U512};

use super::{SimFill, TakeOutcome};
use crate::engine::error::TakeRefusal;
use crate::engine::overlay::SimOrder;
use crate::protocol::amount::{mul_wide, pow10_wide, widen};
use crate::protocol::error::ArithmeticError;
use crate::protocol::grid::price;
use crate::protocol::ids::Tick;
use crate::protocol::params::mode;

/// The exact sum's limit (`SUM_LIMIT`).
const SUM_LIMIT: U256 = U256::from_limbs([0, 0, 0, 1 << 43]);
/// A quote budget's whole part past this reverts AmountOverflow (2^126).
const BUDGET_LIMIT: U256 = U256::from_limbs([0, 1 << 62, 0, 0]);
/// The decade at which a mantissa is quote wei (`EXP_OFFSET`).
const UNIT_DECADE: u32 = 43;
/// Parts per million.
const PPM: u64 = 1_000_000;

/// The walk's running state (`Walk`): the base left to fill (all ones in quote mode), the exact quote of the fills at
/// their lowest decade, and in quote mode the most that sum may reach there.
#[derive(Clone, Copy, Debug)]
pub(super) struct Walk {
    pub(super) remaining: U256,
    sum: U256,
    low: u32,
    cap: U256,
    quote_mode: bool,
    buy: bool,
    amount: U256,
    max_left: U256,
    fee_ppm: u32,
    fok: bool,
}

pub(super) fn arith(op: &'static str) -> TakeRefusal {
    TakeRefusal::Arithmetic(ArithmeticError { op })
}

pub(super) fn pow10(exp: u32) -> Result<U256, TakeRefusal> {
    Ok(crate::protocol::amount::pow10(exp)?)
}

pub(super) fn mul(a: U256, b: U256) -> Result<U256, TakeRefusal> {
    a.checked_mul(b).ok_or(arith("walk mul"))
}

fn div(a: U256, b: U256) -> Result<U256, TakeRefusal> {
    a.checked_div(b).ok_or(arith("walk div"))
}

pub(super) fn sub(a: U256, b: U256) -> Result<U256, TakeRefusal> {
    a.checked_sub(b).ok_or(arith("walk sub"))
}

pub(super) fn add(a: U256, b: U256) -> Result<U256, TakeRefusal> {
    a.checked_add(b).ok_or(arith("walk add"))
}

fn div_up(a: U256, b: U256) -> Result<U256, TakeRefusal> {
    let q = div(a, b)?;
    if mul(q, b)? == a {
        Ok(q)
    } else {
        add(q, U256::from(1u8))
    }
}

impl Walk {
    /// A walk of `amount` at the start: base wei, or quote wei with `mode::QUOTE`; FOK with `mode::FOK`, at `max_left`.
    pub(super) fn new(
        buy: bool,
        fee_ppm: u32,
        amount: U256,
        mode_byte: u8,
        max_left: U256,
    ) -> Self {
        let quote_mode = mode_byte & mode::QUOTE != 0;
        Self {
            remaining: if quote_mode { U256::MAX } else { amount },
            sum: U256::ZERO,
            low: 0,
            cap: U256::ZERO,
            quote_mode,
            buy,
            amount,
            max_left,
            fee_ppm,
            fok: mode_byte & mode::FOK != 0,
        }
    }

    /// This walk as a take of `amount` stands after the same fills, for an amount that fills them too.
    pub(super) fn resized(self, amount: U256) -> Result<Self, TakeRefusal> {
        let mut walk = Self { amount, ..self };
        if self.quote_mode {
            // The cap the fills left is the budget's at their lowest decade.
            if !self.sum.is_zero() {
                walk.cap = walk.cap_at(self.low)?;
            }
        } else {
            walk.remaining = sub(amount, self.base()?)?;
        }
        Ok(walk)
    }

    /// The base filled so far.
    pub(super) fn base(&self) -> Result<U256, TakeRefusal> {
        let start = if self.quote_mode {
            U256::MAX
        } else {
            self.amount
        };
        sub(start, self.remaining)
    }

    /// What is left of the amount: base in base mode; in quote mode `n × 10^43 − y × sum`, the exact quote the budget
    /// `n / y` still pays or receives, × `y × 10^43`.
    pub(super) fn left(&self) -> Result<U512, TakeRefusal> {
        if !self.quote_mode {
            return Ok(widen(self.remaining));
        }
        let (n, y) = self.budget()?;
        let sum = mul_wide(widen(self.sum), pow10_wide(self.low)?)?;
        let used = mul_wide(sum, widen(y))?;
        // The walk keeps the sum within the budget.
        Ok(mul_wide(widen(n), pow10_wide(UNIT_DECADE)?)?.saturating_sub(used))
    }

    /// `_accrue`: a fill of `amount` base wei at `tick` added to the sum when its decade is not the sum's.
    pub(super) fn accrue(&mut self, amount: U256, tick: Tick) -> Result<(), TakeRefusal> {
        let p = price(tick);
        let v = mul(amount, U256::from(p.mantissa))?;
        if self.sum.is_zero() {
            self.sum = v;
            self.low = p.decade;
            return Ok(());
        }
        if p.decade > self.low {
            // decade > low on this branch.
            let f = pow10(p.decade.saturating_sub(self.low))?;
            if v > div(SUM_LIMIT, f)? {
                return Err(TakeRefusal::AmountOverflow);
            }
            self.sum = add(self.sum, mul(v, f)?)?;
        } else {
            // decade < low here: the caller adds a fill in the sum's decade itself.
            let f = pow10(self.low.saturating_sub(p.decade))?;
            if self.sum > div(SUM_LIMIT, f)? {
                return Err(TakeRefusal::AmountOverflow);
            }
            self.sum = add(mul(self.sum, f)?, v)?;
            self.low = p.decade;
        }
        if self.sum >= SUM_LIMIT {
            return Err(TakeRefusal::AmountOverflow);
        }
        Ok(())
    }

    /// `_quoteBudget`: Q* = n / y.
    pub(super) fn budget(&self) -> Result<(U256, U256), TakeRefusal> {
        let ppm = U256::from(PPM);
        let fee = U256::from(self.fee_ppm);
        if !self.buy {
            let rest = sub(ppm, fee)?;
            let rest = if rest.is_zero() {
                U256::from(1u8)
            } else {
                rest
            };
            return Ok((mul(self.amount, ppm)?, rest));
        }
        if fee.is_zero() {
            return Ok((self.amount, U256::from(1u8)));
        }
        let n1 = div(mul(self.amount, ppm)?, add(ppm, fee)?)?;
        let n2 = mul(sub(sub(self.amount, n1)?, U256::from(1u8))?, ppm)?;
        Ok(if mul(n1, fee)? >= n2 {
            (n1, U256::from(1u8))
        } else {
            (n2, fee)
        })
    }

    /// `_quoteCap`: the most the sum may reach aligned at `decade`.
    pub(super) fn cap_at(&self, decade: u32) -> Result<U256, TakeRefusal> {
        let (n, y) = self.budget()?;
        let whole = div(n, y)?;
        if whole > BUDGET_LIMIT {
            return Err(TakeRefusal::AmountOverflow);
        }
        if decade >= UNIT_DECADE {
            return div(whole, pow10(decade.saturating_sub(UNIT_DECADE))?);
        }
        // decade < 43 on this branch.
        let k = pow10(UNIT_DECADE.saturating_sub(decade))?;
        let rem = n.checked_rem(y).ok_or(arith("walk rem"))?;
        add(mul(whole, k)?, div(mul(rem, k)?, y)?)
    }

    /// `_affordable`: the most of `open` units at `tick`, each `unit` base wei, the budget still affords.
    pub(super) fn affordable(
        &mut self,
        open: u32,
        unit: U256,
        tick: Tick,
    ) -> Result<U256, TakeRefusal> {
        let p = price(tick);
        let per_unit = mul(unit, U256::from(p.mantissa))?;
        // Each decade difference below is taken on the branch that orders the two decades.
        let room = if !self.sum.is_zero() && p.decade >= self.low {
            div(
                div(sub(self.cap, self.sum)?, per_unit)?,
                pow10(p.decade.saturating_sub(self.low))?,
            )?
        } else {
            let mut scaled = U256::ZERO;
            if !self.sum.is_zero() {
                // A lower decade than the sum's on this branch.
                let f = pow10(self.low.saturating_sub(p.decade))?;
                if self.sum > div(SUM_LIMIT, f)? {
                    return Err(TakeRefusal::AmountOverflow);
                }
                scaled = mul(self.sum, f)?;
            }
            let cap = self.cap_at(p.decade)?;
            let room = div(sub(cap, scaled)?, per_unit)?;
            if !room.is_zero() {
                self.cap = cap;
            }
            room
        };
        Ok(room.min(U256::from(open)))
    }

    /// One order reached by an entry: skipped (nothing open, the taker's own side, worse than the entry's tick) or
    /// filled with the whole units base mode or the budget allows. Returns the units taken.
    pub(super) fn reach(&mut self, order: SimOrder, entry_tick: u32) -> Result<u32, TakeRefusal> {
        let worse = if self.buy {
            order.tick.0 > entry_tick
        } else {
            order.tick.0 < entry_tick
        };
        if order.open == 0 || order.is_bid == self.buy || worse {
            return Ok(0);
        }
        let unit = pow10(u32::from(order.q))?;
        let x = if self.quote_mode {
            self.affordable(order.open, unit, order.tick)?
        } else {
            div(self.remaining, unit)?.min(U256::from(order.open))
        };
        let units = u32::try_from(x).map_err(|_| arith("walk units"))?;
        if units == 0 {
            return Ok(0);
        }
        self.absorb(x, unit, order.tick)?;
        Ok(units)
    }

    /// `x` units of `unit` base wei at `tick` taken: the base left, and the exact sum.
    pub(super) fn absorb(&mut self, x: U256, unit: U256, tick: Tick) -> Result<(), TakeRefusal> {
        let amount = mul(x, unit)?;
        self.remaining = sub(self.remaining, amount)?;
        let p = price(tick);
        if p.decade == self.low {
            self.sum = add(self.sum, mul(amount, U256::from(p.mantissa))?)?;
        } else {
            self.accrue(amount, tick)?;
        }
        Ok(())
    }

    /// The quote of the fills rounded once, and its fee: (quote, fee, what a buy pays or a sell receives); a sell whose
    /// fee is at least its quote refused.
    pub(super) fn amounts(&self) -> Result<(U256, U256, U256), TakeRefusal> {
        let ppm = U256::from(self.fee_ppm);
        // low ≥ 43 on the first branch, below it on the second: neither difference saturates.
        let (quote, fee) = if self.low >= UNIT_DECADE {
            let quote = mul(self.sum, pow10(self.low.saturating_sub(UNIT_DECADE))?)?;
            (quote, div_up(mul(quote, ppm)?, U256::from(PPM))?)
        } else {
            let d = pow10(UNIT_DECADE.saturating_sub(self.low))?;
            let quote = if self.buy {
                div_up(self.sum, d)?
            } else {
                div(self.sum, d)?
            };
            (
                quote,
                div_up(mul(self.sum, ppm)?, mul(U256::from(PPM), d)?)?,
            )
        };
        if self.buy {
            return Ok((quote, fee, add(quote, fee)?));
        }
        if fee >= quote {
            return Err(TakeRefusal::SellBelowFee);
        }
        Ok((quote, fee, sub(quote, fee)?))
    }

    /// `_finishTake` after `fills`, the walk's: the quote rounded once, SellBelowFee, FOK.
    pub(super) fn finish(self, fills: Vec<SimFill>) -> Result<TakeOutcome, TakeRefusal> {
        if fills.is_empty() {
            if self.fok && self.amount > self.max_left {
                return Err(TakeRefusal::FokNotFilled);
            }
            return Ok(TakeOutcome::default());
        }
        let (quote, fee, quote_amount) = self.amounts()?;
        if self.fok {
            let left = if self.quote_mode {
                sub(self.amount, quote_amount)?
            } else {
                self.remaining
            };
            if left > self.max_left {
                return Err(TakeRefusal::FokNotFilled);
            }
        }
        Ok(TakeOutcome {
            base: self.base()?,
            quote,
            fee,
            quote_amount,
            fills,
        })
    }
}
