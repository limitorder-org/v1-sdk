//! What a request fixes, as room that the fills of a take use up (OLO_INDEXING 3, 6; BACKEND_API 3.2), in exact
//! integers: base, or exact quote with a budget's fee, or with what a sale is to receive after its own.

use alloy_primitives::U512;

use crate::engine::book::BookOrder;
use crate::engine::error::EngineError;
use crate::engine::quote::dust::Unit;
use crate::engine::walk::budget;
use crate::protocol::amount::{add_wide, div_wide, mul_wide, pow10_wide, widen};
use crate::protocol::error::ArithmeticError;
use crate::protocol::grid::price as price_at;
use crate::protocol::intent::Fixed;

/// `P(t)`'s denominator is 10^43 (OLO_INDEXING 1.2): exact quotes are held × 10^43.
const PRICE_DECADES: u32 = 43;
const PPM: u64 = 1_000_000;

/// What a request fixes, as room its fills use up: base, or exact quote × 10^43.
#[derive(Clone, Copy, Debug)]
pub(in crate::engine::quote) struct Need {
    pub(super) buy: bool,
    pub(super) room: U512,
    /// Whether the room is of quote, each wei of it weighing `per_quote` (a budget's fee): else of base.
    per_quote: Option<U512>,
    /// An exact output: the last unit may pass the target.
    pub(super) up: bool,
    /// The quote a sale is to receive, and its fee, ppm.
    receives: Option<(U512, U512)>,
}

impl Need {
    /// The room of `fixed` at `fee_ppm`: a budget's is the most exact quote it pays or receives (OLO_INDEXING 3, `Q*`),
    /// a sale's for an exact quote output what is worth it after the fee whatever its two roundings take.
    pub(in crate::engine::quote) fn of(fixed: Fixed, fee_ppm: u32) -> Result<Self, EngineError> {
        let scale = pow10_wide(PRICE_DECADES)?;
        let need = |room, per_quote| Self {
            buy: fixed.buy(),
            room,
            per_quote,
            up: fixed.exact_out(),
            receives: None,
        };
        Ok(match fixed {
            Fixed::BaseIn(x) | Fixed::BaseOut(x) => need(widen(x), None),
            Fixed::QuoteIn(q) => {
                let (n, y) = budget(true, q, fee_ppm)?;
                need(mul_wide(widen(n), scale)?, Some(widen(y)))
            }
            Fixed::QuoteOut(x) => {
                // feePpm ≤ 1,000,000: 10^6 − feePpm ≥ 0, and 0 is taken as 1 as the book takes it.
                let rest = PPM.saturating_sub(u64::from(fee_ppm)).max(1);
                let least = add_wide(widen(x), U512::from(2u8))?;
                let top = mul_wide(mul_wide(least, U512::from(PPM))?, scale)?;
                Self {
                    receives: Some((widen(x), U512::from(fee_ppm))),
                    ..need(ceil_div(top, U512::from(rest))?, Some(U512::from(1u8)))
                }
            }
        })
    }

    /// An order's unit to the request.
    pub(in crate::engine::quote) fn unit(
        &self,
        order: &BookOrder,
    ) -> Result<Unit, ArithmeticError> {
        let p = price_at(order.order.tick);
        let price = mul_wide(U512::from(p.mantissa), pow10_wide(p.decade)?)?;
        let base = pow10_wide(u32::from(order.order.q))?;
        let size = match self.per_quote {
            None => base,
            Some(weight) => mul_wide(mul_wide(base, price)?, weight)?,
        };
        Ok(Unit { price, size })
    }

    /// What `base` at `price` gives the taker: the base to a buy, its exact quote × 10^43 to a sale.
    pub(super) fn gives(&self, price: U512, base: U512) -> Result<U512, ArithmeticError> {
        if self.buy {
            Ok(base)
        } else {
            mul_wide(base, price)
        }
    }

    /// What an order gives the taker, all that it has open.
    pub(in crate::engine::quote) fn gives_whole(
        &self,
        order: &BookOrder,
    ) -> Result<U512, EngineError> {
        let base = widen(order.open_base()?);
        Ok(self.gives(self.unit(order)?.price, base)?)
    }

    /// The room left once the fills use `used`: none when they receive what the request asks for as they are, though a
    /// little is kept for the roundings of another take.
    pub(super) fn left(&self, used: U512) -> Result<U512, ArithmeticError> {
        // An exact output's last unit may pass its target.
        let left = self.room.saturating_sub(used);
        let Some((amount, fee_ppm)) = self.receives.filter(|_| !left.is_zero()) else {
            return Ok(left);
        };
        // OLO_INDEXING 3: the exact sum rounded down, its fee rounded up.
        let scale = pow10_wide(PRICE_DECADES)?;
        let (quote, _) = div_wide(used, scale)?;
        let fee = ceil_div(mul_wide(used, fee_ppm)?, mul_wide(scale, U512::from(PPM))?)?;
        // A fee past the quote receives nothing.
        Ok(if quote.saturating_sub(fee) >= amount {
            U512::ZERO
        } else {
            left
        })
    }
}

pub(super) fn ceil_div(a: U512, b: U512) -> Result<U512, ArithmeticError> {
    match div_wide(a, b)? {
        (q, true) => add_wide(q, U512::from(1u8)),
        (q, false) => Ok(q),
    }
}
