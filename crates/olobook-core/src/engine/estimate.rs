//! A take as an answer describes it (BACKEND_API 3.3, "The take in an answer"): one object for a quote, a build that
//! takes and a swap build alike, its amounts what the taker pays and receives, its average price the API's string. It
//! is an estimate at its view: what holds the call by inclusion is what the chain enforces of it (TRANSACTIONS 1, 2).

use alloy_primitives::{Address, U256};

use crate::derived::prices::{average_price, whole_price};
use crate::derived::rebates::fill_amounts;
use crate::engine::error::EngineError;
use crate::engine::jit::JitOrder;
use crate::engine::overlay::Overlay;
use crate::engine::walk::TakeOutcome;
use crate::protocol::ids::{MarketId, Tick, TokenId};

/// An order a take fills on the view: its tick, the base filled in whole units of its `10^q` and
/// `quoteDown(base, tick)`, before the fee, which may sum to a little less than the take's own quote.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct EstimatedFill {
    /// The order's tick.
    pub tick: Tick,
    /// The base filled, wei.
    pub base: U256,
    /// Its quote before the fee, wei.
    pub quote: U256,
}

/// A flip a router take carries: the pair it runs for, and what it adds to the leg the take fills.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct EstimatedFlip {
    /// The pair's Broker clone.
    pub clone: Address,
    /// The pair's id in its strategy.
    pub pair_id: u32,
    /// The FlipStrategy the router calls.
    pub strategy: Address,
    /// The leg's tick, where it fills.
    pub tick: Tick,
    /// What the flip adds to the leg, base wei.
    pub quantity: U256,
}

impl EstimatedFlip {
    /// The pair's name in the API, `orderListId`: `"<clone>:<pairId>"`, the clone's address in lowercase (BACKEND_API
    /// 4.3).
    pub fn order_list_id(&self) -> String {
        format!("{:#x}:{}", self.clone, self.pair_id)
    }
}

/// A take on the view (BACKEND_API 3.3, "The take in an answer").
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct EstimatedTake {
    /// The orders it fills, in that order.
    pub fills: Vec<EstimatedFill>,
    /// The flips it carries, in the call's order; empty when it carries none.
    pub flips: Vec<EstimatedFlip>,
    /// What the taker pays, wei: a buy's quote with the fee in it, a sale's base.
    pub amount_in: U256,
    /// What the taker receives, wei: a buy's base, a sale's quote with the fee taken off.
    pub amount_out: U256,
    /// The quote / base before the fee, whole quote tokens per whole base token in decimal with 18 places; none when
    /// nothing fills or a token's decimals are unknown.
    pub average_price: Option<String>,
    /// The fee, quote wei.
    pub fee: U256,
    /// The gas the router call is estimated to use; none for a take on the book itself.
    pub gas: Option<u64>,
}

impl EstimatedTake {
    /// A take of `market` that fills `take` on the view, and, through the router, what its call carries and uses.
    pub(crate) fn of(
        view: &Overlay<'_>,
        (market, is_buy): (MarketId, bool),
        take: &TakeOutcome,
        routed: Option<(&[JitOrder], u64)>,
    ) -> Result<Self, EngineError> {
        let fills = take
            .fills
            .iter()
            .map(|fill| {
                let (base, quote) = fill_amounts(fill.tick, fill.q, fill.units)?;
                Ok(EstimatedFill {
                    tick: fill.tick,
                    base,
                    quote,
                })
            })
            .collect::<Result<_, EngineError>>()?;
        let (flips, gas) = routed.unzip();
        let (amount_in, amount_out) = take.amounts(is_buy);
        Ok(Self {
            fills,
            flips: flips.unwrap_or_default().iter().map(flip_of).collect(),
            amount_in,
            amount_out,
            average_price: average(view, market, take)?,
            fee: take.fee,
            gas,
        })
    }
}

fn flip_of(flip: &JitOrder) -> EstimatedFlip {
    EstimatedFlip {
        clone: flip.clone,
        pair_id: flip.pair_id,
        strategy: flip.strategy,
        tick: flip.tick,
        quantity: flip.quantity,
    }
}

/// The take's average price as the API writes it.
fn average(
    view: &Overlay<'_>,
    market: MarketId,
    take: &TakeOutcome,
) -> Result<Option<String>, EngineError> {
    let book = view.state().book();
    let of = book
        .market(market)
        .ok_or(EngineError::UnknownMarket(market))?;
    let decimals = |token: TokenId| book.token(token).and_then(|t| t.decimals);
    let (Some(base), Some(quote), false) = (
        decimals(of.base_id),
        decimals(of.quote_id),
        take.base.is_zero(),
    ) else {
        return Ok(None);
    };
    let per_wei = average_price(take.base, take.quote)?;
    Ok(Some(whole_price(&per_wei, base, quote)?))
}

#[cfg(test)]
mod tests;
