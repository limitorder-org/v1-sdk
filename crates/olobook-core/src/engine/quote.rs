//! Building a take (TRANSACTIONS 3, "Picking orders", "Flips"; OLO_INDEXING 6, "Building a take"; BACKEND_API 3.2 to
//! 3.4): one version's resting orders on the consumed side, best price first and the request maker's own left out
//! (TRANSACTIONS 3, "Own orders": by the address each order's word holds), and on the market's current version what the
//! pending flips of its Flip to Make pairs would add (`engine::jit`). A take is picked twice, with the gas each order
//! adds counted and by price alone, and the better one stands ([`quote_version`]); between versions, and between a
//! swap's markets, the best take stands in the same way (`rank`): the one that fills more of the request and gives
//! more, else the one that gives more for what it pays, gas counted, then the one with fewer flips. Without a gas price
//! the take goes by price alone, and its flips stand only when they fill more and give more, or give 5 bps more. A
//! caller that must meet a bound falls back to [`quote_by_price`], and a quote suggests bounds that this one always
//! meets ([`suggested_bounds`]).
//!
//! Each order is named at the tick seen and within the limit: the orders picked, best price first, then the absorbers
//! of a take by price alone, then the backups; the amount and FOK's maxLeft are as `executable` sends them. Refused:
//! nothing on offer, less than a unit of what is, an exact output the book cannot meet (unless what it does not fill
//! rests: a takeThenRest's take, OLO_INDEXING 3), a tolerance past 77 bits, and a buy whose exact quote reaches the
//! AmountOverflow threshold (OLO_INDEXING 6).

mod bounds;
mod dust;
mod executable;
mod list;
mod pick;
mod rank;
mod side;
mod spares;

use alloy_primitives::{Address, U256};
use std::collections::BTreeSet;

use crate::engine::book::{BookOrder, SideFilter};
use crate::engine::error::EngineError;
use crate::engine::estimate::EstimatedTake;
use crate::engine::gas::GasPrice;
use crate::engine::jit::JitOrder;
use crate::engine::overlay::Overlay;
use crate::engine::walk::TakeOutcome;
use crate::protocol::ids::{MarketId, Tick, VersionNo};
use crate::protocol::intent::Fixed;
use crate::protocol::params::TakeParams;
use crate::protocol::take_list::TakeList;
pub use bounds::suggested_bounds;
pub(crate) use bounds::{at_least, limit_of};
pub(crate) use executable::MAX_AMOUNT;
pub(crate) use rank::{best, firsts};
use side::VersionSide;

/// The most flips a take carries, and the most a request may allow (TRANSACTIONS 3, "Flips"; BACKEND_API 1.5, 3.3,
/// `maxFlips`): a quote or a build that allows more is refused.
pub const MAX_FLIPS: u8 = 64;

/// What a quote does with crossing orders on the side it consumes (STATE.md 5.2).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Crossing {
    /// Never named: the document's resting orders.
    #[default]
    Leave,
    /// Named first, at their own ticks, as a bonus (OLO_INDEXING 6).
    Bonus,
}

/// Absorbers: finer-q orders after the one the request stops in, within `max_bps` of its price, at most `max_orders`
/// kept of `max_candidates` read. Whatever `max_bps`, an absorber is also at most 100 bps worse than the take's average
/// (`NEAR_BPS`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AbsorberPolicy {
    /// The bound past the stopping order's price, bps.
    pub max_bps: u32,
    /// Kept at most.
    pub max_orders: usize,
    /// Read at most.
    pub max_candidates: usize,
}

impl Default for AbsorberPolicy {
    fn default() -> Self {
        Self {
            max_bps: 100,
            max_orders: 4,
            max_candidates: 32,
        }
    }
}

/// Backups: orders after the quote's, until `cover` times the quoted base is covered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BackupPolicy {
    /// The base to cover, a multiple of the quoted base (numerator, denominator).
    pub cover: (u64, u64),
    /// Whether what the order filled in part has left counts toward the cover.
    pub counts_partial: bool,
    /// At most this many backups.
    pub max_orders: usize,
    /// How far past the worst fill's price a backup may be, bps: none, as far as the request's limit.
    pub max_bps: Option<u32>,
    /// The largest share of the cover from one maker (numerator, denominator).
    pub maker_share: (u64, u64),
    /// A backup whose open base × P(tick) is below this, quote wei, is skipped.
    pub min_notional: U256,
    /// The bound reaches at least this many maker ticks past the worst fill.
    pub min_ticks: u32,
}

impl Default for BackupPolicy {
    fn default() -> Self {
        Self {
            cover: (1, 1),
            counts_partial: true,
            max_orders: 16,
            max_bps: Some(100),
            maker_share: (1, 1),
            min_notional: U256::ZERO,
            min_ticks: 0,
        }
    }
}

/// A take request (BACKEND_API 3.2, 3.4, 3.5).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TakeRequest {
    /// The market.
    pub market: MarketId,
    /// The amount the request fixes and its side.
    pub fixed: Fixed,
    /// The worst tick: a buy's highest, a sell's lowest.
    pub limit_tick: Option<Tick>,
    /// The version to fill (the confirmed one), or the best (BACKEND_API 3.4).
    pub version: Option<VersionNo>,
    /// Makers whose orders are left out, by the address each order's word holds ([`BookOrder::maker`], never its
    /// attribution): the request's maker, the wallet or the clone it goes `via` (TRANSACTIONS 3, "Own orders", as
    /// "Crossing" counts them: the wallet's other clones are other makers; OLO_INDEXING 6).
    pub exclude: BTreeSet<Address>,
    /// Crossing orders.
    pub crossing: Crossing,
    /// Fill or kill.
    pub fok: bool,
    /// Absorbers, or none.
    pub absorbers: Option<AbsorberPolicy>,
    /// Backups.
    pub backups: BackupPolicy,
    /// At most this many orders the request fills.
    pub max_orders: usize,
    /// An exact output the book cannot meet is quoted as far as the book goes, not refused: a takeThenRest's take,
    /// whose remainder rests at the limit (OLO_INDEXING 3, "takeThenRest"; TRANSACTIONS 2, a crossing LIMIT GTC).
    pub rests: bool,
    /// What a unit of gas costs in the market's quote token (TRANSACTIONS 3, "What gas costs"): none, and the orders
    /// are picked by price alone.
    pub gas: Option<GasPrice>,
    /// The most pending flips the take may carry, at most [`MAX_FLIPS`]: a quote that allows more is refused
    /// ([`EngineError::TooManyFlips`]). Only a router call carries any (BACKEND_API 3.3).
    pub max_flips: u8,
    /// An exact input sent as the router's auto amount, 0: all of `amountIn`, whatever that is when the call runs
    /// (BACKEND_API 3.7). The take is walked at all of it, dust into the backups included. An exact output is refused.
    pub auto: bool,
}

impl TakeRequest {
    /// A request with the defaults: FOK for an exact output, `AbsorberPolicy::default()`, `BackupPolicy::default()`, at
    /// most 1,000 orders, no gas price and no flips.
    pub fn new(market: MarketId, fixed: Fixed, limit_tick: Option<Tick>) -> Self {
        Self {
            market,
            fixed,
            limit_tick,
            version: None,
            exclude: BTreeSet::new(),
            crossing: Crossing::Leave,
            fok: fixed.exact_out(),
            absorbers: Some(AbsorberPolicy::default()),
            backups: BackupPolicy::default(),
            max_orders: 1_000,
            rests: false,
            gas: None,
            max_flips: 0,
            auto: false,
        }
    }
}

/// A take as it is sent, and what it does on the quoted book.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TakeQuote {
    /// The version filled.
    pub version: VersionNo,
    /// The market's K.
    pub k: U256,
    /// The params: A, the mode, maxLeft, the version's tag.
    pub params: TakeParams,
    /// The list, each flipped leg named where it rests once the flips ran.
    pub list: TakeList,
    /// The take on the quoted book, after its flips.
    pub outcome: TakeOutcome,
    /// The rounding the user accepts (BACKEND_API 3.2).
    pub residual: U256,
    /// Whether the book meets the request: all of it, or for an exact input all but dust.
    pub complete: bool,
    /// The flips it carries, in the order the call does (TRANSACTIONS 3, "Flips"): a take with any is a `swapRoute` of
    /// one hop, never a take on the book itself.
    pub flips: Vec<JitOrder>,
    /// What a router call of it is estimated to use (BACKEND_API 3.3, `gas`).
    pub gas: u64,
}

impl TakeQuote {
    /// What the take pays and gives on the quoted book: a buy's quote and fee for its base, a sale's base for its quote
    /// less the fee.
    pub fn amounts(&self) -> (U256, U256) {
        self.outcome.amounts(self.params.buy_base)
    }

    /// The take, one of `market` on the view it was quoted at, as an answer describes it (BACKEND_API 3.3, "The take in
    /// an answer"): with the flips and the gas of the router's call when `wallet` funds it, or as a take on the book
    /// itself, which has neither.
    pub fn estimated(
        &self,
        view: &Overlay<'_>,
        market: MarketId,
        wallet: bool,
    ) -> Result<EstimatedTake, EngineError> {
        let routed = wallet.then_some((self.flips.as_slice(), self.gas));
        EstimatedTake::of(view, (market, self.params.buy_base), &self.outcome, routed)
    }
}

/// An order a take is to fill: the base it takes of it, and whether that leaves the order some.
#[derive(Clone, Copy, Debug)]
struct Fill {
    order: BookOrder,
    taken: U256,
    partial: bool,
}

/// The versions with orders on the side a request consumes, none of a maker it excludes, highest first; the market's
/// current one too when a flip may bring it some.
pub(crate) fn versions(view: &Overlay<'_>, req: &TakeRequest) -> Vec<VersionNo> {
    if let Some(v) = req.version {
        return vec![v];
    }
    let filter = SideFilter {
        version: None,
        resting: true,
        crossing: req.crossing == Crossing::Bonus,
    };
    let orders = crate::engine::book::side(view, req.market, !req.fixed.buy(), filter);
    let orders = orders.iter().filter(|o| !req.exclude.contains(&o.maker()));
    let mut set: BTreeSet<VersionNo> = orders.map(|o| o.version).collect();
    if req.max_flips > 0
        && let Some(market) = view.state().book().market(req.market)
    {
        set.insert(market.current_version);
    }
    set.into_iter().rev().collect()
}

/// The take a request is sent as: of the version its request names, or of the one whose take is the better, the higher
/// on a tie (BACKEND_API 3.4, "One version").
pub fn quote(view: &Overlay<'_>, req: &TakeRequest) -> Result<TakeQuote, EngineError> {
    let mut takes = Vec::new();
    let mut refusal = EngineError::NothingExecutable;
    for version in versions(view, req) {
        match quote_version(view, req, version) {
            Ok(take) => takes.push(take),
            // The first refusal that says more than that a version has nothing on offer.
            Err(e) if refusal == EngineError::NothingExecutable => refusal = e,
            Err(_) => {}
        }
    }
    best(takes, |take| (take, req.market, req.gas))?.ok_or(refusal)
}

/// One version's take (TRANSACTIONS 3, "Picking orders"): with a gas price, the better of the take picked with gas
/// counted and the one by price alone; without one, by price alone, its flips kept only when they fill more of the
/// request, dust aside, and give more, or give 5 bps more for what they pay than a take without any.
pub fn quote_version(
    view: &Overlay<'_>,
    req: &TakeRequest,
    version: VersionNo,
) -> Result<TakeQuote, EngineError> {
    let side = VersionSide::read(view, req, version)?;
    let by_price = side.by_price(req.max_flips);
    let Some(price) = req.gas else {
        return match by_price {
            Ok(flipped) if !flipped.flips.is_empty() => match side.by_price(0) {
                Ok(plain) if !rank::flips_stand(&flipped, &plain)? => Ok(plain),
                Ok(_) | Err(_) => Ok(flipped),
            },
            other => other,
        };
    };
    match (side.with_gas(price), by_price) {
        (Ok(picked), Ok(by_price)) => {
            let takes = vec![picked, by_price];
            best(takes, |take| (take, req.market, req.gas))?.ok_or(EngineError::NothingExecutable)
        }
        (Ok(picked), Err(_)) => Ok(picked),
        (Err(_), by_price) => by_price,
    }
}

/// One version's take by price alone, its flips by price too: the take a build falls back to when another misses a
/// bound, so that only the best prices can fail one (TRANSACTIONS 3, "When gas moves").
pub fn quote_by_price(
    view: &Overlay<'_>,
    req: &TakeRequest,
    version: VersionNo,
) -> Result<TakeQuote, EngineError> {
    VersionSide::read(view, req, version)?.by_price(req.max_flips)
}

/// One version's simple take: its best-priced orders one after the other, none passed over for its gas, no flip carried
/// and none named past those it fills. A swap ranks its versions by it (TRANSACTIONS 3, "Swaps", "At most 16 takes").
pub(crate) fn quote_in_turn(
    view: &Overlay<'_>,
    req: &TakeRequest,
    version: VersionNo,
) -> Result<TakeQuote, EngineError> {
    let resting = TakeRequest {
        max_flips: 0,
        ..req.clone()
    };
    VersionSide::read(view, &resting, version)?.in_turn()
}

/// `take`, of the same amount and version as `req` asks for, with the backups and in the mode that `req` says, its
/// fills the same: what a swap makes of the take it chose once that has set its limit (TRANSACTIONS 3, "Swaps", "The
/// list").
pub(crate) fn resent(
    view: &Overlay<'_>,
    req: &TakeRequest,
    take: &TakeQuote,
) -> Result<TakeQuote, EngineError> {
    // Only what rests is a backup.
    let resting = TakeRequest {
        max_flips: 0,
        ..req.clone()
    };
    VersionSide::read(view, &resting, take.version)?.resent(take)
}

/// The worst amounts a take of `amount` with FOK's `max_left` can do on a list whose worst entry bound is `bound`, the
/// derived bounds TRANSACTIONS 2 calls enforced by the ticks: (quote, base), a buy's quote paid at most and base
/// received at least, a sell's quote received at least and base paid at most. They are what the builder and the checks
/// before signing hold a take to (`protocol::enforce`), here for a quote's suggested bounds (BACKEND_API 3.4).
pub fn worst_of(
    buy: bool,
    quote_mode: bool,
    amount: U256,
    max_left: U256,
    bound: Tick,
    fee_ppm: u32,
) -> Result<(U256, U256), EngineError> {
    let (pay, receive) =
        crate::protocol::enforce::take_bounds(buy, quote_mode, amount, max_left, bound, fee_ppm)?;
    Ok(if buy { (pay, receive) } else { (receive, pay) })
}

#[cfg(test)]
mod tests;
