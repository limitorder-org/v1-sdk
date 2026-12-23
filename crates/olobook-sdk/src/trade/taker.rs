//! A taker's quotes and intents (BACKEND_API 3.2, 3.4; OLO_INDEXING 6, "Building a take"; TRANSACTIONS 3, "Own
//! orders", "Picking orders", "Flips"). One [`TakeRequest`] is quoted, then made the intent the user signs, so both
//! name the same amount, the same time in force and the same most flips.
//!
//! - In thick mode a quote is the engine's on the followed state, with the chain's gas price as the client's node gives
//!   it; in thin mode it is a backend's `GET quote`, which prices gas itself.
//! - A quote of a request's maker leaves out the orders of that maker, the wallet or the clone, as its build does, so
//!   that its fills are the build's at the same view: in thick mode with the request's own `exclude`, in thin mode by
//!   `from` and `via`, the only makers the backend's quote can leave out. A thin quote asked to leave out any other, or
//!   given what no parameter says, is refused rather than answered as another question.
//! - A quote is a preview: the build computes again under the bounds the user confirms (BACKEND_API 3.5).

use alloy_primitives::Address;
use olobook_core::engine::EstimatedTake;
use olobook_core::engine::gas::GasPrice;
use olobook_core::engine::overlay::Overlay;
use olobook_core::engine::quote::{TakeQuote, TakeRequest, quote};
use olobook_core::protocol::ids::VersionNo;
use olobook_core::protocol::intent::{
    Action, Amount, ApprovalMode, Fixed, Funding, Intent, OrderType, Side, TimeInForce,
};
use std::collections::BTreeSet;

use super::{Client, Mode, read_at, refused};
use crate::backend::types::{BackendQuote, QuoteMaker, QuoteQuery};
use crate::error::SdkError;
use crate::indexer::View;

/// A quote: the engine's, or the backend's answer.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Quote {
    /// Thick: the engine's on the followed state.
    Engine(Box<EngineQuote>),
    /// Thin: the backend's `GET quote` answer (BACKEND_API 3.4).
    Backend(Box<BackendQuote>),
}

impl Quote {
    /// The take, as both modes describe it (BACKEND_API 3.3, "The take in an answer").
    pub fn estimated(&self) -> &EstimatedTake {
        match self {
            Self::Engine(q) => &q.estimated,
            Self::Backend(q) => &q.estimated,
        }
    }

    /// The version whose orders it fills (BACKEND_API 3.4, "One version"): the `version` the user confirms.
    pub fn version(&self) -> VersionNo {
        match self {
            Self::Engine(q) => q.take.version,
            Self::Backend(q) => q.version,
        }
    }
}

/// A thick client's quote.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct EngineQuote {
    /// The view of the followed state it was made at.
    pub view: View,
    /// The take as it would be sent, and what it does on that state: `suggested_bounds` of the core's `engine::quote`
    /// takes it.
    pub take: TakeQuote,
    /// The take as an answer of the API describes it (BACKEND_API 3.3): its flips and gas when the wallet funds it.
    pub estimated: EstimatedTake,
    /// What a unit of gas was counted at, in the quote token. None: the node gave no gas price, or the state no USD
    /// price of the quote token or of the router's WETH, and the orders are picked by price alone (TRANSACTIONS 3,
    /// "Without a gas price").
    pub gas_price: Option<GasPrice>,
}

/// A taker of a client.
pub struct Taker<'a> {
    client: &'a Client,
}

/// The side and amount parameter of a fixed amount (BACKEND_API 3.2's table).
fn side_amount(fixed: Fixed) -> (Side, Amount) {
    match fixed {
        Fixed::BaseIn(x) => (Side::Sell, Amount::Quantity(x)),
        Fixed::BaseOut(x) => (Side::Buy, Amount::Quantity(x)),
        Fixed::QuoteIn(q) => (Side::Buy, Amount::QuoteOrderQty(q)),
        Fixed::QuoteOut(q) => (Side::Sell, Amount::QuoteOrderQty(q)),
    }
}

/// `req`'s time in force: a take's, never GTC.
fn time_in_force(req: &TakeRequest) -> TimeInForce {
    if req.fok {
        TimeInForce::Fok
    } else {
        TimeInForce::Ioc
    }
}

/// The most flips `req` allows, where a take can carry any: from the wallet, through the router (BACKEND_API 3.3). A
/// request of the book account that names a number is refused (TRANSACTIONS 1), so it names none.
fn max_flips(req: &TakeRequest, funding: Funding) -> Option<u8> {
    (funding == Funding::Wallet).then_some(req.max_flips)
}

/// What a backend is asked for `req` (BACKEND_API 3.4).
fn query(
    req: &TakeRequest,
    maker: Option<QuoteMaker>,
    funding: Funding,
    slippage_bps: Option<u32>,
) -> QuoteQuery {
    let (side, amount) = side_amount(req.fixed);
    QuoteQuery {
        market: req.market,
        side,
        amount,
        time_in_force: Some(time_in_force(req)),
        funding,
        slippage_bps,
        max_flips: max_flips(req, funding),
        maker,
    }
}

/// The intent of a take of what `req` asks, for `maker`: what [`query`] asks a backend to quote.
fn intent_of(
    chain_id: u64,
    maker: QuoteMaker,
    req: &TakeRequest,
    funding: Funding,
    order_type: OrderType,
) -> Intent {
    let (side, amount) = side_amount(req.fixed);
    Intent {
        chain_id,
        from: maker.from,
        market: req.market,
        action: Action::Order {
            side,
            order_type,
            time_in_force: Some(time_in_force(req)),
            amount,
        },
        funding,
        via: maker.via,
        release: None,
        approval: ApprovalMode::Exact,
        native_in: false,
        native_out: false,
        recipient: None,
        max_flips: max_flips(req, funding),
    }
}

/// The makers of `exclude` a thin quote cannot leave out: all but the request's maker, which `from` and `via` leave
/// out (BACKEND_API 3.4).
fn unsent(exclude: &BTreeSet<Address>, maker: Option<QuoteMaker>) -> BTreeSet<Address> {
    let own = maker.map(|m| m.maker());
    exclude
        .iter()
        .filter(|a| Some(**a) != own)
        .copied()
        .collect()
}

/// Why a backend cannot be asked `req`, for the first of its fields that no parameter of a quote says and that has
/// another value than a new request's (BACKEND_API 3.4). `exclude` is [`unsent`]'s.
fn unasked(req: &TakeRequest) -> Option<&'static str> {
    // Each field by name, so that a new one is sent, refused or left out on purpose.
    let TakeRequest {
        market,
        fixed,
        limit_tick,
        version,
        exclude: _,
        crossing,
        fok: _,
        absorbers,
        backups,
        max_orders,
        rests,
        gas,
        max_flips: _,
        auto,
    } = req;
    let new = TakeRequest::new(*market, *fixed, None);
    let fields = [
        (
            *limit_tick != new.limit_tick,
            "`limit_tick` of a quote needs the followed state (thick mode)",
        ),
        (
            *version != new.version,
            "`version` of a quote needs the followed state (thick mode)",
        ),
        (
            *crossing != new.crossing,
            "`crossing` of a quote needs the followed state (thick mode)",
        ),
        (
            *absorbers != new.absorbers,
            "`absorbers` of a quote needs the followed state (thick mode)",
        ),
        (
            *backups != new.backups,
            "`backups` of a quote needs the followed state (thick mode)",
        ),
        (
            *max_orders != new.max_orders,
            "`max_orders` of a quote needs the followed state (thick mode)",
        ),
        (
            *rests != new.rests,
            "`rests` of a quote needs the followed state (thick mode)",
        ),
        (
            *gas != new.gas,
            "`gas` of a quote needs the followed state (thick mode)",
        ),
        (
            *auto != new.auto,
            "`auto` of a quote needs the followed state (thick mode)",
        ),
    ];
    let (_, why) = fields.into_iter().find(|(given, _)| *given)?;
    Some(why)
}

impl<'a> Taker<'a> {
    pub(super) fn new(client: &'a Client) -> Self {
        Self { client }
    }

    /// A quote of `req` for `maker`, whose orders it leaves out as the build does, from a view at or above `min_block`
    /// when given ([`SdkError::NotSynced`] while it is below, BACKEND_API 1.4). It carries at most `req.max_flips`
    /// flips, none unless the caller raises it, and none at all unless the wallet funds it.
    ///
    /// - Thick: the engine's, the maker added to `req.exclude`, gas counted at `req.gas` or, when that names none, at
    ///   the price the client's node gives now ([`EngineQuote::gas_price`]). `slippage_bps` only shapes the bounds a
    ///   backend suggests: a thick client's are `suggested_bounds` of the core's `engine::quote`.
    /// - Thin: the backend's, which picks its version, suggests its limit and prices gas itself (BACKEND_API 3.4). Its
    ///   parameters say `req`'s market, amount, `fok` and `max_flips` alone: any other field with another value than
    ///   [`TakeRequest::new`] gives it is refused with [`SdkError::MissingFact`], naming it, and an `exclude` with any
    ///   maker but `maker` with [`SdkError::UnsentExclude`].
    pub async fn quote(
        &self,
        req: &TakeRequest,
        maker: Option<QuoteMaker>,
        funding: Funding,
        slippage_bps: Option<u32>,
        min_block: Option<u64>,
    ) -> Result<Quote, SdkError> {
        match self.client.mode() {
            Mode::Thick { source, options } => {
                let mut req = req.clone();
                req.exclude.extend(maker.map(|m| m.maker()));
                req.max_flips = max_flips(&req, funding).unwrap_or(0);
                let gas = if req.gas.is_none() {
                    self.client.chain_gas(options).await
                } else {
                    None
                };
                let quoted = read_at(source, min_block, |state, view| {
                    let overlay = Overlay::new(state);
                    if let (Some(gas), Some(market)) = (&gas, state.book().market(req.market)) {
                        req.gas = gas.prices(state, req.market).in_token(market.quote_id);
                    }
                    let take = quote(&overlay, &req)?;
                    let wallet = funding == Funding::Wallet;
                    let estimated = take.estimated(&overlay, req.market, wallet)?;
                    Ok(EngineQuote {
                        view,
                        take,
                        estimated,
                        gas_price: req.gas,
                    })
                })?;
                Ok(Quote::Engine(Box::new(quoted)))
            }
            Mode::Thin { backend } => {
                if let Some(why) = unasked(req) {
                    return Err(SdkError::MissingFact(why));
                }
                let others = unsent(&req.exclude, maker);
                if !others.is_empty() {
                    return Err(SdkError::UnsentExclude(others));
                }
                let quoted = backend
                    .quote(&query(req, maker, funding, slippage_bps), min_block)
                    .await
                    .map_err(|e| refused(e, min_block))?;
                Ok(Quote::Backend(Box::new(quoted)))
            }
        }
    }

    /// The intent of a MARKET take of what `req` was quoted for, by the `maker` it was quoted for (TRANSACTIONS 1): the
    /// wallet, and the clone the take goes `via`; its market, amount and time in force; and from the wallet its most
    /// flips, which the checks before signing hold the build to. What else `req` says is a quote's alone: the bounds
    /// the user confirms carry a limit and a version.
    pub fn market(&self, maker: QuoteMaker, req: &TakeRequest, funding: Funding) -> Intent {
        intent_of(
            self.client.config().chain_id,
            maker,
            req,
            funding,
            OrderType::Market,
        )
    }

    /// [`Taker::market`] as a LIMIT take, IOC or FOK as `req` says, at the `limitTick` the user confirms.
    pub fn limit(&self, maker: QuoteMaker, req: &TakeRequest, funding: Funding) -> Intent {
        intent_of(
            self.client.config().chain_id,
            maker,
            req,
            funding,
            OrderType::Limit,
        )
    }
}

#[cfg(test)]
mod tests;
