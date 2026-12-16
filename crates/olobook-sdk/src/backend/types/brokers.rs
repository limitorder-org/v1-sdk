//! A wallet's Broker clones as the backend writes them (BACKEND_API 5.3, `GET brokers`): its one-click accounts and
//! hostings, each with its FlipStrategy and its delegates' seats, as the indexing service holds them (IS API 6.5).

use std::collections::BTreeMap;

use alloy_primitives::{Address, U256};
use olobook_core::protocol::ids::MarketId;
use serde_json::Value;

use super::{or_null, small_or_null};
use crate::wire::{self, WireError};

/// A clone's FlipStrategy (BACKEND_API 5.3 `strategy`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlipStrategy {
    /// The strategy.
    pub address: Address,
    /// Its policy's switch.
    pub enabled: bool,
    /// The least fill a flip takes, base wei.
    pub min_eligible_filled: U256,
}

impl FlipStrategy {
    /// A clone's `strategy`.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        Ok(Self {
            address: wire::address(v, "address")?,
            enabled: wire::flag(v, "enabled")?,
            min_eligible_filled: wire::amount(v, "minEligibleFilled")?,
        })
    }
}

/// A delegate's inflow allowance of a token (BACKEND_API 5.3 `inflow`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Inflow {
    /// What remains of it, wei.
    pub remaining: U256,
    /// Whether one is set.
    pub set: bool,
}

/// A delegate's seat on a clone (BACKEND_API 5.3 `delegates`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Delegate {
    /// The delegate.
    pub who: Address,
    /// When the seat ends, unix milliseconds: once the block time reaches it, so `view.time` tells whether it has.
    pub expiry: u64,
    /// Its action bits.
    pub actions: u64,
    /// Whether it acts in every market.
    pub all_markets: bool,
    /// Whether the seat was retired.
    pub retired: bool,
    /// The markets it is allowed (true) or refused (false).
    pub markets: BTreeMap<MarketId, bool>,
    /// Its inflow allowances, by token.
    pub inflow: BTreeMap<Address, Inflow>,
}

/// An object field's entries.
fn entries<'a>(v: &'a Value, name: &str) -> Result<&'a serde_json::Map<String, Value>, WireError> {
    wire::field(v, name)?.as_object().ok_or_else(|| WireError {
        field: name.to_owned(),
        problem: "not an object",
    })
}

impl Delegate {
    /// A row of `delegates`.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        let markets = entries(v, "markets")?
            .iter()
            .map(|(id, allowed)| {
                let id = id.parse().ok().map(MarketId);
                id.zip(allowed.as_bool()).ok_or_else(|| WireError {
                    field: "markets".to_owned(),
                    problem: "not a market id's flag",
                })
            })
            .collect::<Result<_, _>>()?;
        let inflow = entries(v, "inflow")?
            .iter()
            .map(|(token, i)| {
                let at = wire::parse_address(token).ok_or_else(|| WireError {
                    field: "inflow".to_owned(),
                    problem: "a key that is not a lowercase address",
                })?;
                let allowance = Inflow {
                    remaining: wire::amount(i, "remaining")?,
                    set: wire::flag(i, "set")?,
                };
                Ok((at, allowance))
            })
            .collect::<Result<_, WireError>>()?;
        Ok(Self {
            who: wire::address(v, "who")?,
            expiry: wire::number(v, "expiry")?,
            actions: wire::number(v, "actions")?,
            all_markets: wire::flag(v, "allMarkets")?,
            retired: wire::flag(v, "retired")?,
            markets,
            inflow,
        })
    }
}

/// A Broker clone (BACKEND_API 5.3): as Binance lists an account's sub-accounts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Broker {
    /// The clone.
    pub clone: Address,
    /// Whether its owner paused it.
    pub paused: bool,
    /// Its creation's block time, unix milliseconds.
    pub created_time: u64,
    /// Its home market (IS EVENTS 7.5); none before its first order.
    pub home_market_id: Option<MarketId>,
    /// Its FlipStrategy; none without one.
    pub strategy: Option<FlipStrategy>,
    /// Its delegates' seats.
    pub delegates: Vec<Delegate>,
}

impl Broker {
    /// A row of `brokers`.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        Ok(Self {
            clone: wire::address(v, "clone")?,
            paused: wire::flag(v, "paused")?,
            created_time: wire::number(v, "createdTime")?,
            home_market_id: small_or_null(v, "homeMarketId")?.map(MarketId),
            strategy: or_null(wire::field(v, "strategy")?, FlipStrategy::read)?,
            delegates: wire::list(v, "delegates")?
                .iter()
                .map(Delegate::read)
                .collect::<Result<_, _>>()?,
        })
    }
}

/// A wallet's Broker clones (BACKEND_API 5.3, `GET brokers`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Brokers {
    /// The block the indexing service was read at.
    pub as_of_block: u64,
    /// The clones.
    pub brokers: Vec<Broker>,
}

impl Brokers {
    /// The body of `brokers`, its view apart.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        Ok(Self {
            as_of_block: wire::number(v, "asOfBlock")?,
            brokers: wire::list(v, "brokers")?
                .iter()
                .map(Broker::read)
                .collect::<Result<_, _>>()?,
        })
    }
}
