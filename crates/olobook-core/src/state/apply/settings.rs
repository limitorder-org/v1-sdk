//! Balance events, fee collection and settings (EVENTS.md 4.14 to 4.16; OLO_INDEXING 1.7, 5.2).

use alloy_primitives::{Address, U256};

use crate::protocol::events::{BookEvent, Pair};
use crate::state::apply::context::{EventOut, LogAt};
use crate::state::deployment::{DeploymentState, FeePots, Pairs, Settings};
use crate::state::error::{ApplyError, Check};
use crate::state::types::{BookSettings, PairDefaults};

/// `Deposit`, `Withdraw`, `Flash` (EVENTS.md 4.14): no state, the pair touched when its token is registered (1.6).
pub(crate) fn touch_balance(
    state: &DeploymentState,
    out: &mut EventOut,
    who: Address,
    token: Address,
) {
    if let Some(id) = state.token_id(token) {
        out.touch(who, id);
    }
}

/// `FeesCollected` (EVENTS.md 4.15): a token's pot emptied, or `nativeFees` for token 0. A token the registry does
/// not know is an inconsistent log: the book refuses to collect one (OLO_INDEXING 3).
pub(crate) fn fees_collected(
    state: &mut DeploymentState,
    at: &LogAt,
    token: Address,
) -> Result<(), ApplyError> {
    if token == Address::ZERO {
        return update(state, at, |settings| settings.native_fees = U256::ZERO);
    }
    let id = state
        .token_id(token)
        .ok_or(at.check(Check::UnregisteredToken { token }))?;
    state.set::<FeePots>(id, None).map_err(|e| at.invariant(e))
}

/// Changes the settings.
fn update(
    state: &mut DeploymentState,
    at: &LogAt,
    change: impl FnOnce(&mut BookSettings),
) -> Result<(), ApplyError> {
    let mut settings = state
        .book()
        .settings()
        .ok_or(at.state("no book settings"))?
        .clone();
    change(&mut settings);
    state
        .set::<Settings>((), Some(settings))
        .map_err(|e| at.invariant(e))
}

/// Changes a pair's defaults; one with neither part set is removed (STATE.md 8.1).
fn update_pair(
    state: &mut DeploymentState,
    at: &LogAt,
    pair: Pair,
    change: impl FnOnce(&mut PairDefaults),
) -> Result<(), ApplyError> {
    let key = (pair.token0, pair.token1);
    let mut defaults = state
        .book()
        .pair_default(key)
        .copied()
        .unwrap_or(PairDefaults {
            floor_ppm: 0,
            floor_set: false,
            maker_bps: 0,
            share_set: false,
        });
    change(&mut defaults);
    let value = defaults.is_set().then_some(defaults);
    state.set::<Pairs>(key, value).map_err(|e| at.invariant(e))
}

/// The settings events (EVENTS.md 4.16). Returns `false` for an event that is not one.
pub(crate) fn settings_event(
    state: &mut DeploymentState,
    at: &LogAt,
    event: &BookEvent,
) -> Result<bool, ApplyError> {
    match *event {
        BookEvent::FeeRecipientSet(recipient) => {
            update(state, at, |s| s.fee_recipient = recipient)?;
        }
        BookEvent::ListingFeeSet(fee) => update(state, at, |s| s.listing_fee = fee)?,
        BookEvent::GlobalFeeFloorSet(ppm) => {
            update(state, at, |s| s.global_fee_floor_ppm = ppm)?;
        }
        BookEvent::GlobalMakerShareSet(bps) => {
            update(state, at, |s| s.global_maker_bps = bps)?;
        }
        BookEvent::OwnerProposed(pending) => {
            // A proposal of 0 withdraws one: stored as none (STATE.md 8.1).
            let pending = (pending != Address::ZERO).then_some(pending);
            update(state, at, |s| s.pending_owner = pending)?;
        }
        BookEvent::OwnerSet(owner) => update(state, at, |s| {
            s.owner = owner;
            s.pending_owner = None;
        })?,
        BookEvent::PairFeeFloorSet(pair, ppm) => update_pair(state, at, pair, |d| {
            d.floor_ppm = ppm;
            d.floor_set = true;
        })?,
        BookEvent::PairFeeFloorLifted(pair) => update_pair(state, at, pair, |d| {
            d.floor_ppm = 0;
            d.floor_set = false;
        })?,
        BookEvent::PairMakerShareSet(pair, bps) => update_pair(state, at, pair, |d| {
            d.maker_bps = bps;
            d.share_set = true;
        })?,
        BookEvent::PairMakerShareLifted(pair) => update_pair(state, at, pair, |d| {
            d.maker_bps = 0;
            d.share_set = false;
        })?,
        BookEvent::Placed(_)
        | BookEvent::Modified(_)
        | BookEvent::Cancelled(_)
        | BookEvent::Claimed(_)
        | BookEvent::Ops(_)
        | BookEvent::Take(_)
        | BookEvent::BatchUpdated(_)
        | BookEvent::MarketListed(_)
        | BookEvent::ProprietaryMarketListed(_)
        | BookEvent::ProprietaryListerSet(_)
        | BookEvent::MarketConfigSet(_)
        | BookEvent::PoolWarmed(_)
        | BookEvent::Deposit(_)
        | BookEvent::Withdraw(_)
        | BookEvent::FeesCollected(_)
        | BookEvent::Flash(_) => return Ok(false),
    }
    Ok(true)
}
