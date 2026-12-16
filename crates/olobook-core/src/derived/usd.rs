//! USD prices (ALGORITHMS.md 4): a stablecoin is worth exactly 1 USD; any other token takes the mid of its deepest
//! qualifying market against a stablecoin, either way round, its depth valued in the stablecoin within a band around
//! the mid. No two-hop prices; a token with no qualifying market has no USD price. A token whose decimals are unknown
//! (SYNC.md 5.3) is no stablecoin S of any candidate, and any USD amount that divides by its 10^decimals is none (3,
//! 4). The client settings are CONFIG.md 4.

use alloy_primitives::{Address, U256};
use std::collections::{BTreeMap, BTreeSet};

use crate::derived::error::DerivedError;
use crate::derived::rational::Rational;
use crate::protocol::grid::quote_down;
use crate::protocol::ids::{MarketId, TokenId};
use crate::state::DeploymentState;
use crate::state::formulas::hourly::open_order;
use crate::state::formulas::price::{mid, price};
use crate::state::types::Market;

/// `usdBandBps`'s scale: a band of `b / 10^4` (ALGORITHMS.md 4 step 3).
const BPS: u32 = 10_000;

/// The client settings USD prices are computed with (CONFIG.md 4).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsdSettings {
    /// Tokens worth exactly 1 USD, by address (`chains[].stablecoins`).
    pub stablecoins: BTreeSet<Address>,
    /// The band around a candidate's mid within which its depth counts, bps (`usd_band_bps`, default 200).
    pub band_bps: u32,
    /// The least depth a candidate needs, whole USD (`usd_depth_floor_usd`, default 1,000).
    pub depth_floor_usd: u64,
    /// Whether proprietary markets may be candidates (`include_proprietary`; ALGORITHMS.md 1.3).
    pub include_proprietary: bool,
}

/// Where a token's USD price comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UsdSource {
    /// The token is a stablecoin (ALGORITHMS.md 4 step 1).
    Stablecoin,
    /// The deepest qualifying candidate (step 5) and its depth, USD.
    Market {
        /// The candidate market.
        market: MarketId,
        /// Its depth: the smaller side's value, USD.
        depth: Rational,
    },
}

/// A token's USD price.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsdPrice {
    /// USD per wei of the token.
    pub per_wei: Rational,
    /// Where it comes from.
    pub source: UsdSource,
}

impl UsdPrice {
    /// USD per whole token: `usd(per wei) × 10^decimals` (ALGORITHMS.md 4).
    pub fn per_token(&self, decimals: u8) -> Result<Rational, DerivedError> {
        Ok(self.per_wei.mul(&ten_to(decimals))?)
    }

    /// USD per whole token of `token`; none when its decimals are unknown.
    pub fn per_token_of(
        &self,
        state: &DeploymentState,
        token: TokenId,
    ) -> Result<Option<Rational>, DerivedError> {
        decimals(state, token)?
            .map(|d| self.per_token(d))
            .transpose()
    }
}

/// The USD prices of the registered tokens that have one, by token id.
pub type UsdPrices = BTreeMap<TokenId, UsdPrice>;

/// Every registered token's USD price (ALGORITHMS.md 4): tokens with none are left out.
pub fn usd_prices(
    state: &DeploymentState,
    settings: &UsdSettings,
) -> Result<UsdPrices, DerivedError> {
    let mut prices = UsdPrices::new();
    for (id, _) in state.book().tokens() {
        if let Some(found) = usd_price(state, *id, settings)? {
            prices.insert(*id, found);
        }
    }
    Ok(prices)
}

/// A token's USD price (ALGORITHMS.md 4), or none.
pub fn usd_price(
    state: &DeploymentState,
    token: TokenId,
    settings: &UsdSettings,
) -> Result<Option<UsdPrice>, DerivedError> {
    if is_stablecoin(state, token, settings)? {
        // Step 1: 1 USD per whole token, 10^−decimals per wei; none with unknown decimals.
        let Some(d) = decimals(state, token)? else {
            return Ok(None);
        };
        let per_wei = Rational::integer(1u8).div(&ten_to(d))?;
        return Ok(Some(UsdPrice {
            per_wei,
            source: UsdSource::Stablecoin,
        }));
    }
    let floor = Rational::integer(settings.depth_floor_usd);
    let mut chosen: Option<(MarketId, Rational, Rational)> = None;
    // Step 2: the non-proprietary markets between the token and a stablecoin, either way round; ascending ids, so
    // that a tie keeps the lowest (step 5).
    for (id, market) in state.book().markets() {
        if market.proprietary && !settings.include_proprietary {
            continue;
        }
        let Some(stable) = stable_side(state, market, token, settings)? else {
            continue;
        };
        let Some(m) = mid(state, *id)?.map(|r| Rational::of_ratio(&r)) else {
            // Step 3: a candidate without a mid has no depth.
            continue;
        };
        let depth = depth(state, market, &m, stable, settings)?;
        // Steps 4 and 5: it qualifies at the floor, and the deepest wins.
        if depth >= floor && chosen.as_ref().is_none_or(|(_, best, _)| depth > *best) {
            chosen = Some((*id, depth, m));
        }
    }
    let Some((market, depth, m)) = chosen else {
        return Ok(None);
    };
    let Some(found) = state.book().market(market) else {
        return Err(DerivedError::UnknownMarket(market));
    };
    // A candidate's stablecoin has known decimals (`stable_side`).
    let Some(d) = decimals(state, stable_id(found, token))? else {
        return Ok(None);
    };
    let scale = ten_to(d);
    // Step 5: X/S gives M / 10^decimals(S) (M is S wei per X wei); S/X gives 1 / (M × 10^decimals(S)).
    let per_wei = if found.base_id == token {
        m.div(&scale)?
    } else {
        Rational::integer(1u8).div(&m.mul(&scale)?)?
    };
    Ok(Some(UsdPrice {
        per_wei,
        source: UsdSource::Market { market, depth },
    }))
}

/// Which side of a candidate the stablecoin is on: the quote of X/S, the base of S/X; none when the market is not a
/// candidate for `token`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StableSide {
    Quote,
    Base,
}

fn stable_side(
    state: &DeploymentState,
    market: &Market,
    token: TokenId,
    settings: &UsdSettings,
) -> Result<Option<StableSide>, DerivedError> {
    if market.base_id == token && is_candidate_stablecoin(state, market.quote_id, settings)? {
        Ok(Some(StableSide::Quote))
    } else if market.quote_id == token && is_candidate_stablecoin(state, market.base_id, settings)?
    {
        Ok(Some(StableSide::Base))
    } else {
        Ok(None)
    }
}

/// The candidate's stablecoin: the token on the other side from `token`.
fn stable_id(market: &Market, token: TokenId) -> TokenId {
    if market.base_id == token {
        market.quote_id
    } else {
        market.base_id
    }
}

/// A candidate's depth (ALGORITHMS.md 4 step 3): its resting orders within the band, each side valued in the
/// stablecoin, the smaller side's USD.
fn depth(
    state: &DeploymentState,
    market: &Market,
    m: &Rational,
    stable: StableSide,
    settings: &UsdSettings,
) -> Result<Rational, DerivedError> {
    let band = Rational::new(settings.band_bps.into(), BPS.into())?;
    let one = Rational::integer(1u8);
    let low = m.mul(&one.sub(&band)?)?;
    let high = m.mul(&one.add(&band)?)?;
    let stable_id = match stable {
        StableSide::Quote => market.quote_id,
        StableSide::Base => market.base_id,
    };
    // A candidate's stablecoin has known decimals (`stable_side`); without them it would have no depth.
    let Some(d) = decimals(state, stable_id)? else {
        return Ok(Rational::integer(0u8));
    };
    let scale = ten_to(d);
    let bids = side_value(state, market.market_id, true, stable, |p| *p >= low)?;
    let asks = side_value(state, market.market_id, false, stable, |p| *p <= high)?;
    let bids = Rational::amount(bids).div(&scale)?;
    let asks = Rational::amount(asks).div(&scale)?;
    Ok(bids.min(asks))
}

/// A side's value in the stablecoin over its resting orders whose price is in the band: X/S `Σ quoteDown(open, t)`,
/// S/X `Σ open` (ALGORITHMS.md 4 step 3). Levels come best first, so the walk stops at the first one outside.
fn side_value(
    state: &DeploymentState,
    market: MarketId,
    is_bid: bool,
    stable: StableSide,
    in_band: impl Fn(&Rational) -> bool,
) -> Result<U256, DerivedError> {
    let mut value = U256::ZERO;
    for ((_, _, tick), level) in state.levels(market, is_bid) {
        if !in_band(&Rational::of_ratio(&price(*tick)?)) {
            break;
        }
        for (_, order) in &level.resting {
            let Some((tick, open)) = open_order(state, *order) else {
                continue;
            };
            let part = match stable {
                StableSide::Quote => quote_down(open, tick)?,
                StableSide::Base => open,
            };
            value = value
                .checked_add(part)
                .ok_or(crate::protocol::error::ArithmeticError {
                    op: "a side's value",
                })?;
        }
    }
    Ok(value)
}

fn is_stablecoin(
    state: &DeploymentState,
    token: TokenId,
    settings: &UsdSettings,
) -> Result<bool, DerivedError> {
    let found = state
        .book()
        .token(token)
        .ok_or(DerivedError::UnknownToken(token))?;
    Ok(settings.stablecoins.contains(&found.address))
}

/// A stablecoin S a candidate can be priced against: its decimals are known.
fn is_candidate_stablecoin(
    state: &DeploymentState,
    token: TokenId,
    settings: &UsdSettings,
) -> Result<bool, DerivedError> {
    Ok(is_stablecoin(state, token, settings)? && decimals(state, token)?.is_some())
}

/// A token's decimals; none when its metadata was unreadable (SYNC.md 5.3).
pub(crate) fn decimals(
    state: &DeploymentState,
    token: TokenId,
) -> Result<Option<u8>, DerivedError> {
    let found = state
        .book()
        .token(token)
        .ok_or(DerivedError::UnknownToken(token))?;
    Ok(found.decimals)
}

/// `10^decimals` as a rational.
fn ten_to(decimals: u8) -> Rational {
    Rational::integer(num_bigint::BigInt::from(10u8).pow(u32::from(decimals)))
}

#[cfg(test)]
mod tests;
