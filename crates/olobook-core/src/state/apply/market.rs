//! Market events (EVENTS.md 4.1 to 4.5; OLO_INDEXING 1.1, 1.3, 1.7, 5.2): listings, their proprietary lister,
//! new versions and warmed positions.

use alloy_primitives::Address;

use crate::protocol::config_word::ConfigWord;
use crate::protocol::events::{MarketConfigSet, MarketListed, PoolWarmed, ProprietaryMarketListed};
use crate::protocol::ids::{MarketId, TokenId, VersionNo};
use crate::state::apply::context::{LogAt, TxState};
use crate::state::apply::records::add;
use crate::state::deployment::{
    DeploymentState, Markets, Settings, Tokens, VersionKey, Versions, WarmRanges,
};
use crate::state::error::{ApplyError, Check};
use crate::state::types::{
    BookSettings, Market, PairTerms, Token, Version, VersionCause, WarmRange,
};

/// A listing's token ids and the tokens it registers (OLO_INDEXING 1.3).
struct Registry {
    base_id: TokenId,
    quote_id: TokenId,
    new: Vec<(TokenId, Address)>,
}

/// The ids the registry assigns to a listing's two tokens, registering new ones in this order: base, then quote
/// (OLO_INDEXING 1.3).
fn token_ids(
    state: &DeploymentState,
    base: Address,
    quote: Address,
) -> Result<Registry, &'static str> {
    let mut next = state.book().tokens().next_back().map_or(0, |(id, _)| id.0);
    let mut new: Vec<(TokenId, Address)> = Vec::new();
    let mut id_of =
        |address: Address, new: &mut Vec<(TokenId, Address)>| -> Result<TokenId, &'static str> {
            if let Some(id) = state.token_id(address) {
                return Ok(id);
            }
            if let Some((id, _)) = new.iter().find(|(_, a)| *a == address) {
                return Ok(*id);
            }
            next = next.checked_add(1).ok_or("token ids past 2^32 − 1")?;
            new.push((TokenId(next), address));
            Ok(TokenId(next))
        };
    let base_id = id_of(base, &mut new)?;
    let quote_id = id_of(quote, &mut new)?;
    Ok(Registry {
        base_id,
        quote_id,
        new,
    })
}

/// A listing that passed EVENTS.md 4.1's checks.
struct Listing {
    c: ConfigWord,
    registry: Registry,
    settings: BookSettings,
}

/// EVENTS.md 4.1's checks: the next id, C's structure, version 1 and its id, the registry's ids.
fn check_listing(
    state: &DeploymentState,
    at: &LogAt,
    event: &MarketListed,
) -> Result<Listing, ApplyError> {
    let expected = state
        .book()
        .markets()
        .next_back()
        .map_or(Some(1), |(id, _)| id.0.checked_add(1))
        .ok_or(at.state("market ids past 2^32 − 1"))?;
    if event.market_id.0 != expected {
        return Err(at.check(Check::MarketIdNotNext {
            market_id: event.market_id,
            expected: MarketId(expected),
        }));
    }
    let c = ConfigWord::decode(event.config);
    c.check_structure()
        .map_err(|fault| at.check(Check::ConfigStructure { fault }))?;
    if c.version != VersionNo(1) || c.market_id != event.market_id {
        return Err(at.check(Check::ConfigIdentity {
            market_id: c.market_id,
            version: c.version,
        }));
    }
    let registry = token_ids(state, event.base, event.quote).map_err(|what| at.state(what))?;
    if (c.base_id, c.quote_id) != (registry.base_id, registry.quote_id) {
        return Err(at.check(Check::TokenIds {
            base_id: c.base_id,
            quote_id: c.quote_id,
            expected_base: registry.base_id,
            expected_quote: registry.quote_id,
        }));
    }
    let settings = state
        .book()
        .settings()
        .ok_or(at.state("no book settings"))?
        .clone();
    check_terms(state, at, event, &c, &settings)?;
    Ok(Listing {
        c,
        registry,
        settings,
    })
}

/// EVENTS.md 4.1: C's fee at least the pair's floor when set, else the global floor; C's share the pair's when set,
/// else the global share (OLO_INDEXING 1.7).
fn check_terms(
    state: &DeploymentState,
    at: &LogAt,
    event: &MarketListed,
    c: &ConfigWord,
    settings: &BookSettings,
) -> Result<(), ApplyError> {
    let pair = if event.base < event.quote {
        (event.base, event.quote)
    } else {
        (event.quote, event.base)
    };
    let terms = PairTerms::of(state.book().pair_default(pair).copied(), settings);
    let floor_ppm = terms.floor_ppm;
    if c.fee_ppm < floor_ppm {
        return Err(at.check(Check::BelowFeeFloor {
            fee_ppm: c.fee_ppm,
            floor_ppm,
        }));
    }
    let share_bps = terms.maker_bps;
    if c.maker_bps != share_bps {
        return Err(at.check(Check::ShareNotPairs {
            maker_bps: c.maker_bps,
            share_bps,
        }));
    }
    Ok(())
}

/// `MarketListed` (EVENTS.md 4.1): the checks, then the tokens, the market, version 1 and `nativeFees`.
pub(crate) fn market_listed(
    state: &mut DeploymentState,
    at: &LogAt,
    tx: &mut TxState,
    event: &MarketListed,
) -> Result<(), ApplyError> {
    let Listing {
        c,
        registry,
        mut settings,
    } = check_listing(state, at, event)?;
    for (id, address) in registry.new {
        let token = Token {
            address,
            symbol: None,
            name: None,
            decimals: None,
            registered_block: at.ordinal.block,
            metadata_block: 0,
        };
        state
            .set::<Tokens>(id, Some(token))
            .map_err(|e| at.invariant(e))?;
    }
    let market = Market {
        market_id: event.market_id,
        key: c.key(),
        base_id: registry.base_id,
        quote_id: registry.quote_id,
        spacing: c.spacing,
        min_quote: c.min_quote,
        proprietary: c.proprietary,
        proprietary_lister: None,
        proprietary_policy: None,
        current_version: VersionNo(1),
        listing_fee_paid: settings.listing_fee,
        listed: at.ordinal,
        listed_tx: at.tx,
        listed_time: at.time,
    };
    state
        .set::<Markets>(event.market_id, Some(market))
        .map_err(|e| at.invariant(e))?;
    let version = Version {
        version: VersionNo(1),
        fee_ppm: c.fee_ppm,
        maker_bps: c.maker_bps,
        cause: VersionCause::Listing,
        made: at.ordinal,
        made_tx: at.tx,
        made_time: at.time,
    };
    state
        .set::<Versions>((event.market_id, VersionNo(1)), Some(version))
        .map_err(|e| at.invariant(e))?;
    settings.native_fees = add(settings.native_fees, settings.listing_fee, "native fees")
        .map_err(|e| at.arithmetic(e))?;
    state
        .set::<Settings>((), Some(settings))
        .map_err(|e| at.invariant(e))?;
    tx.listed.insert(event.market_id);
    if c.proprietary {
        tx.proprietary.insert(event.market_id, false);
    }
    Ok(())
}

/// `ProprietaryMarketListed` (EVENTS.md 4.2).
pub(crate) fn proprietary_listed(
    state: &mut DeploymentState,
    at: &LogAt,
    tx: &mut TxState,
    event: &ProprietaryMarketListed,
) -> Result<(), ApplyError> {
    let market_id = event.market_id;
    let mut market = state
        .book()
        .market(market_id)
        .ok_or(at.check(Check::UnknownMarket { market_id }))?
        .clone();
    if !tx.listed.contains(&market_id) {
        return Err(at.check(Check::NotListedInTransaction { market_id }));
    }
    if !market.proprietary {
        return Err(at.check(Check::NotProprietary { market_id }));
    }
    if market.proprietary_lister.is_some() {
        return Err(at.check(Check::ListerAlreadySet { market_id }));
    }
    market.proprietary_lister = Some(event.lister);
    market.proprietary_policy = Some(event.policy);
    state
        .set::<Markets>(market_id, Some(market))
        .map_err(|e| at.invariant(e))?;
    tx.proprietary.insert(market_id, true);
    Ok(())
}

/// `MarketConfigSet` (EVENTS.md 4.4).
pub(crate) fn market_config_set(
    state: &mut DeploymentState,
    at: &LogAt,
    event: &MarketConfigSet,
) -> Result<(), ApplyError> {
    let market_id = event.market_id;
    let mut market = state
        .book()
        .market(market_id)
        .ok_or(at.check(Check::UnknownMarket { market_id }))?
        .clone();
    let current = market.current_version;
    let expected = current
        .0
        .checked_add(1)
        .ok_or(at.state("versions past 2^16 − 1"))?;
    if event.version.0 != expected {
        return Err(at.check(Check::VersionNotNext {
            version: event.version,
            expected: VersionNo(expected),
        }));
    }
    let c = ConfigWord::decode(event.config);
    if c.version != event.version {
        return Err(at.check(Check::ConfigIdentity {
            market_id: c.market_id,
            version: c.version,
        }));
    }
    if c.key() != market.key || c.market_id != market_id {
        return Err(at.check(Check::ConfigKey { market_id }));
    }
    let before = state
        .book()
        .version((market_id, current))
        .ok_or(at.state("a market without its current version"))?;
    let cause = match (c.fee_ppm != before.fee_ppm, c.maker_bps != before.maker_bps) {
        (true, false) => VersionCause::Fee,
        (false, true) => VersionCause::Share,
        (true, true) | (false, false) => {
            return Err(at.check(Check::NotOneChange {
                version: event.version,
            }));
        }
    };
    let version = Version {
        version: event.version,
        fee_ppm: c.fee_ppm,
        maker_bps: c.maker_bps,
        cause,
        made: at.ordinal,
        made_tx: at.tx,
        made_time: at.time,
    };
    state
        .set::<Versions>((market_id, event.version), Some(version))
        .map_err(|e| at.invariant(e))?;
    market.current_version = event.version;
    state
        .set::<Markets>(market_id, Some(market))
        .map_err(|e| at.invariant(e))
}

/// The positions of a version: 2^32.
const POSITIONS: u64 = 1 << 32;

/// The ranges a `PoolWarmed` of `n` positions from `from` stores (EVENTS.md 4.5): `n' = min(n, 2^32)`, as two
/// ranges, the one from 0 first, when it passes 2^32 − 1.
fn warm_ranges(from: u32, n: u64, made: crate::protocol::ids::Ordinal) -> Vec<WarmRange> {
    let n = n.min(POSITIONS);
    // `from < 2^32` and `n ≤ 2^32`: neither sum nor difference leaves u64.
    let to_end = POSITIONS.wrapping_sub(u64::from(from));
    if n > to_end {
        vec![
            WarmRange {
                from: 0,
                n: n.wrapping_sub(to_end),
                made,
            },
            WarmRange {
                from,
                n: to_end,
                made,
            },
        ]
    } else {
        vec![WarmRange { from, n, made }]
    }
}

/// `PoolWarmed` (EVENTS.md 4.5).
pub(crate) fn pool_warmed(
    state: &mut DeploymentState,
    at: &LogAt,
    event: &PoolWarmed,
) -> Result<(), ApplyError> {
    let key: VersionKey = (event.market_id, event.version);
    if state.book().version(key).is_none() {
        return Err(at.check(Check::UnknownVersion {
            market_id: event.market_id,
            version: event.version,
        }));
    }
    let mut ranges = state.book().warm_ranges(key).to_vec();
    ranges.extend(warm_ranges(event.from.0, event.n, at.ordinal));
    state
        .set::<WarmRanges>(key, Some(ranges))
        .map_err(|e| at.invariant(e))
}
