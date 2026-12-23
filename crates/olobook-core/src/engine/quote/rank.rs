//! Which of the takes of one request is the better (TRANSACTIONS 3, "Picking orders", "Better"): one rule for the takes
//! picked in two ways, for those of a market's versions and for those of a swap's markets.
//!
//! A take that fills more of the request, dust aside, is the better, unless it gives no more than the other: then, and
//! of two that fill as much, the one that gives more for what it pays, gas counted, then the one with fewer flips, the
//! lower market, the higher version. What a take gives is its own output, before gas.
//!
//! Between two takes that says which. Among more it can go round: of two that fill the request, the first can be the
//! better for its gas alone, and a short one that gives as much as the first, but less than the second, for less, stand
//! between them. So [`best`] chooses over the whole set: a take that a less full one is better than is out, and of the
//! others the fullest stand, the best of them by what it gives for what it pays. One that is better than each of the
//! others is always the one chosen, and in whatever order they come. The first few ([`firsts`]) are the best, then the
//! best of the others, and so on.

use alloy_primitives::U256;
use std::cmp::{Ordering, Reverse};

use super::TakeQuote;
use crate::derived::rational::Rational;
use crate::engine::gas::GasPrice;
use crate::protocol::amount::pow10;
use crate::protocol::error::ArithmeticError;
use crate::protocol::ids::{MarketId, VersionNo};
use crate::protocol::params::mode;

/// The bps more that a take with flips gives than one without, to stand without a gas price (TRANSACTIONS 3, "Without a
/// gas price").
const FLIPS_GAIN_BPS: u32 = 5;
const BPS: u32 = 10_000;

/// What a take gives a unit of what it pays, its gas counted at `gas` in the market's quote: added to what a buy pays,
/// taken off what a sale receives, which can leave less than nothing.
fn rate(take: &TakeQuote, gas: Option<GasPrice>) -> Result<Rational, ArithmeticError> {
    let (pays, gives) = take.amounts();
    let (pays, gives) = (Rational::amount(pays), Rational::amount(gives));
    let Some(gas) = gas else {
        return gives.div(&pays);
    };
    let cost = Rational::integer(num_bigint::BigInt::from(
        num_bigint::BigUint::from_bytes_be(&gas.cost(take.gas)?.to_be_bytes::<64>()),
    ))
    .div(&Rational::amount(pow10(43)?))?;
    if take.params.buy_base {
        gives.div(&pays.add(&cost)?)
    } else {
        gives.sub(&cost)?.div(&pays)
    }
}

/// What ranks a take.
struct Rank {
    /// How full it is: whether it meets its request, dust aside, else what it fills of the amount.
    full: (bool, U256),
    /// What it gives, and pays.
    gives: U256,
    pays: Reverse<U256>,
    /// What it gives a unit of what it pays, gas counted.
    rate: Rational,
    /// Then its flips, fewer first; its market, the lower first; and its version, the higher first.
    flips: Reverse<usize>,
    market: Reverse<MarketId>,
    version: VersionNo,
}

impl Rank {
    fn of(
        take: &TakeQuote,
        market: MarketId,
        gas: Option<GasPrice>,
    ) -> Result<Self, ArithmeticError> {
        let (pays, gives) = take.amounts();
        let filled = if take.params.mode & mode::QUOTE != 0 {
            take.outcome.quote_amount
        } else {
            take.outcome.base
        };
        Ok(Self {
            full: (
                take.complete,
                if take.complete { U256::ZERO } else { filled },
            ),
            gives,
            pays: Reverse(pays),
            rate: rate(take, gas)?,
            flips: Reverse(take.flips.len()),
            market: Reverse(market),
            version: take.version,
        })
    }

    /// Which of two takes is the better for filling more and giving more: neither, when one of them does but one.
    fn by_filling(&self, other: &Self) -> Ordering {
        let gives = self.gives.cmp(&other.gives);
        if self.full.cmp(&other.full) == gives {
            gives
        } else {
            Ordering::Equal
        }
    }

    fn by_rate(&self, other: &Self) -> Ordering {
        self.rate
            .cmp(&other.rate)
            .then_with(|| self.flips.cmp(&other.flips))
            .then_with(|| self.market.cmp(&other.market))
            .then_with(|| self.version.cmp(&other.version))
            // Nor does the order that they come in decide between two alike in all that: the amounts before gas do.
            .then_with(|| self.gives.cmp(&other.gives))
            .then_with(|| self.pays.cmp(&other.pays))
    }
}

/// The best of `takes`, as [`firsts`] has it.
pub(crate) fn best<T>(
    takes: Vec<T>,
    of: impl Fn(&T) -> (&TakeQuote, MarketId, Option<GasPrice>),
) -> Result<Option<T>, ArithmeticError> {
    Ok(firsts(takes, 1, of)?.pop())
}

/// The first `most` of `takes`, all of one request: the best of them, then the best of the others, and so on. `of` is
/// each the take, its market and what a unit of gas costs in that market's quote, none when it is not counted. Two that
/// rank alike pay, give and cost alike: the first before the other.
pub(crate) fn firsts<T>(
    takes: Vec<T>,
    most: usize,
    of: impl Fn(&T) -> (&TakeQuote, MarketId, Option<GasPrice>),
) -> Result<Vec<T>, ArithmeticError> {
    let mut by_rate = Vec::with_capacity(takes.len());
    for candidate in takes {
        let (take, market, gas) = of(&candidate);
        by_rate.push((Rank::of(take, market, gas)?, candidate));
    }
    by_rate.sort_by(|(a, _), (b, _)| b.by_rate(a).then_with(|| b.full.cmp(&a.full)));
    let mut firsts = Vec::new();
    while firsts.len() < most
        && let Some(at) = best_at(by_rate.iter().map(|(rank, _)| rank))
    {
        firsts.push(by_rate.remove(at).1);
    }
    Ok(firsts)
}

/// Where the best of `by_rate` is, those that give the more for what they pay first. Each is held to the fullest so far
/// that is not out: one no fuller is no better than that, and a fuller one is out when any before it, all of them the
/// better by their rate, gives as much.
fn best_at<'r>(by_rate: impl Iterator<Item = &'r Rank>) -> Option<usize> {
    let mut best: Option<(usize, &Rank)> = None;
    let mut most_given = U256::ZERO;
    for (at, rank) in by_rate.enumerate() {
        if best.is_none_or(|(_, best)| rank.full > best.full && rank.gives > most_given) {
            best = Some((at, rank));
        }
        most_given = most_given.max(rank.gives);
    }
    best.map(|(at, _)| at)
}

/// Whether a take with flips stands beside the one without, no gas price known: it fills more and gives more, or it
/// gives 5 bps more for what it pays.
pub(super) fn flips_stand(flipped: &TakeQuote, plain: &TakeQuote) -> Result<bool, ArithmeticError> {
    // Both of one market, which says nothing here.
    let rank = |take| Rank::of(take, MarketId(0), None);
    let (flipped, plain) = (rank(flipped)?, rank(plain)?);
    Ok(match flipped.by_filling(&plain) {
        Ordering::Greater => true,
        Ordering::Less => false,
        Ordering::Equal => {
            // 10,000 + 5: no saturation.
            let more = BPS.saturating_add(FLIPS_GAIN_BPS);
            let more = Rational::integer(more).div(&Rational::integer(BPS))?;
            flipped.rate >= plain.rate.mul(&more)?
        }
    })
}
