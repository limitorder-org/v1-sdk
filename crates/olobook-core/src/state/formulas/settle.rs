//! A settle's amounts (EVENTS.md 1.8, settle; OLO_INDEXING 5.4): the fee, the maker's part and the proceeds of the
//! fills paid, the refund of what is returned; and the split of a batch call's one maker part over its sub-orders
//! (ALGORITHMS.md 6.1). The reducer applies them, and the derived layer reuses them for what a claim would pay now
//! (ALGORITHMS.md 6, 7.1, 7.3).

use alloy_primitives::U256;

use crate::protocol::amount::{div_rem, div_wide, mul_wide, narrow, widen};
use crate::protocol::error::ArithmeticError;
use crate::protocol::grid::{fee_down, quote_down};
use crate::protocol::ids::Tick;

/// `a + b`.
fn add(a: U256, b: U256, op: &'static str) -> Result<U256, ArithmeticError> {
    a.checked_add(b).ok_or(ArithmeticError { op })
}

/// `a − b`, refusing a negative result.
fn sub(a: U256, b: U256, op: &'static str) -> Result<U256, ArithmeticError> {
    a.checked_sub(b).ok_or(ArithmeticError { op })
}

/// `floor(fee × bps / 10,000)`: a maker part (EVENTS.md 1.8, 4.12).
pub(crate) fn part_of(fee: U256, maker_bps: u32) -> Result<U256, ArithmeticError> {
    let product = fee
        .checked_mul(U256::from(maker_bps))
        .ok_or(ArithmeticError { op: "maker part" })?;
    Ok(div_rem(product, U256::from(10_000u32))?.0)
}

/// What a settle pays (EVENTS.md 1.8, settle; OLO_INDEXING 5.4).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Settle {
    /// `f`: the fills paid, base wei.
    pub(crate) filled: U256,
    /// `feeDown(f, t, feePpm)`.
    pub(crate) fee: U256,
    /// `floor(fee × makerBps / 10,000)`.
    pub(crate) part: U256,
    /// An ask's `quoteDown(f, t)`, a bid's `f`.
    pub(crate) proceeds: U256,
}

impl Settle {
    /// A pool order's settle of `filled` base wei at `tick`.
    pub(crate) fn of(
        filled: U256,
        tick: Tick,
        is_bid: bool,
        fee_ppm: u32,
        maker_bps: u32,
    ) -> Result<Self, ArithmeticError> {
        let fee = fee_down(filled, tick, fee_ppm)?;
        Ok(Self {
            filled,
            fee,
            part: part_of(fee, maker_bps)?,
            proceeds: proceeds_of(filled, tick, is_bid)?,
        })
    }
}

/// What fills of `filled` base wei at `tick` pay their maker: an ask `quoteDown(f, t)` quote, a bid `f` base.
pub(crate) fn proceeds_of(filled: U256, tick: Tick, is_bid: bool) -> Result<U256, ArithmeticError> {
    if is_bid {
        Ok(filled)
    } else {
        quote_down(filled, tick)
    }
}

/// What returning `open` base wei at `tick` refunds: an ask `open` base, a bid `quoteDown(open, t)` quote.
pub(crate) fn refund_of(open: U256, tick: Tick, is_bid: bool) -> Result<U256, ArithmeticError> {
    if is_bid {
        quote_down(open, tick)
    } else {
        Ok(open)
    }
}

/// `split(part, fee)` (ALGORITHMS.md 6.1): each sub-order's share of the call's maker part, by fee, flooring, the
/// remainder to the largest fees first, never above a sub-order's own fee. `part × fee_i` is taken in 512 bits: the
/// split is exact whatever the fees (1.1).
pub(crate) fn split(part: U256, fees: [U256; 4]) -> Result<[U256; 4], ArithmeticError> {
    let total = fees
        .iter()
        .try_fold(U256::ZERO, |sum, fee| add(sum, *fee, "fees"))?;
    let mut parts = [U256::ZERO; 4];
    if total.is_zero() {
        return Ok(parts);
    }
    for (share, fee) in parts.iter_mut().zip(fees) {
        let (floor, _) = div_wide(mul_wide(widen(part), widen(fee))?, widen(total))?;
        *share = narrow(floor, "maker part split")?;
    }
    let given = parts.iter().try_fold(U256::ZERO, |sum, share| {
        add(sum, *share, "maker part split")
    })?;
    let mut rest = sub(part, given, "maker part split")?;
    let mut order = [0usize, 1, 2, 3];
    order.sort_by(|a, b| {
        let (fa, fb) = (fees.get(*a), fees.get(*b));
        fb.cmp(&fa).then(a.cmp(b))
    });
    for i in order {
        if rest.is_zero() {
            break;
        }
        let (Some(share), Some(fee)) = (parts.get_mut(i), fees.get(i)) else {
            continue;
        };
        let room = sub(*fee, *share, "maker part split")?;
        let more = rest.min(room);
        *share = add(*share, more, "maker part split")?;
        rest = sub(rest, more, "maker part split")?;
    }
    Ok(parts)
}

/// The call's one maker part, `floor(F × makerBps / 10,000)` (OLO_INDEXING 5.4).
pub(crate) fn call_part(fees: [U256; 4], maker_bps: u32) -> Result<(U256, U256), ArithmeticError> {
    let total = fees
        .iter()
        .try_fold(U256::ZERO, |sum, fee| add(sum, *fee, "fees"))?;
    Ok((total, part_of(total, maker_bps)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fees(values: [u32; 4]) -> [U256; 4] {
        values.map(U256::from)
    }

    /// Spec: ALGORITHMS 6.1 (fees 1, 1, 1, 1 at a 50 % share: part 2, floors 0, the split 1, 1, 0, 0)
    #[test]
    fn split_caps_each_share_at_its_fee() {
        assert_eq!(
            call_part(fees([1, 1, 1, 1]), 5_000),
            Ok((U256::from(4u8), U256::from(2u8)))
        );
        assert_eq!(
            split(U256::from(2u8), fees([1, 1, 1, 1])),
            Ok(fees([1, 1, 0, 0]))
        );
    }

    /// Spec: ALGORITHMS 6.1 (by fee, flooring; the remainder to the largest fees first, then the lower index)
    #[test]
    fn split_hands_the_remainder_to_the_largest_fees() {
        // F = 14, part 7: floors 1 (1.5), 2 (2.5), 2 (2.5), 0 (0.5) sum 5; the remainder 2 to index 1.
        assert_eq!(
            split(U256::from(7u8), fees([3, 5, 5, 1])),
            Ok(fees([1, 4, 2, 0]))
        );
        // F = 225, part 112: floors 74 (74.67) and 37 (37.33); the remainder 1 to the fee of 150.
        assert_eq!(
            split(U256::from(112u8), fees([150, 75, 0, 0])),
            Ok(fees([75, 37, 0, 0]))
        );
        assert_eq!(
            split(U256::ZERO, fees([0, 0, 0, 0])),
            Ok(fees([0, 0, 0, 0]))
        );
    }

    /// Spec: ALGORITHMS 6.1, 1.1 (exact whatever the fees: of 10^70 + 5, 2 × 10^70 + 3 and 7 at a 75 % share, F =
    /// 3 × 10^70 + 15 and part = 225 × 10^68 + 11, each product past 256 bits; the floors 75 × 10^68 + 3, 15 × 10^69 + 2
    /// and 5 leave 1, which goes to the largest fee)
    #[test]
    fn split_is_exact_past_256_bits() {
        let of = |n: u32, exp: u32, more: u32| {
            U256::from(n) * U256::from(10u8).pow(U256::from(exp)) + U256::from(more)
        };
        let given = [of(1, 70, 5), of(2, 70, 3), of(7, 0, 0), U256::ZERO];
        let part = of(225, 68, 11);
        assert_eq!(call_part(given, 7_500), Ok((of(3, 70, 15), part)));
        assert_eq!(
            split(part, given),
            Ok([of(75, 68, 3), of(15, 69, 3), of(5, 0, 0), U256::ZERO])
        );
    }
}
