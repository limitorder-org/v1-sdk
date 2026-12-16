//! The block prologue (EVENTS.md 8): before a block's logs, from the state at the end of the previous block, the
//! Saved vs taking references of the block's placements (ALGORITHMS.md 8.2) and the hourly values of every whole hour
//! the block reaches (ALGORITHMS.md 9.2), each hour's flip-pending legs judged at that hour (7.3's "now" is `H`, so the
//! blocks without logs a catch-up skips change no value). It writes no order or market state.

use std::collections::BTreeMap;

use crate::protocol::config_word::ConfigWord;
use crate::protocol::events::{BookEvent, RawLog, decode_book};
use crate::protocol::grid::Stored;
use crate::protocol::ops_stream::Op;
use crate::state::apply::context::LogAt;
use crate::state::deployment::{DeploymentState, Hourly};
use crate::state::error::ApplyError;
use crate::state::formulas::flip::FlipPendingError;
use crate::state::formulas::{hourly, svt};
use crate::state::types::SvtReference;

/// A placement's references, by its log index and sub_index.
pub(crate) type References = BTreeMap<(u32, u32), SvtReference>;

/// A whole hour (ALGORITHMS.md 1.2).
const HOUR: u64 = 3_600;
/// `wallet_hourly` keeps the hours `H − 23h .. H` (EVENTS.md 8).
const KEPT: u64 = 23 * HOUR;

/// The references of the block's `Placed` and Ops PLACE logs (EVENTS.md 8, step 1). A log that does not decode gets
/// none: it stops the block when applied.
pub(crate) fn references(
    state: &DeploymentState,
    book: alloy_primitives::Address,
    logs: &[RawLog],
    at: impl Fn(&RawLog) -> LogAt,
) -> Result<References, ApplyError> {
    let mut out = References::new();
    for log in logs.iter().filter(|log| log.address == book) {
        let walk = |market, is_bid, stored| {
            svt::reference(state, market, is_bid, stored).map_err(|e| at(log).arithmetic(e))
        };
        let Ok(event) = decode_book(log) else {
            continue;
        };
        if let BookEvent::Placed(placed) = &event {
            let w = &placed.word;
            if let Some(reference) = walk(w.market_id, w.is_bid, w.amount)? {
                out.insert((log.log_index, 0), reference);
            }
        } else if let BookEvent::Ops(ops) = &event {
            for (index, op) in ops.stream.ops.iter().enumerate() {
                let Op::Place {
                    word,
                    is_bid,
                    amount,
                    ..
                } = *op
                else {
                    continue;
                };
                let Some(header) = ops.stream.header.get(usize::from(word)) else {
                    continue;
                };
                let market = ConfigWord::decode(*header).market_id;
                let stored = Stored::of(amount)
                    .and_then(|stored| stored.amount())
                    .map_err(|e| at(log).arithmetic(e))?;
                let sub = u32::try_from(index)
                    .map_err(|_| at(log).state("an Ops stream past 2^32 ops"))?;
                if let Some(reference) = walk(market, is_bid, stored)? {
                    out.insert((log.log_index, sub), reference);
                }
            }
        }
    }
    Ok(out)
}

/// The hourly values (EVENTS.md 8, step 2): for each whole hour `H` with `previous < H ≤ now`, every owner's nonzero
/// value per market from the same state, its flip-pending legs judged at `H` (ALGORITHMS.md 9.2, 7.3); then the rows of
/// hours before `H − 23h` deleted. An hour that would be deleted at once is not written.
pub(crate) fn write_hourly(
    state: &mut DeploymentState,
    at: &LogAt,
    previous: u64,
    now: u64,
) -> Result<(), ApplyError> {
    let Some(first) = previous
        .checked_div(HOUR)
        .and_then(|h| h.checked_add(1))
        .and_then(|h| h.checked_mul(HOUR))
    else {
        return Ok(());
    };
    if now < first {
        return Ok(());
    }
    let last = now
        .checked_div(HOUR)
        .and_then(|h| h.checked_mul(HOUR))
        .ok_or(at.state("an hour"))?;
    // `max(0, H − 23h)`: before the epoch's 23rd hour every hour is kept, which is what saturating gives.
    let oldest = last.saturating_sub(KEPT);
    let stale: Vec<_> = state
        .hourly()
        .filter(|((_, _, hour), _)| *hour < oldest)
        .map(|(key, _)| *key)
        .collect();
    for key in stale {
        state
            .set::<Hourly>(key, None)
            .map_err(|e| at.invariant(e))?;
    }
    let mut hour = first.max(oldest);
    while hour <= last {
        // Each hour's own: 7.3's "now" is the hour, so a seat that ends between two hours counts in the first alone.
        let values = hourly::values(state, hour).map_err(|e| match e {
            FlipPendingError::Arithmetic(e) => at.arithmetic(e),
            FlipPendingError::UnknownMarket(_) => {
                at.state("a live record of a market the state does not list")
            }
        })?;
        for ((owner, market), value) in &values {
            state
                .set::<Hourly>((*owner, *market, hour), Some(*value))
                .map_err(|e| at.invariant(e))?;
        }
        hour = hour.checked_add(HOUR).ok_or(at.state("an hour"))?;
    }
    Ok(())
}
