//! The orders a take names past the ones it is to fill (OLO_INDEXING 6, "Building a take"): the absorbers of a take by
//! price alone, finer orders that fill what is left below the unit of the order the request stops in; and the backups,
//! in case the front ones move, by price. How many, and how far from the take's own prices, is the engine's own rule
//! ([`AbsorberPolicy`], [`BackupPolicy`]), but for a swap's backups, which TRANSACTIONS 3 ("Swaps") sets.

use alloy_primitives::{Address, U256};
use num_bigint::BigUint;
use std::collections::BTreeMap;

use super::dust::Dust;
use super::executable::{Executable, MAX_AMOUNT, On};
use super::pick::Need;
use super::{AbsorberPolicy, BackupPolicy, Fill};
use crate::engine::book::BookOrder;
use crate::engine::error::EngineError;
use crate::engine::num::{self, big, price_den, price_num};
use crate::engine::walk::Listed;
use crate::protocol::grid::MAX_TICK;
use crate::protocol::ids::Tick;
use crate::protocol::intent::Fixed;

/// Bps in a whole.
const BPS: u32 = 10_000;

/// A price × 10^43 moved `max_bps` past for the taker (up for a buy, down for a sell), × 10,000.
fn bps_bound(p: &BigUint, buy: bool, max_bps: u32) -> Result<BigUint, EngineError> {
    // A bound past the price itself, for a sell of 100% or more, is 0: every price is above it.
    let factor = if buy {
        BPS.saturating_add(max_bps)
    } else {
        BPS.saturating_sub(max_bps)
    };
    Ok(num::mul(p, &BigUint::from(factor))?)
}

/// Whether a price is within a bound × 10,000 of [`bps_bound`].
fn within(order: &BookOrder, bound: &BigUint, buy: bool) -> Result<bool, EngineError> {
    let p = num::mul(&price_num(order.order.tick)?, &BigUint::from(BPS))?;
    Ok(if buy { p <= *bound } else { p >= *bound })
}

/// The residual of an executable: its own when complete, else the largest.
fn residual_of(e: Option<Executable>) -> U256 {
    match e {
        Some(e) if e.complete => e.residual,
        Some(_) | None => MAX_AMOUNT,
    }
}

/// The absorbers of a take of `fixed` that fills `fills`, from the orders `rest` behind it (OLO_INDEXING 6): those of a
/// finer q than the order the request stops in, in descending q and price order within a q, each kept only when it
/// lowers the residual, and none but those near the take's average, which `dust` tells.
pub(super) fn absorbers(
    policy: &AbsorberPolicy,
    fixed: Fixed,
    fee_ppm: u32,
    (fills, rest): (&[Fill], &[BookOrder]),
    (need, dust): (&Need, &Dust<'_>),
) -> Result<Vec<BookOrder>, EngineError> {
    let buy = fixed.buy();
    let read = rest.iter().take(policy.max_candidates.max(1));
    let partial = fills.iter().find(|fill| fill.partial);
    let Some(stop) = partial.map(|fill| &fill.order).or(rest.first()) else {
        return Ok(Vec::new());
    };
    let residual = |kept: &[BookOrder]| -> Result<U256, EngineError> {
        let named = fills
            .iter()
            .map(|fill| fill.order)
            .chain(kept.iter().copied());
        let listed = Listed::new(named, buy, fee_ppm);
        let on = On {
            fills: &listed,
            all: &listed,
            dust,
        };
        Ok(residual_of(on.executable(fixed, false)?))
    };
    let mut kept: Vec<BookOrder> = Vec::new();
    let mut left = residual(&kept)?;
    if left.is_zero() {
        return Ok(kept);
    }
    let bound = bps_bound(&price_num(stop.order.tick)?, buy, policy.max_bps)?;
    let near = dust.near()?;
    let mut finer = Vec::new();
    for order in read {
        if order.key != stop.key
            && order.order.q < stop.order.q
            && within(order, &bound, buy)?
            && near.holds(need.unit(order)?.price)
        {
            finer.push(*order);
        }
    }
    // Stable: price order within a q.
    finer.sort_by_key(|order| std::cmp::Reverse(order.order.q));
    for order in finer {
        if left.is_zero() || kept.len() >= policy.max_orders {
            break;
        }
        kept.push(order);
        let with = residual(&kept)?;
        if with < left {
            left = with;
        } else {
            kept.pop();
        }
    }
    Ok(kept)
}

/// The backups' bound past the worst fill: `max_bps` of its price, or `min_ticks` maker ticks past it when wider; none
/// for a policy that sets none.
fn backup_bound(
    p: &BackupPolicy,
    buy: bool,
    worst: Tick,
    spacing: u32,
) -> Result<Option<BigUint>, EngineError> {
    let Some(max_bps) = p.max_bps else {
        return Ok(None);
    };
    let by_bps = bps_bound(&price_num(worst)?, buy, max_bps)?;
    // Ticks are below 2^26: a step of at most 2^32 is clamped to the grid.
    let steps = p.min_ticks.saturating_mul(spacing);
    let tick_bound = if buy {
        worst.0.saturating_add(steps).min(MAX_TICK.0)
    } else {
        worst.0.saturating_sub(steps)
    };
    let by_ticks = num::mul(&price_num(Tick(tick_bound))?, &BigUint::from(BPS))?;
    Ok(Some(match (p.min_ticks, buy) {
        (0, _) => by_bps,
        (_, true) => by_ticks.max(by_bps),
        (_, false) => by_ticks.min(by_bps),
    }))
}

/// The base a policy's backups are to cover, and how much of it each maker has covered.
struct Cover {
    need: BigUint,
    /// The most one maker covers.
    cap: BigUint,
    covered: BigUint,
    by_maker: BTreeMap<Address, BigUint>,
}

impl Cover {
    /// `base` of `maker`'s counted up to its share; false, nothing counted, for a maker at its share.
    fn count(&mut self, maker: Address, base: BigUint) -> Result<bool, EngineError> {
        let had = self.by_maker.entry(maker).or_default();
        if *had >= self.cap {
            return Ok(false);
        }
        let add = base.min(num::sub_or_zero(&self.cap, had));
        self.covered = num::add(&self.covered, &add)?;
        *had = num::add(had, &add)?;
        Ok(true)
    }
}

/// The backups of a take that fills `fills` (OLO_INDEXING 6): from `rest`, in price order, within the policy's bound
/// past the worst fill, until its cover is covered, each maker counted up to its share. An order `skip` names would
/// fill on the view itself, and is no backup.
pub(super) fn backups(
    policy: &BackupPolicy,
    (buy, spacing): (bool, u32),
    fills: &[Fill],
    rest: &[BookOrder],
    skip: impl Fn(&BookOrder) -> bool,
) -> Result<Vec<BookOrder>, EngineError> {
    if rest.is_empty() {
        return Ok(Vec::new());
    }
    let ticks = fills.iter().map(|fill| fill.order.order.tick);
    let Some(worst) = (if buy { ticks.max() } else { ticks.min() }) else {
        return Ok(Vec::new());
    };
    let mut quoted = BigUint::default();
    for fill in fills {
        quoted = num::add(&quoted, &big(fill.taken))?;
    }
    // A whole and a share of 0 parts divide by 1.
    let part = |of: &BigUint, (parts, whole): (u64, u64)| {
        let scaled = num::mul(of, &BigUint::from(parts))?;
        Ok::<_, EngineError>((scaled, BigUint::from(whole.max(1))))
    };
    let (scaled, whole) = part(&quoted, policy.cover)?;
    let need = num::ceil_div(&scaled, &whole)?;
    let (scaled, whole) = part(&need, policy.maker_share)?;
    let mut cover = Cover {
        cap: num::div(&scaled, &whole)?.max(num::one()),
        need,
        covered: BigUint::default(),
        by_maker: BTreeMap::new(),
    };
    if policy.counts_partial {
        for fill in fills.iter().filter(|fill| fill.partial) {
            let left = num::sub_or_zero(&big(fill.order.open_base()?), &big(fill.taken));
            cover.count(fill.order.maker(), left)?;
        }
    }
    let bound = backup_bound(policy, buy, worst, spacing)?;
    let floor = num::mul(&big(policy.min_notional), &price_den())?;
    let mut out = Vec::new();
    for order in rest {
        if out.len() >= policy.max_orders || cover.covered >= cover.need {
            break;
        }
        if let Some(bound) = &bound
            && !within(order, bound, buy)?
        {
            break;
        }
        let open = big(order.open_base()?);
        if num::mul(&price_num(order.order.tick)?, &open)? < floor || skip(order) {
            continue;
        }
        if cover.count(order.maker(), open)? {
            out.push(*order);
        }
    }
    Ok(out)
}
