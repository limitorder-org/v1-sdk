//! Limit orders (BACKEND_API 3.1: LIMIT GTC is `place` when it does not cross at the view and `takeThenRest` when it
//! does; LIMIT_MAKER is `place`, refused when it would cross; TRANSACTIONS 2-3; OLO_INDEXING 3, "takeThenRest", and 6:
//! a takeThenRest names its orders at its limit tick, rests `toUnits` of what is left at the limit when worth minQuote
//! there, in the current version; a crossing buy larger than the book within its limit fills what is there and rests
//! the rest, as a sell does, TRANSACTIONS 2). "Crosses" is read as the reference implementation reads it: an opposite
//! live order of another maker, of any version, with open units, at the limit tick or better for the user (an equal
//! tick crosses). Another maker is anyone but the request's maker, the wallet or the clone it goes `via` (TRANSACTIONS
//! 3, "Crossing"), compared with the address the chain holds as the order's (OLO_INDEXING 2: a pool word's owner
//! field), never its attribution; a takeThenRest's list leaves out exactly the orders the check does not count
//! (TRANSACTIONS 3, "Own orders"; OLO_INDEXING 6).

use alloy_primitives::{Address, U256};

use crate::engine::book::{SideFilter, side};
use crate::engine::error::{EngineError, TakeRefusal};
use crate::engine::overlay::Overlay;
use crate::engine::positions::{DEFAULT_PROBES, PLACE_PROBES, Picker, Placement, REST_PROBES};
use crate::engine::quote::{TakeQuote, TakeRequest, quote};
use crate::engine::walk::{RestOutcome, TakeOutcome, take_then_rest};
use crate::protocol::grid::{Stored, is_maker_tick, meets_min_quote};
use crate::protocol::ids::{MarketId, Tick};
use crate::protocol::intent::Fixed;
use crate::protocol::params::{PlaceParams, RestParams};
use crate::protocol::take_list::TakeList;
use crate::state::types::Market;

/// A limit order to build.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LimitRequest {
    /// The market.
    pub market: MarketId,
    /// A bid.
    pub is_bid: bool,
    /// The base wei.
    pub quantity: U256,
    /// The limit: the order's tick (a maker tick).
    pub limit_tick: Tick,
    /// LIMIT_MAKER: never takes; refused when it would cross.
    pub maker_only: bool,
    /// The maker (the wallet, or the clone): its own orders neither cross nor fill.
    pub maker: Address,
    /// The settle flags of a place (WALLET 0x02, AUTO 0x04, CALLBACK 0x08) or the mode of a takeThenRest (WALLET 0x01,
    /// AUTO, CALLBACK), without probes.
    pub settle: u8,
    /// The seed of the position draw (the SDK's).
    pub seed: u64,
    /// The version a crossing order's fills are in (the confirmed one), or the best (BACKEND_API 3.4).
    pub version: Option<crate::protocol::ids::VersionNo>,
}

/// How a limit order is sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LimitPlan {
    /// `place(K, p)`.
    Place {
        /// The market's K.
        k: U256,
        /// The params.
        params: PlaceParams,
        /// The amount stored.
        stored: U256,
        /// The escrow: an ask's stored base, a bid's `quoteUp(stored, tick)` (TRANSACTIONS 2: its maxIn).
        escrow: U256,
    },
    /// `takeThenRest(K, list, p)`.
    TakeThenRest(Box<RestPlan>),
}

/// A crossing limit order's takeThenRest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RestPlan {
    /// The market's K.
    pub k: U256,
    /// The params.
    pub params: RestParams,
    /// The list, every entry at the limit tick.
    pub list: TakeList,
    /// The fills on the view.
    pub outcome: TakeOutcome,
    /// The rest on the view.
    pub rest: RestOutcome,
    /// The most it pulls: a sell's amount; a buy's fills at the limit and the rest's escrow (TRANSACTIONS 2).
    pub max_in: U256,
}

/// The others' best opposite tick against a limit order, and whether it crosses (BACKEND_API 3.1, as the module says).
pub fn crosses(
    view: &Overlay<'_>,
    market: MarketId,
    is_bid: bool,
    limit: Tick,
    maker: Address,
) -> bool {
    let filter = SideFilter {
        version: None,
        resting: true,
        crossing: true,
    };
    side(view, market, !is_bid, filter)
        .iter()
        .filter(|o| o.maker() != maker)
        .any(|o| {
            if is_bid {
                o.order.tick <= limit
            } else {
                o.order.tick >= limit
            }
        })
}

/// Refuses an order that an amend or a ladder would rest and the book would not (OLO_INDEXING 1.2, 3; TRANSACTIONS 3,
/// "What an amend or a ladder rests"): one at a tick that is no maker tick of `market`
/// ([`TakeRefusal::TickOutOfRange`]), then one whose `amount`, as `toUnits` stores it, is worth less than minQuote
/// there, as an amount of 0 always is ([`EngineError::BelowMinQuote`]). An amend that keeps an order worth less as it is
/// is refused too, though the book takes it when it has fills to pay.
pub(super) fn check_rests(market: &Market, tick: Tick, amount: U256) -> Result<(), EngineError> {
    if !is_maker_tick(tick, market.spacing) {
        return Err(TakeRefusal::TickOutOfRange.into());
    }
    if !meets_min_quote(Stored::of(amount)?.amount()?, tick, market.min_quote)? {
        return Err(EngineError::BelowMinQuote);
    }
    Ok(())
}

/// A limit order's plan: refused off the maker grid, below minQuote, a LIMIT_MAKER that crosses
/// ([`EngineError::WouldCross`]), and when no position is free.
pub fn limit(view: &Overlay<'_>, req: &LimitRequest) -> Result<LimitPlan, EngineError> {
    let crossed = crosses(view, req.market, req.is_bid, req.limit_tick, req.maker);
    limit_crossing(view, req, crossed)
}

/// [`limit`]'s plan, `crossed` what [`crosses`] says of the request at the view: the builder decides it once, for the
/// settle bits and the version a crossing order needs as much as for the call.
pub(crate) fn limit_crossing(
    view: &Overlay<'_>,
    req: &LimitRequest,
    crossed: bool,
) -> Result<LimitPlan, EngineError> {
    let state = view.state();
    let market = state
        .book()
        .market(req.market)
        .ok_or(EngineError::UnknownMarket(req.market))?;
    if !is_maker_tick(req.limit_tick, market.spacing) {
        return Err(TakeRefusal::TickOutOfRange.into());
    }
    if crossed && req.maker_only {
        return Err(EngineError::WouldCross);
    }
    let picker =
        Picker::new(view, req.market, req.maker).ok_or(EngineError::UnknownMarket(req.market))?;
    if !crossed {
        let stored = Stored::of(req.quantity)?;
        let amount = stored.amount()?;
        if !meets_min_quote(amount, req.limit_tick, market.min_quote)? {
            return Err(EngineError::BelowMinQuote);
        }
        let at = picker
            .pick(req.seed, DEFAULT_PROBES, PLACE_PROBES)
            .ok_or(EngineError::NoFreePosition)?;
        let escrow = crate::protocol::enforce::escrow(req.quantity, req.limit_tick, req.is_bid)?;
        let params = PlaceParams {
            is_bid: req.is_bid,
            tick: req.limit_tick,
            amount: req.quantity,
            pos: at.pos,
            // Probes ≤ 15 in bits 4-7 of the flag byte (OLO_INDEXING 3).
            flags: req.settle | at.probes.wrapping_shl(4),
        };
        return Ok(LimitPlan::Place {
            k: market.key,
            params,
            stored: amount,
            escrow,
        });
    }
    let at = picker
        .pick(req.seed, DEFAULT_PROBES.min(REST_PROBES), REST_PROBES)
        .ok_or(EngineError::NoFreePosition)?;
    take_then_rest_plan(view, req, market.key, at)
}

/// A crossing LIMIT GTC: the best version's orders within the limit, each named at the limit tick (OLO_INDEXING 6),
/// then the rest.
fn take_then_rest_plan(
    view: &Overlay<'_>,
    req: &LimitRequest,
    k: U256,
    at: Placement,
) -> Result<LimitPlan, EngineError> {
    let fixed = if req.is_bid {
        Fixed::BaseOut(req.quantity)
    } else {
        Fixed::BaseIn(req.quantity)
    };
    let mut take = TakeRequest::new(req.market, fixed, Some(req.limit_tick));
    // The maker's own orders neither cross nor fill (TRANSACTIONS 3, "Crossing", "Own orders").
    take.exclude.insert(req.maker);
    take.fok = false;
    // A buy larger than the book within its limit fills what the book has; the rest rests.
    take.rests = true;
    take.version = req.version;
    let quoted: TakeQuote = quote(view, &take)?;
    let list = at_limit(&quoted.list, req.limit_tick);
    let params = RestParams {
        buy_base: req.is_bid,
        amount: req.quantity,
        // Probes ≤ 7 in mode bits 4-6 (OLO_INDEXING 3).
        mode: req.settle | at.probes.wrapping_shl(4),
        limit_tick: req.limit_tick,
        pos: at.pos,
        tag: quoted.params.tag,
    };
    let (outcome, rest) = take_then_rest(&mut view.clone(), req.maker, k, &params, &list)?;
    let max_in = if req.is_bid {
        buy_max_in(req.quantity, req.limit_tick, quoted.params.tag.fee_ppm)?
    } else {
        req.quantity
    };
    Ok(LimitPlan::TakeThenRest(Box::new(RestPlan {
        k,
        params,
        list,
        outcome,
        rest,
        max_in,
    })))
}

/// A list with every entry's tick the limit.
fn at_limit(list: &TakeList, limit: Tick) -> TakeList {
    use crate::protocol::take_list::Segment;
    TakeList {
        segments: list
            .segments
            .iter()
            .map(|s| match s {
                Segment::Pool(entries) => Segment::Pool(
                    entries
                        .iter()
                        .map(|e| crate::protocol::take_list::PoolEntry {
                            pos: e.pos,
                            tick: limit.0,
                        })
                        .collect(),
                ),
                Segment::Batch(groups) => Segment::Batch(
                    groups
                        .iter()
                        .map(|g| crate::protocol::take_list::BatchGroup {
                            ticks: vec![limit.0; g.ticks.len()],
                            ..g.clone()
                        })
                        .collect(),
                ),
            })
            .collect(),
    }
}

/// The most a crossing buy of `quantity` at `limit` pulls: fills F at the limit or better pay at most `ceil(F × P) +
/// ceil(F × P × f)`, the rest R escrows `quoteUp(stored ≤ R, limit) ≤ ceil(R × P)`; with F + R = quantity the sum is
/// at most `ceil(A × P) + ceil(A × P × f) + 1` (`protocol::enforce`'s, which the builder and the checks hold it to).
pub fn buy_max_in(quantity: U256, limit: Tick, fee_ppm: u32) -> Result<U256, EngineError> {
    Ok(crate::protocol::enforce::rest_buy_max_in(
        quantity, limit, fee_ppm,
    )?)
}

#[cfg(test)]
mod tests;
