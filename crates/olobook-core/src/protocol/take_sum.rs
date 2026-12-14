//! A take's exact sum (EVENTS.md 4.11; OLO_INDEXING 3, 5.6): `Q = Σ units × 10^q × P(t)` over its fill records, each
//! at its order's tick, as one exact rational `Q_num / 10^43`; the quote rounds once (up for a buy, down for a sell)
//! and the fee is `ceil(Q × feePpm / 10^6)`.

use alloy_primitives::{U256, U512};

use crate::protocol::amount::{add_wide, div_wide, mul, mul_wide, narrow, pow10, pow10_wide};
use crate::protocol::error::ArithmeticError;
use crate::protocol::grid::price;
use crate::protocol::ids::Tick;

/// The power of ten under every price: `P(t) = m × 10^d / 10^43`.
const PRICE_SCALE: u32 = 43;
/// The power of ten under a fee: the price's 10^43 times the ppm's 10^6.
const FEE_SCALE: u32 = 49;

/// A take's base, quote and fee as the book computes them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TakeSum {
    /// `Σ units × 10^q`, base wei.
    pub base: U256,
    /// The quote before the fee: `ceil(Q)` for a buy, `floor(Q)` for a sell.
    pub quote: U256,
    /// `ceil(Q × feePpm / 10^6)`.
    pub fee: U256,
}

/// The sum of a take's records, each `(units, q, the tick of the order it filled)`. Every logged take fits 512 bits
/// (q ≤ 25, EVENTS.md 3.1.4; a maker tick's decade ≤ 73, OLO_INDEXING 1.2); a sum past them is an error, never a
/// wrap.
pub fn take_sum(
    records: impl IntoIterator<Item = (u32, u8, Tick)>,
    buy: bool,
    fee_ppm: u32,
) -> Result<TakeSum, ArithmeticError> {
    let (mut base, mut numerator) = (U256::ZERO, U512::ZERO);
    for (units, q, tick) in records {
        let amount = mul(U256::from(units), pow10(u32::from(q))?)?;
        base = base
            .checked_add(amount)
            .ok_or(ArithmeticError { op: "take base" })?;
        let p = price(tick);
        let unit_value = mul_wide(U512::from(units), pow10_wide(u32::from(q))?)?;
        let term = mul_wide(
            mul_wide(unit_value, U512::from(p.mantissa))?,
            pow10_wide(p.decade)?,
        )?;
        numerator = add_wide(numerator, term)?;
    }
    let scale = pow10_wide(PRICE_SCALE)?;
    let (floor, inexact) = div_wide(numerator, scale)?;
    let quote = if buy && inexact {
        add_wide(floor, U512::from(1u8))?
    } else {
        floor
    };
    let fee_top = mul_wide(numerator, U512::from(fee_ppm))?;
    let (fee_floor, fee_inexact) = div_wide(fee_top, pow10_wide(FEE_SCALE)?)?;
    let fee = if fee_inexact {
        add_wide(fee_floor, U512::from(1u8))?
    } else {
        fee_floor
    };
    Ok(TakeSum {
        base,
        quote: narrow(quote, "take quote")?,
        fee: narrow(fee, "take fee")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 6/6 decimals at 50 ppm; an ask of q 4 at tick 34,334,567 (P 2.34567) and a bid of q 4 at 34,334,467 (P 2.34467).
    const ASK: Tick = Tick(34_334_567);
    const BID: Tick = Tick(34_334_467);

    fn sum(records: &[(u32, u8, Tick)], buy: bool) -> TakeSum {
        take_sum(records.iter().copied(), buy, 50).unwrap()
    }

    fn take(base: u64, quote: u64, fee: u64) -> TakeSum {
        TakeSum {
            base: U256::from(base),
            quote: U256::from(quote),
            fee: U256::from(fee),
        }
    }

    /// Spec: OI 3 (worked: "sell 1,111,000 base | (1,110,000, 2,602,452); quote 2,602,583, fee 131")
    #[test]
    fn sell_rounds_the_quote_down_and_the_fee_up() {
        assert_eq!(
            sum(&[(111, 4, BID)], false),
            take(1_110_000, 2_602_583, 131)
        );
    }

    /// Spec: OI 3 (worked: "buy 1,111,000 base | (1,110,000, 2,603,825)"; B' = 1,120,000 -> (1,120,000, 2,627,283))
    #[test]
    fn buy_rounds_both_up() {
        // Q = 1,110,000 × 2.34567 = 2,603,693.7: quote 2,603,694, fee ceil(130.18...) = 131, paid 2,603,825.
        assert_eq!(sum(&[(111, 4, ASK)], true), take(1_110_000, 2_603_694, 131));
        // Q = 2,627,150.4: quote 2,627,151, fee 132, paid 2,627,283.
        assert_eq!(sum(&[(112, 4, ASK)], true), take(1_120_000, 2_627_151, 132));
    }

    /// Spec: OI 3 (worked: with a q-0 ask of 5,000 at tick 34,334,568 after the q-4 ask, a buy of 1,111,000 base
    /// fills exactly (1,111,000, 2,606,171): one rounding over both fills)
    #[test]
    fn one_rounding_over_every_record() {
        let got = sum(&[(111, 4, ASK), (1_000, 0, Tick(34_334_568))], true);
        assert_eq!(got, take(1_111_000, 2_606_040, 131));
    }

    /// Spec: EVENTS 4.11 (fills on both sides of a decade boundary: one exact sum)
    #[test]
    fn records_in_two_decades() {
        // Tick 34,199,999: d = 37, m = 999,999, P = 0.999999; tick 34,200,000: d = 38, P = 1.
        // Q = 3 × 0.999999 + 5 × 1 = 7.999997: a buy pays ceil 8, a sell gets floor 7; fee ceil(Q × 1e-6 × 50)... = 1.
        let records = [(3, 0, Tick(34_199_999)), (5, 0, Tick(34_200_000))];
        assert_eq!(sum(&records, true), take(8, 8, 1));
        assert_eq!(sum(&records, false), take(8, 7, 1));
        assert_eq!(take_sum(records, false, 0), Ok(take(8, 7, 0)));
    }
}
