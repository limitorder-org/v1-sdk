//! The takes a client computes market numbers from (ALGORITHMS.md 3, 5; STATE.md 4.1): each market's take window,
//! the takes of the last 24 hours oldest first, and its `before`, the last take the window dropped. Several markets'
//! takes together are in log order, a pair's (ALGORITHMS.md 3, 5).

use crate::derived::error::DerivedError;
use crate::protocol::ids::MarketId;
use crate::state::DeploymentState;
use crate::state::types::WindowTake;

/// One day, the take window's span (ALGORITHMS.md 1.2: "the last 24 hours" is `(now − 86,400, now]`).
pub(crate) const DAY_SECS: u64 = 86_400;

/// "Now": the block time of the state's cursor (ALGORITHMS.md 1.2).
pub(crate) fn now(state: &DeploymentState) -> u64 {
    state.book().cursor().time
}

/// `now − range`, the start of a window ending now.
pub(crate) fn start(now: u64, range: u64) -> Result<u64, DerivedError> {
    now.checked_sub(range)
        .ok_or(DerivedError::BeforeEpoch { now, range })
}

/// Every take the markets' windows hold, `before` included, in log order.
pub(crate) fn takes<'a>(state: &'a DeploymentState, markets: &[MarketId]) -> Vec<&'a WindowTake> {
    let mut all: Vec<&WindowTake> = markets
        .iter()
        .filter_map(|market| state.book().window(*market))
        .flat_map(|window| window.before.iter().chain(window.takes.iter()))
        .collect();
    all.sort_by_key(|take| take.ordinal);
    all
}

/// The latest take at or before `at`, by log position (ALGORITHMS.md 3's reference, 5's first previous value).
pub(crate) fn latest_at_or_before<'a>(takes: &[&'a WindowTake], at: u64) -> Option<&'a WindowTake> {
    takes.iter().rev().find(|take| take.time <= at).copied()
}
