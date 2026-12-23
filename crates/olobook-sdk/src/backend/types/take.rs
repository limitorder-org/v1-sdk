//! The take in an answer (BACKEND_API 3.3): the one object by which a quote and a build describe the take they fill,
//! read as olobook-core's [`EstimatedTake`], the value a thick client's quote and build give of the same take. It is
//! shown, never trusted: an estimate at the answer's view, and the checks before signing read none of it (TRANSACTIONS
//! 5).

use alloy_primitives::Address;
use olobook_core::engine::{EstimatedFill, EstimatedFlip, EstimatedTake};
use olobook_core::protocol::ids::Tick;
use serde_json::Value;

use super::small;
use crate::wire::{self, WireError};

/// `estimated`: `{ fills, flips, amountIn, amountOut, averagePrice, fee, gas }`.
pub(crate) fn estimated_take(v: &Value) -> Result<EstimatedTake, WireError> {
    let mut take = EstimatedTake::default();
    take.fills = wire::list(v, "fills")?
        .iter()
        .map(fill)
        .collect::<Result<_, _>>()?;
    take.flips = wire::list(v, "flips")?
        .iter()
        .map(flip)
        .collect::<Result<_, _>>()?;
    take.amount_in = wire::amount(v, "amountIn")?;
    take.amount_out = wire::amount(v, "amountOut")?;
    take.average_price = wire::text_or_null(v, "averagePrice")?;
    take.fee = wire::amount(v, "fee")?;
    take.gas = wire::number_or_null(v, "gas")?;
    Ok(take)
}

/// `{ tick, base, quote }`.
fn fill(v: &Value) -> Result<EstimatedFill, WireError> {
    let mut fill = EstimatedFill::default();
    fill.tick = Tick(small(v, "tick")?);
    fill.base = wire::amount(v, "base")?;
    fill.quote = wire::amount(v, "quote")?;
    Ok(fill)
}

/// `{ orderListId, strategy, tick, quantity }`.
fn flip(v: &Value) -> Result<EstimatedFlip, WireError> {
    let (clone, pair_id) = pair(wire::text(v, "orderListId")?).ok_or_else(|| WireError {
        field: "orderListId".to_owned(),
        problem: "not a clone and a pair id",
    })?;
    let mut flip = EstimatedFlip::default();
    flip.clone = clone;
    flip.pair_id = pair_id;
    flip.strategy = wire::address(v, "strategy")?;
    flip.tick = Tick(small(v, "tick")?);
    flip.quantity = wire::amount(v, "quantity")?;
    Ok(flip)
}

/// The pair `"<clone>:<pairId>"` names (BACKEND_API 4.3).
fn pair(order_list_id: &str) -> Option<(Address, u32)> {
    let (clone, id) = order_list_id.split_once(':')?;
    Some((wire::parse_address(clone)?, id.parse().ok()?))
}
