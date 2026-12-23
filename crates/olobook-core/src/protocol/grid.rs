//! The price grid (OLO_INDEXING notation and 1.2; ALGORITHMS.md 1.1): a tick `t = d × 900,000 + j` is the price
//! `P(t) = (100,000 + j) × 10^(d − 43)` quote wei per base wei; makers rest only on maker ticks; a resting order is
//! worth at least its market's minQuote; a market's spacing gives its maker prices' significant figures (OLO_INDEXING
//! 1.1); a price is the tick at or below it (core `PriceGrid.tickAtOrBelow`) or at or above it (BACKEND_API 1.2: a
//! buy's limit price rounds down, a sell's up).

use alloy_primitives::{U256, U512};

use crate::protocol::amount::{
    UNITS_LIMIT, div_rem, div_wide, mul, mul_wide, narrow, pow10, pow10_wide, widen,
};
use crate::protocol::error::ArithmeticError;
use crate::protocol::ids::Tick;

/// The lowest tick a maker rests at, decade 4 (OLO_INDEXING 1.2, `MIN_MAKER_TICK`).
pub const MIN_MAKER_TICK: Tick = Tick(3_600_000);
/// The highest tick (OLO_INDEXING 1.2, `MAX_TICK`).
pub const MAX_TICK: Tick = Tick(66_599_999);

/// Steps in a decade of the grid.
const STEPS_PER_DECADE: u32 = 900_000;
/// The mantissa of a decade's first step.
const MANTISSA_BASE: u32 = 100_000;
/// The decade whose prices are the mantissa itself: `P(t) = m × 10^(d − 43)`.
const UNIT_DECADE: u32 = 43;

/// A tick's price as its mantissa and decade: `P(t) = mantissa × 10^(decade − 43)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Price {
    /// `m = 100,000 + j`.
    pub mantissa: u32,
    /// `d`.
    pub decade: u32,
}

/// The price of tick `t` (OLO_INDEXING notation).
pub fn price(t: Tick) -> Price {
    let decade = t.0 / STEPS_PER_DECADE;
    let step = t.0 % STEPS_PER_DECADE;
    // step < 900,000, so the mantissa is below 1,000,000: the sum never saturates.
    Price {
        mantissa: MANTISSA_BASE.saturating_add(step),
        decade,
    }
}

/// Whether a maker may rest at `t` in a market of `spacing`: `3,600,000 ≤ t ≤ 66,599,999` and `t % spacing = 0`
/// (OLO_INDEXING 1.2, "Maker ticks"). A spacing of 0 names no market, and no tick is a maker tick of it.
pub fn is_maker_tick(t: Tick, spacing: u32) -> bool {
    MIN_MAKER_TICK <= t && t <= MAX_TICK && t.0.checked_rem(spacing) == Some(0)
}

/// Whether `stored` base wei at `t` are worth at least `min_quote` quote wei, `stored × P(t) ≥ minQuote`, checked
/// without a division as the book checks it (OLO_INDEXING 1.2, "minQuote"): `stored × m × 10^(d − 43) ≥ minQuote`
/// when `d ≥ 43`, else `stored × m ≥ minQuote × 10^(43 − d)`. A stored amount of 0 never is. In 512 bits, so exact for
/// any two 256-bit amounts (ALGORITHMS.md 1.1, 7.3 condition 4).
pub fn meets_min_quote(stored: U256, t: Tick, min_quote: U256) -> Result<bool, ArithmeticError> {
    if stored.is_zero() {
        return Ok(false);
    }
    let p = price(t);
    let value = mul_wide(widen(stored), U512::from(p.mantissa))?;
    let min_quote = widen(min_quote);
    match p.decade.checked_sub(UNIT_DECADE) {
        Some(up) => Ok(mul_wide(value, pow10_wide(up)?)? >= min_quote),
        // This arm is `decade < 43`: the subtraction is exact.
        None => {
            let scale = pow10_wide(UNIT_DECADE.saturating_sub(p.decade))?;
            Ok(value >= mul_wide(min_quote, scale)?)
        }
    }
}

/// `a × P(t) × num / den` as its floor and whether that dropped a remainder, exactly: with `P(t) = m × 10^(d − 43)`,
/// the power of ten goes to the numerator when `d ≥ 43` and to the denominator otherwise (OLO_INDEXING notation:
/// "multiply by 10^(d - 43) when d >= 43, else divide by 10^(43 - d) last"). In 512 bits, a 256-bit `a` times every
/// factor a tick and a ppm can give fits.
fn scaled(a: U256, t: Tick, num: u32, den: u32) -> Result<(U512, bool), ArithmeticError> {
    let p = price(t);
    let mut top = mul_wide(mul_wide(widen(a), U512::from(p.mantissa))?, U512::from(num))?;
    let mut bottom = U512::from(den);
    match p.decade.checked_sub(UNIT_DECADE) {
        Some(up) => top = mul_wide(top, pow10_wide(up)?)?,
        // This arm is `decade < 43`: the subtraction is exact.
        None => bottom = mul_wide(bottom, pow10_wide(UNIT_DECADE.saturating_sub(p.decade))?)?,
    }
    div_wide(top, bottom)
}

/// `quoteDown(a, t) = floor(a × P(t))` (OLO_INDEXING notation; ALGORITHMS.md 1.1): an ask's proceeds, a bid's
/// refund, a fill's display quote.
pub fn quote_down(a: U256, t: Tick) -> Result<U256, ArithmeticError> {
    let (floor, _) = scaled(a, t, 1, 1)?;
    narrow(floor, "quoteDown")
}

/// `quoteUp(a, t) = ceil(a × P(t))` (OLO_INDEXING notation; ALGORITHMS.md 1.1): a bid's escrow.
pub fn quote_up(a: U256, t: Tick) -> Result<U256, ArithmeticError> {
    let (floor, inexact) = scaled(a, t, 1, 1)?;
    let ceil = if inexact {
        floor
            .checked_add(U512::from(1u8))
            .ok_or(ArithmeticError { op: "quoteUp" })?
    } else {
        floor
    };
    narrow(ceil, "quoteUp")
}

/// The largest base amount `x` whose escrow `quoteUp(x, t)` is at most `quote`: `floor(quote / P(t))`, since
/// `ceil(x × P(t)) ≤ quote` exactly when `x × P(t) ≤ quote` (ALGORITHMS.md 7.3, condition 4: the largest bid a
/// quote amount escrows), with `P(t) = m × 10^(d − 43)` as `scaled` takes it.
pub fn base_within(quote: U256, t: Tick) -> Result<U256, ArithmeticError> {
    let p = price(t);
    let mut top = widen(quote);
    let mut bottom = U512::from(p.mantissa);
    match p.decade.checked_sub(UNIT_DECADE) {
        Some(up) => bottom = mul_wide(bottom, pow10_wide(up)?)?,
        // This arm is `decade < 43`: the subtraction is exact.
        None => top = mul_wide(top, pow10_wide(UNIT_DECADE.saturating_sub(p.decade))?)?,
    }
    let (floor, _) = div_wide(top, bottom)?;
    narrow(floor, "baseWithin")
}

/// `feeDown(a, t, ppm) = floor(a × P(t) × ppm / 10^6)` (OLO_INDEXING notation; ALGORITHMS.md 1.1): a settle's fee.
pub fn fee_down(a: U256, t: Tick, fee_ppm: u32) -> Result<U256, ArithmeticError> {
    let (floor, _) = scaled(a, t, fee_ppm, 1_000_000)?;
    narrow(floor, "feeDown")
}

/// An amount as an order stores it (OLO_INDEXING 1.2, `toUnits`): `units × 10^q`, `units < 2^30`, `q` the smallest
/// such exponent, by the book's own loop (4 decimal digits at a time, then 1). The amount given less the amount
/// stored never leaves the maker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stored {
    /// The exponent.
    pub q: u8,
    /// The units of `10^q`, below 2^30.
    pub units: u32,
}

impl Stored {
    /// `toUnits(amount)`.
    pub fn of(amount: U256) -> Result<Self, ArithmeticError> {
        let limit = U256::from(UNITS_LIMIT);
        let four_digits = mul(limit, U256::from(10_000u32))?;
        let overflow = || ArithmeticError { op: "toUnits" };
        let (mut units, mut q) = (amount, 0u8);
        while units >= four_digits {
            units = div_rem(units, U256::from(10_000u32))?.0;
            q = q.checked_add(4).ok_or_else(overflow)?;
        }
        while units >= limit {
            units = div_rem(units, U256::from(10u8))?.0;
            q = q.checked_add(1).ok_or_else(overflow)?;
        }
        let units = u32::try_from(units).map_err(|_| overflow())?;
        Ok(Self { q, units })
    }

    /// The amount stored, `units × 10^q` base wei.
    pub fn amount(&self) -> Result<U256, ArithmeticError> {
        mul(U256::from(self.units), pow10(u32::from(self.q))?)
    }
}

/// The lowest tick (OLO_INDEXING 1.2: ticks run 1 .. 66,599,999; tick 0 is never a price).
pub const MIN_TICK: Tick = Tick(1);

/// A tick moved onto the spacing's grid (core `PriceGrid.snap`): down, or up when `up` and it is off the grid. A
/// spacing of 0 names no market and moves nothing.
pub fn snap(t: Tick, spacing: u32, up: bool) -> Tick {
    let r = t.0.checked_rem(spacing).unwrap_or(0);
    if r == 0 {
        return t;
    }
    // r < spacing ≤ t.0 + spacing: the result is a multiple of spacing near t, below 2^32 for every tick below 2^26.
    let down = t.0.saturating_sub(r);
    Tick(if up {
        down.saturating_add(spacing)
    } else {
        down
    })
}

/// The tick of price `mantissa × 10^exp10`, the mantissa 100,000 .. 999,999 (core `PriceGrid.tickAt`); `None` off the
/// grid.
pub fn tick_at(mantissa: u32, exp10: i32) -> Option<Tick> {
    if !(MANTISSA_BASE..MANTISSA_BASE.saturating_mul(10)).contains(&mantissa) {
        return None;
    }
    let decade = u32::try_from(exp10.checked_add(i32::try_from(UNIT_DECADE).ok()?)?).ok()?;
    let t = decade
        .checked_mul(STEPS_PER_DECADE)?
        .checked_add(mantissa.checked_sub(MANTISSA_BASE)?)?;
    (t <= MAX_TICK.0).then_some(Tick(t))
}

/// The highest tick whose price is at most `mantissa × 10^exp10`, clamped to 1 .. MAX_TICK (core
/// `PriceGrid.tickAtOrBelow`: the mantissa normalized to six figures, its dropped digits rounding down); `None` for a
/// mantissa of 0. Above the grid's top it is MAX_TICK, at or below the price; below P(1) the clamp is tick 1, whose
/// price is above it, as the core's function gives it (its Solidity vectors hold both ends): a caller that needs the
/// tick at or below compares the tick's price, as `engine::ladder::limit_tick` does.
pub fn tick_at_or_below(mantissa: U256, exp10: i32) -> Option<Tick> {
    if mantissa.is_zero() {
        return None;
    }
    let base = U256::from(MANTISSA_BASE);
    let top = U256::from(MANTISSA_BASE.saturating_mul(10));
    let (mut m, mut e) = (mantissa, i64::from(exp10));
    // Each step moves one digit; a U256 has at most 78: e stays within i64.
    while m >= top {
        m = m.checked_div(U256::from(10u8))?;
        e = e.checked_add(1)?;
    }
    while m < base {
        m = m.checked_mul(U256::from(10u8))?;
        e = e.checked_sub(1)?;
    }
    let m = u32::try_from(m).ok()?;
    let d = e.checked_add(i64::from(UNIT_DECADE))?;
    if d < 0 || (d == 0 && m == MANTISSA_BASE) {
        return Some(MIN_TICK);
    }
    let decade = u32::try_from(d).ok()?;
    if decade > MAX_TICK.0 / STEPS_PER_DECADE {
        return Some(MAX_TICK);
    }
    Some(Tick(
        decade
            .checked_mul(STEPS_PER_DECADE)?
            .checked_add(m.checked_sub(MANTISSA_BASE)?)?,
    ))
}

/// The lowest tick whose price is at least `mantissa × 10^exp10`: the mantissa normalized to six figures, its dropped
/// digits rounding up (BACKEND_API 1.2: a sell's limit price rounds up). A ceiling of a ceiling is the ceiling of the
/// whole, so the normalization rounds once; a mantissa that rounds up to 1,000,000 is the next decade's first step, and
/// its tick is the one after the decade's last. Below P(1) it is tick 1, the lowest, at or above the price. `None`
/// above P(MAX_TICK), the grid's top, where no tick is at or above the price, and for a mantissa of 0.
pub fn tick_at_or_above(mantissa: U256, exp10: i32) -> Option<Tick> {
    if mantissa.is_zero() {
        return None;
    }
    let base = U256::from(MANTISSA_BASE);
    let top = U256::from(MANTISSA_BASE.saturating_mul(10));
    let ten = U256::from(10u8);
    let (mut m, mut e) = (mantissa, i64::from(exp10));
    // Each step moves one digit; a U256 has at most 78: e stays within i64.
    while m >= top {
        let (q, r) = div_rem(m, ten).ok()?;
        m = if r.is_zero() {
            q
        } else {
            q.checked_add(U256::from(1u8))?
        };
        e = e.checked_add(1)?;
    }
    while m < base {
        m = m.checked_mul(ten)?;
        e = e.checked_sub(1)?;
    }
    let m = u32::try_from(m).ok()?;
    let d = e.checked_add(i64::from(UNIT_DECADE))?;
    if d < 0 {
        return Some(MIN_TICK);
    }
    let decade = u32::try_from(d).ok()?;
    // Past the top decade: no tick's price is at or above it.
    if decade > MAX_TICK.0 / STEPS_PER_DECADE {
        return None;
    }
    // Decade 0's first step is tick 0, no price: the lowest tick at or above it is tick 1.
    let t = decade
        .checked_mul(STEPS_PER_DECADE)?
        .checked_add(m.checked_sub(MANTISSA_BASE)?)?;
    Some(Tick(t).max(MIN_TICK))
}

/// The significant figures of a market's maker prices (OLO_INDEXING 1.1, K's spacing: 1, 10, 100, 1000 for 6, 5, 4, 3
/// significant figures; a listing stores `spacing = 10^(6 − sigFigs)`); none for a spacing no market has.
pub fn sig_figs(spacing: u32) -> Option<u8> {
    match spacing {
        1 => Some(6),
        10 => Some(5),
        100 => Some(4),
        1_000 => Some(3),
        _ => None,
    }
}

#[cfg(test)]
mod rounding_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// Spec: OI 1.1 (K's spacing: 1, 10, 100, 1000 for 6, 5, 4, 3 significant figures; "spacing in {1, 10, 100, 1000}"
    /// is a C's structural check)
    #[test]
    fn a_spacing_gives_its_significant_figures() {
        let figures: Vec<Option<u8>> = [1, 10, 100, 1_000].map(sig_figs).to_vec();
        assert_eq!(figures, vec![Some(6), Some(5), Some(4), Some(3)]);
        for spacing in [0, 2, 1_001, 10_000] {
            assert_eq!(sig_figs(spacing), None, "spacing {spacing}");
        }
    }

    /// Spec: OI 1.2 ("Display price": ETH/USDC at $2,500 is P = 2.5e-9 at tick 26,250,000)
    #[test]
    fn price_splits_a_tick_into_mantissa_and_decade() {
        assert_eq!(
            price(Tick(26_250_000)),
            Price {
                mantissa: 250_000,
                decade: 29
            }
        );
        assert_eq!(
            price(Tick(899_999)),
            Price {
                mantissa: 999_999,
                decade: 0
            }
        );
        assert_eq!(
            price(Tick(900_000)),
            Price {
                mantissa: 100_000,
                decade: 1
            }
        );
        assert_eq!(
            price(Tick(34_200_000)),
            Price {
                mantissa: 100_000,
                decade: 38
            }
        );
    }

    /// Spec: OI 1.2 ("Maker ticks")
    #[test]
    fn maker_ticks_are_bounded_and_on_the_spacing() {
        assert!(!is_maker_tick(Tick(3_599_999), 1));
        assert!(is_maker_tick(Tick(3_600_000), 1));
        assert!(is_maker_tick(Tick(66_599_999), 1));
        assert!(!is_maker_tick(Tick(66_600_000), 1));
        assert!(is_maker_tick(Tick(3_600_010), 10));
        assert!(!is_maker_tick(Tick(3_600_005), 10));
        assert!(is_maker_tick(Tick(66_599_000), 1000));
        assert!(!is_maker_tick(Tick(66_599_999), 1000));
        assert!(!is_maker_tick(Tick(3_600_000), 0));
    }

    /// Spec: OI 1.2 ("minQuote"; tick 34,200,000 is a price of 1.0 on 6-decimal tokens, OI 3)
    #[test]
    fn min_quote_below_the_unit_decade() {
        let one = U256::from(1_000_000u32);
        // P = 1: 1,000,000 wei are worth exactly 1,000,000.
        assert_eq!(meets_min_quote(one, Tick(34_200_000), one), Ok(true));
        assert_eq!(
            meets_min_quote(U256::from(999_999u32), Tick(34_200_000), one),
            Ok(false)
        );
        // P = 2.5e-9: 4e14 wei are worth 1e6; one wei less is not.
        let four_e14 = U256::from(400_000_000_000_000u64);
        assert_eq!(meets_min_quote(four_e14, Tick(26_250_000), one), Ok(true));
        assert_eq!(
            meets_min_quote(four_e14 - U256::from(1u8), Tick(26_250_000), one),
            Ok(false)
        );
    }

    /// Spec: OI 1.2 ("minQuote": d ≥ 43; stored 0 always fails; minQuote 0 accepts any stored ≥ 1)
    #[test]
    fn min_quote_at_and_above_the_unit_decade() {
        // Tick 39,600,000: d = 44, P = 100,000 × 10 = 1e6.
        let p = U256::from(1_000_000u32);
        assert_eq!(
            meets_min_quote(U256::from(1u8), Tick(39_600_000), p),
            Ok(true)
        );
        assert_eq!(
            meets_min_quote(U256::from(1u8), Tick(39_600_000), p + U256::from(1u8)),
            Ok(false)
        );
        assert_eq!(
            meets_min_quote(U256::ZERO, Tick(39_600_000), U256::ZERO),
            Ok(false)
        );
        assert_eq!(
            meets_min_quote(U256::from(1u8), Tick(3_600_000), U256::ZERO),
            Ok(true)
        );
    }
}
