//! The value of a Hosting's transfers in its home market's quote token (ALGORITHMS.md 11.2).

use alloy_primitives::U256;

use crate::protocol::error::ArithmeticError;
use crate::protocol::ids::TokenId;
use crate::state::deployment::DeploymentState;
use crate::state::formulas::price::{Ratio, floor_times, mid, price};
use crate::state::types::Broker;

/// What a clone's transfers are valued at (ALGORITHMS.md 11.2): its home market, that market's tokens, and `V`, the
/// market's mid, or `P(home_tick)` without one.
#[derive(Clone, Debug)]
pub(crate) struct Valuation {
    base: TokenId,
    quote: TokenId,
    price: Ratio,
}

impl Valuation {
    /// The valuation of a clone with a home market; none without one.
    pub(crate) fn of(
        state: &DeploymentState,
        broker: &Broker,
    ) -> Result<Option<Self>, ArithmeticError> {
        let (Some(market_id), Some(home_tick)) = (broker.home_market_id, broker.home_tick) else {
            return Ok(None);
        };
        let Some(market) = state.book().market(market_id) else {
            return Ok(None);
        };
        let price = match mid(state, market_id)? {
            Some(mid) => mid,
            None => price(home_tick)?,
        };
        Ok(Some(Self {
            base: market.base_id,
            quote: market.quote_id,
            price,
        }))
    }

    /// The value of `amount` of `token`: itself for the quote, `floor(amount × V)` for the base, none for another token
    /// or when it does not fit 256 bits.
    pub(crate) fn value(
        &self,
        token: TokenId,
        amount: U256,
    ) -> Result<Option<U256>, ArithmeticError> {
        if token == self.quote {
            Ok(Some(amount))
        } else if token == self.base {
            floor_times(amount, &self.price)
        } else {
            Ok(None)
        }
    }
}
