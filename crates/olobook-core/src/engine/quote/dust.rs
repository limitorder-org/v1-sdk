//! What a take leaves as dust (TRANSACTIONS 3, "Picking orders"; BACKEND_API 3.2, 3.7): less than one unit of an order,
//! used up or not, or of a resting order still open within its limit, whose price is at most twice as bad as the take's
//! average, its quote / base before the fee. What it leaves past that is missing depth. There is this one definition:
//! the picks go on by it, a take is complete by it, and so takes, versions and markets are ranked by it. Dust is taken
//! up only by an order at most 100 bps worse than that average.
//!
//! An order far from the average says nothing of what is dust, even one the take fills: it costs its maker next to
//! nothing, whatever its unit holds. A wei of an ask at the highest price is dearer than any budget, and a bid at the
//! lowest is larger than any sale. The average weighs each price by the base filled there, so that an order moves it by
//! what it is worth, wherever it stands in the book; and a unit that is more than what is left, at a price near it, is
//! that of an order placed with 107,374,182 of them at least (OLO_INDEXING 1.2). A flip that the take does not carry
//! says nothing either.
//!
//! Before the first fill the best price on offer stands for the average, so that an amount under a unit of the best
//! orders goes on to one near them, or to none.

use alloy_primitives::U512;

use crate::protocol::amount::{add_wide, div_wide, mul_wide};
use crate::protocol::error::ArithmeticError;

/// How much worse than the average an order that takes up dust may be, bps.
const NEAR_BPS: u32 = 100;
const BPS: u32 = 10_000;

/// An order's unit to a request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Unit {
    /// The order's price × 10^43.
    pub(super) price: U512,
    /// What a unit holds of the amount the request fixes ([`super::pick::Need`]).
    pub(super) size: U512,
}

/// The worst price that is within some distance of a take's average.
#[derive(Clone, Copy, Debug)]
pub(super) struct Bound {
    buy: bool,
    price: U512,
}

impl Bound {
    pub(super) fn holds(&self, price: U512) -> bool {
        if self.buy {
            price <= self.price
        } else {
            price >= self.price
        }
    }
}

/// What tells dust from missing depth for a take, as it fills.
#[derive(Clone, Debug)]
pub(super) struct Dust<'t> {
    buy: bool,
    /// The resting orders on offer within the limit, best price first, the size of each the largest unit up to it.
    resting: &'t [Unit],
    /// The units of the flips the take carries.
    flips: Vec<Unit>,
    /// The best price on offer, the average before the first fill.
    best: U512,
    /// The exact quote × 10^43 and the base of the fills.
    quote: U512,
    base: U512,
}

impl<'t> Dust<'t> {
    /// Before the first fill of a take, of the orders `resting` within its limit; `best` the best price on offer.
    pub(super) fn new(buy: bool, resting: &'t [Unit], best: U512) -> Self {
        Self {
            buy,
            resting,
            flips: Vec::new(),
            best,
            quote: U512::ZERO,
            base: U512::ZERO,
        }
    }

    /// The take fills `base` at `price`.
    pub(super) fn fill(&mut self, price: U512, base: U512) -> Result<(), ArithmeticError> {
        self.quote = add_wide(self.quote, mul_wide(price, base)?)?;
        self.base = add_wide(self.base, base)?;
        Ok(())
    }

    /// The take carries a flip whose leg has this unit.
    pub(super) fn carry(&mut self, unit: Unit) {
        self.flips.push(unit);
    }

    /// The take leaves out a flip of this unit that it carried, and the `base` it filled of it.
    pub(super) fn leave(&mut self, unit: Unit, base: U512) -> Result<(), ArithmeticError> {
        if let Some(at) = self.flips.iter().position(|flip| *flip == unit) {
            self.flips.swap_remove(at);
            // Both were added by its fill.
            self.quote = self.quote.saturating_sub(mul_wide(unit.price, base)?);
            self.base = self.base.saturating_sub(base);
        }
        Ok(())
    }

    /// The worst price at most `parts / whole` times the average for a buy, at least that for a sale.
    fn within(&self, parts: u32, whole: u32) -> Result<Bound, ArithmeticError> {
        let (quote, base) = if self.base.is_zero() {
            (self.best, U512::from(1u8))
        } else {
            (self.quote, self.base)
        };
        let of = mul_wide(quote, U512::from(parts))?;
        let (price, rest) = div_wide(of, mul_wide(base, U512::from(whole))?)?;
        Ok(Bound {
            buy: self.buy,
            price: if rest && !self.buy {
                add_wide(price, U512::from(1u8))?
            } else {
                price
            },
        })
    }

    /// The prices at most 100 bps worse than the average: those of the orders that take up dust.
    pub(super) fn near(&self) -> Result<Bound, ArithmeticError> {
        // 10,000 ± 100: no saturation.
        let parts = if self.buy {
            BPS.saturating_add(NEAR_BPS)
        } else {
            BPS.saturating_sub(NEAR_BPS)
        };
        self.within(parts, BPS)
    }

    /// Whether `left` of an exact input is dust.
    pub(super) fn is(&self, left: U512) -> Result<bool, ArithmeticError> {
        let is_under = |unit: &Unit| left < unit.size;
        if !self.resting.last().is_some_and(is_under) && !self.flips.iter().any(is_under) {
            return Ok(false);
        }
        // At most twice as bad.
        let bound = if self.buy {
            self.within(2, 1)?
        } else {
            self.within(1, 2)?
        };
        let tells = self.resting.partition_point(|unit| bound.holds(unit.price));
        let mut tells = self.resting.iter().take(tells);
        Ok(tells.next_back().is_some_and(is_under)
            || self
                .flips
                .iter()
                .any(|unit| bound.holds(unit.price) && is_under(unit)))
    }
}
