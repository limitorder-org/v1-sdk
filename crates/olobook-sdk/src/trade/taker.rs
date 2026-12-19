//! A taker's quotes and intents (BACKEND_API 3.2, 3.4; OLO_INDEXING 6, "Building a take"; TRANSACTIONS 3, "Own
//! orders"): in thick mode the engine's quote on the followed state, in thin mode a backend's `GET quote`, whose
//! parameters are the request's market, side, `quantity` or `quoteOrderQty`, `timeInForce`, `funding`, `slippageBps`,
//! and `from` with the clone it goes `via`, if any. A quote of a request's maker leaves out the orders of that maker,
//! the wallet or the clone, as its build does, so that its fills are the build's at the same view: in thick mode with
//! the request's own `exclude`, in thin mode by `from` and `via`, the only makers the backend's quote can leave out, so
//! a thin quote asked to leave out any other is refused rather than answered as another question. A quote is a
//! preview: the build computes again under the bounds the user confirms (BACKEND_API 3.5).

use alloy_primitives::Address;
use olobook_core::engine::overlay::Overlay;
use olobook_core::engine::quote::{Fixed, TakeQuote, TakeRequest, quote};
use olobook_core::protocol::ids::MarketId;
use olobook_core::protocol::intent::{
    Action, Amount, ApprovalMode, Funding, Intent, OrderType, Side, TimeInForce,
};
use std::collections::BTreeSet;

use super::{Client, Mode};
use crate::backend::types::BackendQuote;
use crate::error::SdkError;
use crate::wire;

/// A quote: the engine's, or the backend's answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Quote {
    /// Thick: the take as it would be sent, and what it does on the followed state.
    Engine(Box<TakeQuote>),
    /// Thin: the backend's `GET quote` answer (BACKEND_API 3.4).
    Backend(Box<BackendQuote>),
}

/// The request's maker whose orders a quote leaves out (BACKEND_API 3.4, `from` and `via`; TRANSACTIONS 3, "Own
/// orders"): the wallet, and the clone of it the request goes `via`, if any. A clone is named only with its wallet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QuoteMaker {
    /// The wallet (`from`).
    pub from: Address,
    /// The clone of `from` the request goes through (`via`), if any.
    pub via: Option<Address>,
}

impl QuoteMaker {
    /// The request's maker: the clone it goes via, else the wallet (TRANSACTIONS 3, as "Crossing" counts them).
    pub fn maker(&self) -> Address {
        self.via.unwrap_or(self.from)
    }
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

/// `GET quote`'s parameters for a take of `fixed` on `market` (BACKEND_API 3.4), `maker`'s `from` and `via` last.
pub fn quote_query(
    market: MarketId,
    fixed: Fixed,
    fok: bool,
    funding: Funding,
    slippage_bps: Option<u32>,
    maker: Option<QuoteMaker>,
) -> Vec<(&'static str, String)> {
    let (side, amount) = side_amount(fixed);
    let mut q = vec![
        ("marketId", market.0.to_string()),
        (
            "side",
            match side {
                Side::Buy => "BUY",
                Side::Sell => "SELL",
            }
            .to_owned(),
        ),
    ];
    match amount {
        Amount::Quantity(x) => q.push(("quantity", wire::write_amount(x))),
        Amount::QuoteOrderQty(x) => q.push(("quoteOrderQty", wire::write_amount(x))),
    }
    q.push(("timeInForce", if fok { "FOK" } else { "IOC" }.to_owned()));
    q.push((
        "funding",
        match funding {
            Funding::Wallet => "wallet",
            Funding::BookOnly => "book_only",
            Funding::BookThenWallet => "book_then_wallet",
        }
        .to_owned(),
    ));
    if let Some(bps) = slippage_bps {
        q.push(("slippageBps", bps.to_string()));
    }
    if let Some(m) = maker {
        q.push(("from", wire::write_address(m.from)));
        if let Some(via) = m.via {
            q.push(("via", wire::write_address(via)));
        }
    }
    q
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

impl<'a> Taker<'a> {
    pub(super) fn new(client: &'a Client) -> Self {
        Self { client }
    }

    /// A quote of `req` for `maker`, whose orders it leaves out as the build does (thick: the engine's, the maker
    /// added to `req.exclude`; thin: the backend's, `funding`, `slippage_bps` and the maker its parameters, refused
    /// with [`SdkError::UnsentExclude`] when `req.exclude` names any other maker, and with [`SdkError::MissingFact`]
    /// when `req` names a limit or a version, which the backend's quote takes none of: it picks its version and
    /// suggests its limit, BACKEND_API 3.4).
    pub async fn quote(
        &self,
        req: &TakeRequest,
        maker: Option<QuoteMaker>,
        funding: Funding,
        slippage_bps: Option<u32>,
    ) -> Result<Quote, SdkError> {
        match self.client.mode() {
            Mode::Thick { source, .. } => {
                let mut req = req.clone();
                if let Some(m) = maker {
                    req.exclude.insert(m.maker());
                }
                Ok(Quote::Engine(Box::new(
                    source.read(|state| quote(&Overlay::new(state), &req))??,
                )))
            }
            Mode::Thin { backend } => {
                if req.limit_tick.is_some() || req.version.is_some() {
                    return Err(SdkError::MissingFact(
                        "a quote within a limit or of one version needs the followed state (thick mode)",
                    ));
                }
                let others = unsent(&req.exclude, maker);
                if !others.is_empty() {
                    return Err(SdkError::UnsentExclude(others));
                }
                let q = quote_query(req.market, req.fixed, req.fok, funding, slippage_bps, maker);
                Ok(Quote::Backend(Box::new(backend.quote(&q, None).await?)))
            }
        }
    }

    /// A market order's intent: `fixed` on `market` (TRANSACTIONS 1; MARKET's default time in force, IOC exact in and
    /// FOK exact out).
    pub fn market(
        &self,
        from: Address,
        market: MarketId,
        fixed: Fixed,
        funding: Funding,
    ) -> Intent {
        let (side, amount) = side_amount(fixed);
        Intent {
            chain_id: self.client.config().chain_id,
            from,
            market,
            action: Action::Order {
                side,
                order_type: OrderType::Market,
                time_in_force: None,
                amount,
            },
            funding,
            via: None,
            release: None,
            approval: ApprovalMode::Exact,
            native_in: false,
            unwrap_out: false,
        }
    }

    /// A limit take's intent: IOC or FOK at the bound the user confirms (TRANSACTIONS 1).
    pub fn limit(
        &self,
        from: Address,
        market: MarketId,
        fixed: Fixed,
        fok: bool,
        funding: Funding,
    ) -> Intent {
        let mut intent = self.market(from, market, fixed, funding);
        if let Action::Order {
            order_type,
            time_in_force,
            ..
        } = &mut intent.action
        {
            *order_type = OrderType::Limit;
            *time_in_force = Some(if fok {
                TimeInForce::Fok
            } else {
                TimeInForce::Ioc
            });
        }
        intent
    }
}

#[cfg(test)]
mod tests;
