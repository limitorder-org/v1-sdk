//! `Ops` (EVENTS.md 4.10; OLO_INDEXING 3.2, 5.2): the stream's ops in order, each with its index as sub_index,
//! each as the single-order event it mirrors, its market word resolved at the op.

use alloy_primitives::U256;

use crate::protocol::config_word::{ConfigWord, is_key};
use crate::protocol::events::Ops;
use crate::protocol::grid::Stored;
use crate::protocol::ids::{MarketId, Pos, VersionNo};
use crate::protocol::ops_stream::Op;
use crate::state::apply::context::NewOrder;
use crate::state::apply::context::{EventOut, LogAt};
use crate::state::apply::pool::{self, ClaimLogged, NewTerms};
use crate::state::apply::prologue::References;
use crate::state::deployment::DeploymentState;
use crate::state::error::{ApplyError, Check};

/// The market version a header word names at this op (OLO_INDEXING 5.2): a K its market's current version, a C its
/// own version when it is that version's C; anything else names nothing.
fn resolve(state: &DeploymentState, word: U256) -> Option<(MarketId, VersionNo)> {
    let c = ConfigWord::decode(word);
    let market = state.book().market(c.market_id)?;
    if is_key(word) {
        return (market.key == word).then_some((c.market_id, market.current_version));
    }
    let version = state.book().version((c.market_id, c.version))?;
    let names_it =
        c.key() == market.key && c.fee_ppm == version.fee_ppm && c.maker_bps == version.maker_bps;
    names_it.then_some((c.market_id, c.version))
}

/// The header word `index`'s version, which an op uses: it must name one.
fn word(
    state: &DeploymentState,
    at: &LogAt,
    header: &[U256],
    index: u8,
) -> Result<(MarketId, VersionNo), ApplyError> {
    header
        .get(usize::from(index))
        .and_then(|word| resolve(state, *word))
        .ok_or(at.check(Check::UnknownWord { index }))
}

/// `toUnits(amount)` as stored (OLO_INDEXING 1.2): the order's q and stored base wei.
fn stored(at: &LogAt, amount: U256) -> Result<(u8, U256), ApplyError> {
    let stored = Stored::of(amount).map_err(|e| at.arithmetic(e))?;
    Ok((stored.q, stored.amount().map_err(|e| at.arithmetic(e))?))
}

/// `Ops` (EVENTS.md 4.10).
pub(crate) fn ops(
    state: &mut DeploymentState,
    at: &LogAt,
    out: &mut EventOut,
    event: &Ops,
    references: &References,
) -> Result<(), ApplyError> {
    let maker = event.maker;
    let header = &event.stream.header;
    for (index, op) in event.stream.ops.iter().enumerate() {
        let sub = u32::try_from(index).map_err(|_| at.state("an Ops stream past 2^32 ops"))?;
        let at = at.part(sub);
        match *op {
            Op::Place {
                word: w,
                tick,
                is_bid,
                amount,
                pos,
                probes: _,
            } => {
                let (market_id, version) = word(state, &at, header, w)?;
                let (q, stored) = stored(&at, amount)?;
                let order = NewOrder {
                    market_id,
                    version,
                    pos,
                    maker,
                    is_bid,
                    tick,
                    q,
                    stored,
                };
                let svt = references.get(&(at.ordinal.log_index, sub)).cloned();
                pool::place(state, &at, out, order, svt)?;
            }
            Op::Cancel { word: w, pos } => {
                let key = position(state, &at, header, w, pos)?;
                pool::cancel(state, &at, out, (maker, key), None, None)?;
            }
            Op::Claim { word: w, pos } => {
                let key = position(state, &at, header, w, pos)?;
                pool::claim(state, &at, out, (maker, key), ClaimLogged::default())?;
            }
            Op::Modify {
                word: w,
                pos,
                new_tick,
                new_amount,
            } => {
                let key = position(state, &at, header, w, pos)?;
                let (q, stored) = stored(&at, new_amount)?;
                let new = NewTerms {
                    tick: new_tick,
                    q,
                    stored,
                    old_tick: None,
                };
                pool::modify(state, &at, out, (maker, key), new, None)?;
            }
            Op::Deposit { token_id, .. } | Op::Withdraw { token_id, .. } => {
                if state.book().token(token_id).is_none() {
                    return Err(at.check(Check::UnknownToken { token_id }));
                }
                out.touch(maker, token_id);
            }
            // Its Take (when it filled) and a REST's Placed (when it rested) were applied as they came, before this
            // log; the op only holds its index (OLO_INDEXING 3.2, 5.2).
            Op::Take(_) => {}
        }
    }
    Ok(())
}

/// The order at `pos` of the version header word `w` names.
fn position(
    state: &DeploymentState,
    at: &LogAt,
    header: &[U256],
    w: u8,
    pos: Pos,
) -> Result<crate::state::deployment::PositionKey, ApplyError> {
    let (market_id, version) = word(state, at, header, w)?;
    Ok((market_id, version, pos))
}
