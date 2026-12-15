//! Price lines (ALGORITHMS.md 5): segment lengths [spec], segment values [fe]. With `L` the segment length and
//! `start = now − range`, segment k (1 to n) covers `(start + (k − 1) × L, start + k × L]`, its point at its end; its
//! value is the last price of the latest take in it, else the previous segment's. The first segment's previous value
//! is the last price of the latest take at or before `start`. A line with fewer than two values is not drawn. A pair's
//! line uses the takes of all its markets, in log order.

use crate::derived::error::DerivedError;
use crate::derived::rational::Rational;
use crate::derived::window::{latest_at_or_before, now, start, takes};
use crate::protocol::error::ArithmeticError;
use crate::protocol::ids::MarketId;
use crate::state::DeploymentState;
use crate::state::formulas::price::price;

/// The four lines (ALGORITHMS.md 5's table).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    /// Chart `1H`: 1 hour in 240 segments of 15 s.
    Chart1H,
    /// Chart `1D`: 24 hours in 240 segments of 6 min.
    Chart1D,
    /// Markets list spark: 24 hours in 36 segments of 40 min.
    Spark,
    /// Hover card: 24 hours in 96 segments of 15 min.
    HoverCard,
}

impl LineKind {
    /// `(range, segments, segment length)` in seconds.
    pub fn shape(self) -> (u64, u32, u64) {
        match self {
            Self::Chart1H => (3_600, 240, 15),
            Self::Chart1D => (86_400, 240, 360),
            Self::Spark => (86_400, 36, 2_400),
            Self::HoverCard => (86_400, 96, 900),
        }
    }
}

/// A line of `markets` (one market, or a pair's): each segment's value, oldest first; none when fewer than two
/// segments have a value (ALGORITHMS.md 5).
pub fn price_line(
    state: &DeploymentState,
    markets: &[MarketId],
    kind: LineKind,
) -> Result<Option<Vec<Option<Rational>>>, DerivedError> {
    let (range, segments, length) = kind.shape();
    let now = now(state);
    let start = start(now, range)?;
    let all = takes(state, markets);
    let mut value = latest_at_or_before(&all, start)
        .map(|take| price(take.last_tick))
        .transpose()?
        .map(|p| Rational::of_ratio(&p));
    let mut line = Vec::new();
    let mut low = start;
    for k in 1..=segments {
        let op = ArithmeticError {
            op: "a segment's end",
        };
        let high = u64::from(k)
            .checked_mul(length)
            .and_then(|offset| start.checked_add(offset))
            .ok_or(op)?;
        // The latest take with `low < time ≤ high`, by log position.
        if let Some(take) = all
            .iter()
            .rev()
            .find(|take| take.time > low && take.time <= high)
        {
            value = Some(Rational::of_ratio(&price(take.last_tick)?));
        }
        line.push(value.clone());
        low = high;
    }
    let drawn = line.iter().filter(|v| v.is_some()).count();
    Ok((drawn >= 2).then_some(line))
}

#[cfg(test)]
mod tests;
