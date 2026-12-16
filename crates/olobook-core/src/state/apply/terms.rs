//! The market terms an event acts under (OLO_INDEXING 1.1: an order's fee and share are its version's; 1.2: a
//! resting order's tick and worth) and the attribution of a wallet (EVENTS.md 1.4).

use alloy_primitives::{Address, U256};

use crate::protocol::grid;
use crate::protocol::ids::{MarketId, Pos, Tick, TokenId, VersionNo};
use crate::state::apply::context::{EventOut, LogAt};
use crate::state::deployment::{DeploymentState, PositionKey};
use crate::state::error::{ApplyError, Check};

/// The market terms an event of a version acts under (OLO_INDEXING 1.1: fee and share are the version's).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Terms {
    pub(crate) market_id: MarketId,
    pub(crate) version: VersionNo,
    pub(crate) base_id: TokenId,
    pub(crate) quote_id: TokenId,
    pub(crate) spacing: u32,
    pub(crate) min_quote: U256,
    pub(crate) fee_ppm: u32,
    pub(crate) maker_bps: u32,
}

impl Terms {
    /// The terms of `version` of `market_id`: the market and the version must exist.
    pub(crate) fn of(
        state: &DeploymentState,
        at: &LogAt,
        market_id: MarketId,
        version: VersionNo,
    ) -> Result<Self, ApplyError> {
        let market = state
            .book()
            .market(market_id)
            .ok_or(at.check(Check::UnknownMarket { market_id }))?;
        let terms = state
            .book()
            .version((market_id, version))
            .ok_or(at.check(Check::UnknownVersion { market_id, version }))?;
        Ok(Self {
            market_id,
            version,
            base_id: market.base_id,
            quote_id: market.quote_id,
            spacing: market.spacing,
            min_quote: market.min_quote,
            fee_ppm: terms.fee_ppm,
            maker_bps: terms.maker_bps,
        })
    }

    /// The terms of `version` of `market_id`, which must be the market's current version (EVENTS.md 4.6, 4.9, 4.12).
    pub(crate) fn of_current(
        state: &DeploymentState,
        at: &LogAt,
        market_id: MarketId,
        version: VersionNo,
    ) -> Result<Self, ApplyError> {
        let current = state
            .book()
            .market(market_id)
            .ok_or(at.check(Check::UnknownMarket { market_id }))?
            .current_version;
        if version != current {
            return Err(at.check(Check::NotCurrentVersion { version, current }));
        }
        Self::of(state, at, market_id, version)
    }

    /// A tick a maker's order may rest on (EVENTS.md 4.6, 4.9; OLO_INDEXING 1.2).
    fn require_maker_tick(&self, at: &LogAt, tick: Tick) -> Result<(), ApplyError> {
        if grid::is_maker_tick(tick, self.spacing) {
            Ok(())
        } else {
            Err(at.check(Check::NotMakerTick {
                tick,
                spacing: self.spacing,
            }))
        }
    }

    /// A kept order's tick and stored amount (EVENTS.md 4.9, 4.12; since v1-core 8ae05c4): a maker tick and
    /// above 0, worth minQuote or not, since a take can leave an order worth less and a modify that only settles its
    /// fills keeps it resting.
    pub(crate) fn require_kept(
        &self,
        at: &LogAt,
        tick: Tick,
        stored: U256,
    ) -> Result<(), ApplyError> {
        self.require_maker_tick(at, tick)?;
        if stored.is_zero() {
            return Err(at.check(Check::KeptEmpty { tick }));
        }
        Ok(())
    }

    /// A resting order's tick and stored amount: a maker tick, worth minQuote (EVENTS.md 4.6; OLO_INDEXING 1.2).
    pub(crate) fn require_rests(
        &self,
        at: &LogAt,
        tick: Tick,
        stored: U256,
    ) -> Result<(), ApplyError> {
        self.require_maker_tick(at, tick)?;
        let worth =
            grid::meets_min_quote(stored, tick, self.min_quote).map_err(|e| at.arithmetic(e))?;
        if !worth {
            return Err(at.check(Check::BelowMinQuote {
                stored,
                tick,
                min_quote: self.min_quote,
            }));
        }
        Ok(())
    }

    /// The pool position `pos` of this version.
    pub(crate) fn position(&self, pos: Pos) -> PositionKey {
        (self.market_id, self.version, pos)
    }

    /// The maker's two pairs (EVENTS.md 4.6 to 4.10, "Touched").
    pub(crate) fn touch(&self, out: &mut EventOut, maker: Address) {
        out.touch(maker, self.base_id);
        out.touch(maker, self.quote_id);
    }
}

/// `attr(a)` (EVENTS.md 1.4): a registered clone's owner, else `a`.
pub(crate) fn attr(state: &DeploymentState, a: Address) -> Address {
    state
        .book()
        .brokers()
        .find(|(clone, _)| **clone == a)
        .map_or(a, |(_, broker)| broker.owner)
}
