//! `GET quote` (BACKEND_API 3.4): what it is asked, as a typed [`QuoteQuery`], and what it answers, the take at its
//! view and the bounds it suggests, which the user confirms or edits before a build holds any (3.5).

use alloy_primitives::{Address, U256};
use olobook_core::engine::EstimatedTake;
use olobook_core::protocol::ids::{MarketId, Tick, VersionNo};
use olobook_core::protocol::intent::{Amount, Funding, Side, TimeInForce};
use serde_json::Value;

use super::take::estimated_take;
use super::{BackendView, amount_or_null, small, small_or_null};
use crate::wire::{self, WireError};

/// The request's maker, whose orders a quote leaves out (BACKEND_API 3.4, `from` and `via`; TRANSACTIONS 3, "Own
/// orders") and whom the intent of the take quoted names: the wallet, and the clone of it the request goes `via`, if
/// any. A clone is named only with its wallet.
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

/// What `GET quote` is asked (BACKEND_API 3.4). It takes no limit and no version: the backend picks its version and
/// suggests its limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QuoteQuery {
    /// `marketId`.
    pub market: MarketId,
    /// `side`.
    pub side: Side,
    /// `quantity` or `quoteOrderQty`.
    pub amount: Amount,
    /// `timeInForce`: `FOK` for an exact output; `IOC` or `FOK` for an exact input, the backend's `IOC` when none.
    pub time_in_force: Option<TimeInForce>,
    /// `funding`: the wallet's take goes through the router and may carry flips, the book account's does not.
    pub funding: Funding,
    /// `slippageBps`, 0 to 10,000, for the suggested bounds alone; the backend's when none (50 unless it is set).
    pub slippage_bps: Option<u32>,
    /// `maxFlips`, 0 to 64: the most flips the take may carry, read with `funding` `wallet` (3.3); the backend's 64
    /// when none. The build of what is quoted is given the same number, or its take may not meet the bounds suggested.
    pub max_flips: Option<u8>,
    /// `from` and `via`: whose orders to leave out; every order is quoted when none.
    pub maker: Option<QuoteMaker>,
}

impl QuoteQuery {
    /// A take of `amount` from the wallet, every other parameter the backend's default.
    pub fn new(market: MarketId, side: Side, amount: Amount) -> Self {
        Self {
            market,
            side,
            amount,
            time_in_force: None,
            funding: Funding::Wallet,
            slippage_bps: None,
            max_flips: None,
            maker: None,
        }
    }
}

/// The absolute bounds a quote suggests (BACKEND_API 3.4, 3.5), each computed at its view; none where the request has
/// none.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SuggestedBounds {
    /// The worst maker tick at the slippage asked; none when nothing fills.
    pub limit_tick: Option<Tick>,
    /// The router's most paid (`funding = wallet`).
    pub max_in: Option<U256>,
    /// The router's least given.
    pub min_out: Option<U256>,
    /// An exact output's tolerance.
    pub max_extra_out: Option<U256>,
    /// A quote-mode buy's unspent quote.
    pub max_unspent: Option<U256>,
    /// A base-mode sell's unsold base.
    pub max_unsold: Option<U256>,
}

impl SuggestedBounds {
    /// `suggestedBounds`: of the three rounding bounds, the answer holds the one the request needs (3.2).
    pub fn read(v: &Value) -> Result<Self, WireError> {
        let rounding = |name: &str| -> Result<Option<U256>, WireError> {
            match v.get(name) {
                None => Ok(None),
                Some(_) => amount_or_null(v, name),
            }
        };
        Ok(Self {
            limit_tick: small_or_null(v, "limitTick")?.map(Tick),
            max_in: amount_or_null(v, "maxIn")?,
            min_out: amount_or_null(v, "minOut")?,
            max_extra_out: rounding("maxExtraOut")?,
            max_unspent: rounding("maxUnspent")?,
            max_unsold: rounding("maxUnsold")?,
        })
    }
}

/// A quote (BACKEND_API 3.4, `GET quote`): a preview at its view, never sent to a build.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct BackendQuote {
    /// Its view.
    pub view: BackendView,
    /// The market.
    pub market_id: MarketId,
    /// The version whose orders it fills (3.4, "One version").
    pub version: VersionNo,
    /// The take (3.3, "The take in an answer").
    pub estimated: EstimatedTake,
    /// The bounds it suggests.
    pub suggested_bounds: SuggestedBounds,
}

impl BackendQuote {
    /// The body of `quote`.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        Ok(Self {
            view: BackendView::read(wire::field(v, "view")?)?,
            market_id: MarketId(small(v, "marketId")?),
            version: VersionNo(small(v, "version")?),
            estimated: estimated_take(wire::field(v, "estimated")?)?,
            suggested_bounds: SuggestedBounds::read(wire::field(v, "suggestedBounds")?)?,
        })
    }
}
