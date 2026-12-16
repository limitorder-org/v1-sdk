//! A quote and the parts of a build's answer as the backend writes them (BACKEND_API 3.4, 3.6; TRANSACTIONS 1, 3): the
//! quote's fills and suggested bounds, and a build's `enforced`, `estimated` and `simulation`. Each is shown, never
//! trusted: the checks before signing read the transactions alone (TRANSACTIONS 5).

use alloy_primitives::U256;
use olobook_core::protocol::ids::{MarketId, Pos, Tick, VersionNo};
use serde_json::Value;

use super::{BackendView, amount_or_null, small, small_or_null};
use crate::wire::{self, WireError};

/// A fill of a quote (BACKEND_API 3.4): `base` the units of `10^q` filled, `quote = quoteDown(base, tick)`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuoteFill {
    /// The order's tick.
    pub tick: Tick,
    /// The base filled, in wei.
    pub base: U256,
    /// Its quote, in wei.
    pub quote: U256,
}

/// The absolute bounds a quote suggests (BACKEND_API 3.4, 3.5), each computed at its view; none where the request has
/// none.
#[derive(Clone, Debug, PartialEq, Eq)]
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
    /// `suggestedBounds`. A rounding bound the request does not need is absent or null.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        let optional = |name: &str| -> Result<Option<U256>, WireError> {
            match v.get(name) {
                None => Ok(None),
                Some(_) => amount_or_null(v, name),
            }
        };
        Ok(Self {
            limit_tick: small_or_null(v, "limitTick")?.map(Tick),
            max_in: amount_or_null(v, "maxIn")?,
            min_out: amount_or_null(v, "minOut")?,
            max_extra_out: optional("maxExtraOut")?,
            max_unspent: optional("maxUnspent")?,
            max_unsold: optional("maxUnsold")?,
        })
    }
}

/// A quote (BACKEND_API 3.4, `GET quote`): a preview at its view, never sent to a build.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackendQuote {
    /// Its view.
    pub view: BackendView,
    /// The market.
    pub market_id: MarketId,
    /// The version whose orders it fills (3.4, "One version").
    pub version: VersionNo,
    /// Its fills.
    pub fills: Vec<QuoteFill>,
    /// What the take pays, in wei.
    pub amount_in: U256,
    /// What it gives, in wei.
    pub amount_out: U256,
    /// The take's quote / base before the fee (1.2); none when nothing fills.
    pub average_price: Option<String>,
    /// The fee, in wei.
    pub fee: U256,
    /// The bounds it suggests.
    pub suggested_bounds: SuggestedBounds,
}

impl BackendQuote {
    /// The body of `quote`.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        let fills = wire::list(v, "fills")?
            .iter()
            .map(|f| {
                Ok(QuoteFill {
                    tick: Tick(small(f, "tick")?),
                    base: wire::amount(f, "base")?,
                    quote: wire::amount(f, "quote")?,
                })
            })
            .collect::<Result<_, WireError>>()?;
        Ok(Self {
            view: BackendView::read(wire::field(v, "view")?)?,
            market_id: MarketId(small(v, "marketId")?),
            version: VersionNo(small(v, "version")?),
            fills,
            amount_in: wire::amount(v, "amountIn")?,
            amount_out: wire::amount(v, "amountOut")?,
            average_price: wire::text_or_null(v, "averagePrice")?,
            fee: wire::amount(v, "fee")?,
            suggested_bounds: SuggestedBounds::read(wire::field(v, "suggestedBounds")?)?,
        })
    }
}

/// What the chain enforces of a build's calldata (BACKEND_API 3.6; TRANSACTIONS 1, 2), decoded from it; none where the
/// entry has none, all none for a ladder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Enforced {
    /// The worst tick a take's entries name, or the tick an order rests at.
    pub limit_tick: Option<Tick>,
    /// The most of the input token spent, in wei.
    pub max_in: Option<U256>,
    /// The least of the output token received, in wei.
    pub min_out: Option<U256>,
    /// The router's deadline, unix seconds.
    pub deadline: Option<u64>,
}

impl Enforced {
    /// `enforced`.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        Ok(Self {
            limit_tick: small_or_null(v, "limitTick")?.map(Tick),
            max_in: amount_or_null(v, "maxIn")?,
            min_out: amount_or_null(v, "minOut")?,
            deadline: wire::number_or_null(v, "deadline")?,
        })
    }
}

/// A fill a build estimates (BACKEND_API 3.6): the order filled, `units × 10^q` of its base (OLO_INDEXING 1.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EstimatedFill {
    /// The order's tick.
    pub tick: Tick,
    /// The base unit's exponent.
    pub q: u8,
    /// The units filled.
    pub units: u64,
}

/// What a build read at its view and the chain may have left by inclusion (BACKEND_API 3.6; TRANSACTIONS 1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Estimated {
    /// A take's fills in the order it fills them; empty without a take.
    pub fills: Vec<EstimatedFill>,
    /// The take's base filled, in wei; none without a take.
    pub base: Option<U256>,
    /// Its quote before the fee.
    pub quote: Option<U256>,
    /// Its fee.
    pub fee: Option<U256>,
    /// Its quote / base before the fee (1.2).
    pub average_price: Option<String>,
    /// Whether a `LIMIT GTC` or a `LIMIT_MAKER` crosses at the view (TRANSACTIONS 3, "Crossing"); none for a take.
    pub crosses: Option<bool>,
    /// A place's market version at the view: no promise.
    pub expected_version: Option<VersionNo>,
    /// The position the build picked for a place: no promise.
    pub expected_position: Option<Pos>,
}

impl Estimated {
    /// `estimated`.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        let fills = wire::list(v, "fills")?
            .iter()
            .map(|f| {
                Ok(EstimatedFill {
                    tick: Tick(small(f, "tick")?),
                    q: small(f, "q")?,
                    units: wire::number(f, "units")?,
                })
            })
            .collect::<Result<_, WireError>>()?;
        let crosses = wire::field(v, "crosses")?;
        let crosses = if crosses.is_null() {
            None
        } else {
            Some(wire::flag(v, "crosses")?)
        };
        Ok(Self {
            fills,
            base: amount_or_null(v, "base")?,
            quote: amount_or_null(v, "quote")?,
            fee: amount_or_null(v, "fee")?,
            average_price: wire::text_or_null(v, "averagePrice")?,
            crosses,
            expected_version: small_or_null(v, "expectedVersion")?.map(VersionNo),
            expected_position: small_or_null(v, "expectedPosition")?.map(Pos),
        })
    }
}

/// A build's simulation (BACKEND_API 3.6; TRANSACTIONS 3): whether `main` ran at the view's block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Simulation {
    /// It ran.
    pub ok: bool,
    /// The block it ran at.
    pub block: u64,
    /// A revert's reason: `Error(string)`'s text, else the revert data in hex; none for a revert without data and for
    /// a success.
    pub revert_reason: Option<String>,
}

impl Simulation {
    /// `simulation`.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        Ok(Self {
            ok: wire::flag(v, "ok")?,
            block: wire::number(v, "block")?,
            revert_reason: wire::text_or_null(v, "revertReason")?,
        })
    }
}
