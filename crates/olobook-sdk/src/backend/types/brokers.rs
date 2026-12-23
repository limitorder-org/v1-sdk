//! A wallet's Broker clones as the backend writes them (BACKEND_API 5.3, `GET brokers`): its one-click accounts and
//! hostings, each with its FlipStrategy and its delegates' seats, as the indexing service holds them (IS API 6.5).

use std::collections::BTreeMap;

use alloy_primitives::{Address, U256};
use olobook_core::protocol::ids::MarketId;
use serde_json::Value;

use super::{next_of, or_null, small_or_null};
use crate::wire::{self, WireError};

/// A clone's FlipStrategy (BACKEND_API 5.3 `strategy`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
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

/// A delegate's seat on a clone (BACKEND_API 5.3 `delegates`).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Delegate {
    /// The delegate.
    pub who: Address,
    /// When the seat ends, unix milliseconds: once the block time reaches it, so `view.time` tells whether it has;
    /// `u64::MAX` for a seat that never ends.
    pub expiry: u64,
    /// Its action bits.
    pub actions: u64,
    /// Whether it acts in every market.
    pub all_markets: bool,
    /// Whether the seat was retired.
    pub retired: bool,
    /// The markets it is allowed (true) or refused (false).
    pub markets: BTreeMap<MarketId, bool>,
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
        Ok(Self {
            who: wire::address(v, "who")?,
            expiry: wire::number(v, "expiry")?,
            actions: wire::number(v, "actions")?,
            all_markets: wire::flag(v, "allMarkets")?,
            retired: wire::flag(v, "retired")?,
            markets,
        })
    }
}

/// A Broker clone (BACKEND_API 5.3): as Binance lists an account's sub-accounts.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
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

/// Which page of a wallet's Broker clones (BACKEND_API 5.3, `GET brokers`). The default is the first page, of up to
/// 1,000 clones. The next page is the one `after` the answer's `next`; an answer without one is the last. A service
/// from before the pages answers every clone to the default and does not know `after` and `limit`, which are sent only
/// when given.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BrokerPage {
    /// `after`, the previous page's `next`: the clones with an address above it.
    pub after: Option<Address>,
    /// `limit`, clones: 1 to 1,000; none is the backend's 1,000.
    pub limit: Option<u32>,
}

impl BrokerPage {
    /// Its parameters, each when given.
    pub(crate) fn parameters(self) -> impl Iterator<Item = (&'static str, String)> {
        let after = self.after.map(|a| ("after", wire::write_address(a)));
        let limit = self.limit.map(|l| ("limit", l.to_string()));
        after.into_iter().chain(limit)
    }
}

/// A page of a wallet's Broker clones (BACKEND_API 5.3, `GET brokers`).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Brokers {
    /// The block the indexing service was read at.
    pub as_of_block: u64,
    /// The page's clones, by address.
    pub brokers: Vec<Broker>,
    /// The next page's [`BrokerPage::after`]; none when no clone follows.
    pub next: Option<Address>,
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
            next: next_of(v, wire::address_or_null)?,
        })
    }
}
