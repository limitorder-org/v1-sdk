//! Building a take (OLO_INDEXING 6, "Building a take"; BACKEND_API 3.2, 3.4): one version's resting orders on the
//! consumed side, best price first and the request maker's own left out (TRANSACTIONS 3, "Own orders": by the address
//! each order's word holds), each named at the tick seen and within the limit; the orders the request needs, then
//! absorbers (finer units after the order the request stops in, kept when they lower the residual) and backups; the
//! amount and FOK's maxLeft as `executable` sends them; the version that fills most of the request, the higher on a tie
//! (BACKEND_API 3.4). Refused: nothing executable, an exact output the book cannot meet (unless what it does not fill
//! rests: a takeThenRest's take, OLO_INDEXING 3), a tolerance past 77 bits, and a buy whose exact quote reaches the
//! AmountOverflow threshold (OLO_INDEXING 6). What the documents leave open, how many orders, absorbers and backups and
//! their bounds, is this engine's own rule: the orders picked in price order, at most `TakeRequest::max_orders` (1,000
//! by default); absorbers as an `AbsorberPolicy` bounds them (by default within 100 bps of the stopping order's price,
//! at most 4 kept of 32 read); backups as a `BackupPolicy` bounds them (by default until the quoted base is covered
//! once, at most 16, within 100 bps past the worst fill's price).

mod executable;
mod list;

use alloy_primitives::{Address, U256};
use num_bigint::BigUint;
use std::collections::{BTreeMap, BTreeSet};

use crate::engine::book::{BookOrder, SideFilter, side};
use crate::engine::error::EngineError;
use crate::engine::num::{self, big, price_den, price_num};
use crate::engine::overlay::Overlay;
use crate::engine::walk::{TakeOutcome, budget};
use crate::protocol::grid::MAX_TICK;
use crate::protocol::ids::{MarketId, Tick, VersionNo};
use crate::protocol::params::{Tag, TakeParams, mode};
use crate::protocol::take_list::TakeList;
pub use executable::{Executable, Fixed};
use executable::{MAX_AMOUNT, MAX_LEFT, On};
use list::Named;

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
/// kept of `max_candidates` read.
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
    /// At most this many backups.
    pub max_orders: usize,
    /// How far past the worst fill's price a backup may be, bps.
    pub max_bps: u32,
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
            max_orders: 16,
            max_bps: 100,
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
    /// Orders named only as orders the request fills, never as absorbers or backups (JIT orders: a flip runs whether
    /// the take reaches it or not).
    pub pick_only: BTreeSet<crate::state::OrderKey>,
    /// An exact output the book cannot meet is quoted as far as the book goes, not refused: a takeThenRest's take,
    /// whose remainder rests at the limit (OLO_INDEXING 3, "takeThenRest"; TRANSACTIONS 2, a crossing LIMIT GTC).
    pub rests: bool,
}

impl TakeRequest {
    /// A request with the defaults: FOK for an exact output, `AbsorberPolicy::default()`, `BackupPolicy::default()`, at
    /// most 1,000 orders.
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
            pick_only: BTreeSet::new(),
            rests: false,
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
    /// The list.
    pub list: TakeList,
    /// The take on the quoted book.
    pub outcome: TakeOutcome,
    /// The rounding the user accepts (BACKEND_API 3.2).
    pub residual: U256,
    /// Whether the book meets the request.
    pub complete: bool,
    /// The most a buy pays, or the least a sell receives, whatever the book does within the list's ticks and FOK.
    pub worst_quote_amount: U256,
    /// The least base a buy receives, or the most a sell pays, likewise.
    pub worst_base_amount: U256,
}

/// The selection's running base and exact quote × 10^43.
#[derive(Default)]
struct Sel {
    base: BigUint,
    num: BigUint,
}

/// How much of an order the request takes, given what is chosen.
struct Target {
    fixed: Fixed,
    budget: Option<(BigUint, BigUint)>,
    need_num: Option<BigUint>,
}

impl Target {
    fn new(fixed: Fixed, fee_ppm: u32) -> Result<Self, EngineError> {
        let (budget, need_num) = match fixed {
            Fixed::QuoteIn(q) => {
                let (n, y) = budget(true, q, fee_ppm)?;
                (Some((big(n), big(y))), None)
            }
            Fixed::QuoteOut(x) => {
                // feePpm ≤ 1,000,000: 10^6 − feePpm ≥ 0, and 0 is taken as 1 as the book takes it.
                let rest = 1_000_000u64.saturating_sub(u64::from(fee_ppm)).max(1);
                let x2 = num::add(&big(x), &BigUint::from(2u8))?;
                let top = num::mul(&num::mul(&x2, &BigUint::from(1_000_000u64))?, &price_den())?;
                (None, Some(num::ceil_div(&top, &BigUint::from(rest))?))
            }
            Fixed::BaseIn(_) | Fixed::BaseOut(_) => (None, None),
        };
        Ok(Self {
            fixed,
            budget,
            need_num,
        })
    }

    /// The base wei of an order with `open` base wei open that the request takes now: whole units of its q.
    fn amount(&self, order: &BookOrder, open: &BigUint, sel: &Sel) -> Result<BigUint, EngineError> {
        let unit = num::pow10(u32::from(order.order.q));
        let units = match (self.fixed, &self.budget, &self.need_num) {
            (Fixed::BaseIn(need), _, _) => {
                num::div(&num::sub_or_zero(&big(need), &sel.base), &unit)?
            }
            (Fixed::BaseOut(need), _, _) => {
                num::ceil_div(&num::sub_or_zero(&big(need), &sel.base), &unit)?
            }
            (Fixed::QuoteIn(_), Some((n, y)), _) => {
                let per = num::mul(&num::mul(&unit, &price_num(order.order.tick)?)?, y)?;
                let room = num::sub_or_zero(&num::mul(n, &price_den())?, &num::mul(&sel.num, y)?);
                num::div(&room, &per)?
            }
            (Fixed::QuoteOut(_), _, Some(need)) => {
                let per = num::mul(&unit, &price_num(order.order.tick)?)?;
                num::ceil_div(&num::sub_or_zero(need, &sel.num), &per)?
            }
            (Fixed::QuoteIn(_) | Fixed::QuoteOut(_), _, _) => BigUint::default(),
        };
        Ok(num::mul(&units, &unit)?.min(open.clone()))
    }

    fn done(&self, sel: &Sel) -> bool {
        match (self.fixed, &self.need_num) {
            (Fixed::BaseIn(need) | Fixed::BaseOut(need), _) => sel.base >= big(need),
            (Fixed::QuoteOut(_), Some(need)) => sel.num >= *need,
            (Fixed::QuoteIn(_) | Fixed::QuoteOut(_), _) => false,
        }
    }
}

/// The candidates: the version's orders on the consumed side within the limit, the excluded makers' left out; with
/// [`Crossing::Bonus`] the crossing ones first.
fn candidates(view: &Overlay<'_>, req: &TakeRequest, version: VersionNo) -> Vec<BookOrder> {
    let buy = req.fixed.buy();
    let within = |o: &BookOrder| {
        req.limit_tick.is_none_or(|limit| {
            if buy {
                o.order.tick <= limit
            } else {
                o.order.tick >= limit
            }
        }) && !req.exclude.contains(&o.maker())
    };
    let of = |resting, crossing| SideFilter {
        version: Some(version),
        resting,
        crossing,
    };
    let mut out: Vec<BookOrder> = Vec::new();
    if req.crossing == Crossing::Bonus {
        out.extend(
            side(view, req.market, !buy, of(false, true))
                .into_iter()
                .filter(within),
        );
    }
    out.extend(
        side(view, req.market, !buy, of(true, false))
            .into_iter()
            .filter(within),
    );
    out
}

fn named(order: BookOrder, partial: bool) -> Named {
    Named {
        order,
        entry_tick: order.order.tick.0,
        partial,
        taken: U256::ZERO,
    }
}

/// The versions with orders on the side a request consumes, highest first.
fn versions(view: &Overlay<'_>, req: &TakeRequest) -> Vec<VersionNo> {
    if let Some(v) = req.version {
        return vec![v];
    }
    let filter = SideFilter {
        version: None,
        resting: true,
        crossing: req.crossing == Crossing::Bonus,
    };
    let set: BTreeSet<VersionNo> = side(view, req.market, !req.fixed.buy(), filter)
        .iter()
        .map(|o| o.version)
        .collect();
    set.into_iter().rev().collect()
}

/// How much of the request a quote fills, in the request's unit, at most the request (BACKEND_API 3.4).
fn filled(q: &TakeQuote, fixed: Fixed) -> U256 {
    let done = if fixed.quote_mode() {
        q.outcome.quote_amount
    } else {
        q.outcome.base
    };
    done.min(fixed.amount())
}

/// The take a request is sent as (BACKEND_API 3.4: the version whose walk fills most of the request, the higher
/// version on a tie).
pub fn quote(view: &Overlay<'_>, req: &TakeRequest) -> Result<TakeQuote, EngineError> {
    let mut best: Option<TakeQuote> = None;
    let mut first_error: Option<EngineError> = None;
    for version in versions(view, req) {
        match quote_version(view, req, version) {
            Ok(q) => {
                if best
                    .as_ref()
                    .is_none_or(|b| filled(&q, req.fixed) > filled(b, req.fixed))
                {
                    best = Some(q);
                }
            }
            Err(e) => {
                first_error.get_or_insert(e);
            }
        }
    }
    best.ok_or(first_error.unwrap_or(EngineError::NothingExecutable))
}

/// The selection: candidates in price order, each taking what the request still needs, until it is met, an order is
/// taken in part, an order takes nothing, or `max_orders`.
fn select(
    target: &Target,
    cands: &[BookOrder],
    max_orders: usize,
) -> Result<(Vec<Named>, usize), EngineError> {
    let mut sel = Sel::default();
    let mut picks = Vec::new();
    let mut exhausted = false;
    for (i, c) in cands.iter().enumerate() {
        if picks.len() >= max_orders || target.done(&sel) || exhausted {
            return Ok((picks, i));
        }
        let open = big(c.open_base()?);
        let f = target.amount(c, &open, &sel)?;
        if f == BigUint::default() {
            return Ok((picks, i));
        }
        exhausted = f < open;
        sel.num = num::add(&sel.num, &num::mul(&f, &price_num(c.order.tick)?)?)?;
        sel.base = num::add(&sel.base, &f)?;
        picks.push(Named {
            taken: num::to_u256(&f)?,
            ..named(*c, exhausted)
        });
    }
    Ok((picks, cands.len()))
}

/// One version's take.
pub fn quote_version(
    view: &Overlay<'_>,
    req: &TakeRequest,
    version: VersionNo,
) -> Result<TakeQuote, EngineError> {
    let state = view.state();
    let market = state
        .book()
        .market(req.market)
        .ok_or(EngineError::UnknownMarket(req.market))?;
    let v = state
        .book()
        .version((req.market, version))
        .ok_or(EngineError::UnknownVersion(req.market, version))?;
    let tag = Tag {
        maker_bps: v.maker_bps,
        fee_ppm: v.fee_ppm,
        version,
    };
    let on = On {
        view,
        k: market.key,
        tag,
        buy: req.fixed.buy(),
    };
    let cands = candidates(view, req, version);
    let target = Target::new(req.fixed, v.fee_ppm)?;
    let (picks, next) = select(&target, &cands, req.max_orders)?;
    if picks.is_empty() {
        return Err(EngineError::NothingExecutable);
    }
    let rest: Vec<BookOrder> = cands
        .get(next..)
        .unwrap_or_default()
        .iter()
        .filter(|o| !req.pick_only.contains(&o.key))
        .copied()
        .collect();
    let partial = picks.iter().any(|p| p.partial);
    let beyond = (!partial)
        .then(|| rest.first().copied())
        .flatten()
        .map(|o| named(o, false));
    let absorbers = absorb(&on, req, &picks, &rest, beyond)?;
    let rest: Vec<BookOrder> = rest
        .into_iter()
        .filter(|o| !absorbers.iter().any(|a| a.order.key == o.key))
        .collect();
    let backups = backups(req, &picks, &rest, market.spacing)?;
    assemble(&on, req, version, &picks, &absorbers, &backups, beyond)
}

/// The residual of an executable: its own when complete, else the largest.
fn residual_of(e: &Option<Executable>) -> U256 {
    match e {
        Some(e) if e.complete => e.residual,
        Some(_) | None => MAX_AMOUNT,
    }
}

fn list_of(
    picks: &[Named],
    absorbers: &[Named],
    backups: &[Named],
) -> Result<TakeList, EngineError> {
    list::build(picks, absorbers, backups).map_err(|_| EngineError::NothingExecutable)
}

/// The executable of the picks and absorbers, the book's next order as `beyond`.
fn exe_of(
    on: &On<'_, '_>,
    req: &TakeRequest,
    picks: &[Named],
    absorbers: &[Named],
    beyond: Option<Named>,
    widen: bool,
) -> Result<Option<Executable>, EngineError> {
    let list = list_of(picks, absorbers, &[])?;
    let beyond = beyond
        .map(|b| list_of(picks, absorbers, &[b]))
        .transpose()?;
    on.executable(&list, req.fixed, widen, beyond.as_ref())
}

/// Absorbers (OLO_INDEXING 6): finer-q orders after the stopping order, in descending q and price order within a q,
/// within `max_bps` of its price, each kept only when it lowers the residual.
fn absorb(
    on: &On<'_, '_>,
    req: &TakeRequest,
    picks: &[Named],
    rest: &[BookOrder],
    beyond: Option<Named>,
) -> Result<Vec<Named>, EngineError> {
    let Some(policy) = req.absorbers else {
        return Ok(Vec::new());
    };
    let read: Vec<BookOrder> = rest
        .iter()
        .take(policy.max_candidates.max(1))
        .copied()
        .collect();
    let stop = picks
        .iter()
        .find(|p| p.partial)
        .map(|p| p.order)
        .or_else(|| read.first().copied());
    let Some(stop) = stop else {
        return Ok(Vec::new());
    };
    let mut kept: Vec<Named> = Vec::new();
    let mut residual = residual_of(&exe_of(on, req, picks, &kept, beyond, false)?);
    if residual.is_zero() {
        return Ok(kept);
    }
    let bound = bps_bound(price_num(stop.order.tick)?, on.buy, policy.max_bps)?;
    let mut cands: Vec<(usize, BookOrder)> = Vec::new();
    for (i, c) in read.iter().enumerate() {
        if c.key == stop.key || c.order.q >= stop.order.q {
            continue;
        }
        let t = num::mul(&price_num(c.order.tick)?, &BigUint::from(BPS))?;
        if if on.buy { t <= bound } else { t >= bound } {
            cands.push((i, *c));
        }
    }
    cands.sort_by(|(i, a), (j, b)| b.order.q.cmp(&a.order.q).then(i.cmp(j)));
    for (_, c) in cands {
        if residual.is_zero() || kept.len() >= policy.max_orders {
            break;
        }
        let mut trial = kept.clone();
        trial.push(named(c, false));
        let r = residual_of(&exe_of(on, req, picks, &trial, beyond, false)?);
        if r < residual {
            kept = trial;
            residual = r;
        }
    }
    Ok(kept)
}

fn worse(buy: bool, a: Tick, b: Tick) -> bool {
    if buy { a > b } else { a < b }
}

/// Bps in a whole.
const BPS: u32 = 10_000;

/// A price × 10^43 moved `max_bps` past for the taker (up for a buy, down for a sell), × 10,000.
fn bps_bound(p: BigUint, buy: bool, max_bps: u32) -> Result<BigUint, EngineError> {
    let factor = if buy {
        BPS.saturating_add(max_bps)
    } else {
        BPS.saturating_sub(max_bps)
    };
    Ok(num::mul(&p, &BigUint::from(factor))?)
}

/// The backups' bound past the worst fill: `max_bps` of its price, or `min_ticks` maker ticks past it when wider.
fn backup_bound(
    p: &BackupPolicy,
    buy: bool,
    worst: Tick,
    spacing: u32,
) -> Result<BigUint, EngineError> {
    let by_bps = bps_bound(price_num(worst)?, buy, p.max_bps)?;
    let steps = p.min_ticks.saturating_mul(spacing);
    // Ticks are below 2^26: a step of at most 2^32 is clamped to the grid.
    let tick_bound = if buy {
        worst.0.saturating_add(steps).min(MAX_TICK.0)
    } else {
        worst.0.saturating_sub(steps)
    };
    let by_ticks = num::mul(&price_num(Tick(tick_bound))?, &BigUint::from(BPS))?;
    Ok(match (p.min_ticks, buy) {
        (0, _) => by_bps,
        (_, true) => by_ticks.max(by_bps),
        (_, false) => by_ticks.min(by_bps),
    })
}

/// Backups (OLO_INDEXING 6): orders after the quote's in price order, within the bound past the worst fill, until
/// the cover is covered, each maker counted up to its share.
fn backups(
    req: &TakeRequest,
    picks: &[Named],
    rest: &[BookOrder],
    spacing: u32,
) -> Result<Vec<Named>, EngineError> {
    let p = req.backups;
    let buy = req.fixed.buy();
    let Some(first) = picks.first() else {
        return Ok(Vec::new());
    };
    // The cover is a multiple of the base the picks take.
    let mut quoted = BigUint::default();
    for n in picks {
        quoted = num::add(&quoted, &big(n.taken))?;
    }
    let need = num::ceil_div(
        &num::mul(&quoted, &BigUint::from(p.cover.0))?,
        &BigUint::from(p.cover.1.max(1)),
    )?;
    let share = num::div(
        &num::mul(&need, &BigUint::from(p.maker_share.0))?,
        &BigUint::from(p.maker_share.1.max(1)),
    )?;
    let cap = share.max(num::one());
    let worst = picks
        .iter()
        .map(|n| n.order.order.tick)
        .fold(
            first.order.order.tick,
            |w, t| if worse(buy, t, w) { t } else { w },
        );
    let bound = backup_bound(&p, buy, worst, spacing)?;
    let floor = num::mul(&big(p.min_notional), &price_den())?;
    let mut used: BTreeMap<Address, BigUint> = BTreeMap::new();
    let mut covered = BigUint::default();
    // The partly taken order's base the take does not quote counts first, toward its maker's share.
    for n in picks.iter().filter(|n| n.partial) {
        let left = num::sub_or_zero(&big(n.order.open_base()?), &big(n.taken));
        let had = used.get(&n.order.maker()).cloned().unwrap_or_default();
        let add = left.min(num::sub_or_zero(&cap, &had));
        covered = num::add(&covered, &add)?;
        used.insert(n.order.maker(), num::add(&had, &add)?);
    }
    let mut out = Vec::new();
    for c in rest {
        if out.len() >= p.max_orders || covered >= need {
            break;
        }
        let t = num::mul(&price_num(c.order.tick)?, &BigUint::from(BPS))?;
        if if buy { t > bound } else { t < bound } {
            break;
        }
        let maker = c.maker();
        let had = used.get(&maker).cloned().unwrap_or_default();
        let open = big(c.open_base()?);
        if had >= cap || num::mul(&price_num(c.order.tick)?, &open)? < floor {
            continue;
        }
        let add = open.min(num::sub_or_zero(&cap, &had));
        covered = num::add(&covered, &add)?;
        used.insert(maker, num::add(&had, &add)?);
        out.push(named(*c, false));
    }
    Ok(out)
}

/// The take sent: its list, the executable at it (widened), its refusals, and its worst amounts.
fn assemble(
    on: &On<'_, '_>,
    req: &TakeRequest,
    version: VersionNo,
    picks: &[Named],
    absorbers: &[Named],
    backups: &[Named],
    next: Option<Named>,
) -> Result<TakeQuote, EngineError> {
    let list = list_of(picks, absorbers, backups)?;
    let beyond = match next {
        Some(n) if !backups.iter().any(|b| b.order.key == n.order.key) => {
            Some(list_of(picks, absorbers, &[backups, &[n]].concat())?)
        }
        Some(_) | None => None,
    };
    let exe = on
        .executable(&list, req.fixed, true, beyond.as_ref())?
        .ok_or(EngineError::NothingExecutable)?;
    let quote_mode = req.fixed.quote_mode();
    let outcome = if req.fok {
        exe.take.clone()?
    } else {
        on.walk(&list, exe.amount, quote_mode)?
    };
    if req.fixed.exact_out() && !exe.complete && !req.rests {
        return Err(EngineError::Incomplete);
    }
    if req.fok && exe.max_left > MAX_LEFT {
        return Err(EngineError::MaxLeftTooLarge);
    }
    // OLO_INDEXING 6: a buy whose exact quote Q has Q × 10^39 ≥ 2^235 can be reverted by a reprice to decade 4.
    if req.fixed.buy()
        && num::mul(&big(outcome.quote), &num::pow10(39))? >= BigUint::from(2u8).pow(235)
    {
        return Err(EngineError::AmountOverflowRisk);
    }
    let max_left = if req.fok { exe.max_left } else { U256::ZERO };
    let params = TakeParams {
        buy_base: on.buy,
        amount: exe.amount,
        mode: if quote_mode { mode::QUOTE } else { 0 } | if req.fok { mode::FOK } else { 0 },
        max_left,
        router: 0,
        tag: on.tag,
    };
    let bound = picks
        .iter()
        .chain(absorbers)
        .chain(backups)
        .map(|n| Tick(n.entry_tick))
        .reduce(|a, b| if worse(on.buy, b, a) { b } else { a })
        .unwrap_or(if on.buy { MAX_TICK } else { Tick(0) });
    let (worst_quote_amount, worst_base_amount) = worst_of(
        on.buy,
        quote_mode,
        exe.amount,
        if req.fok { max_left } else { exe.amount },
        bound,
        on.tag.fee_ppm,
    )?;
    Ok(TakeQuote {
        version,
        k: on.k,
        params,
        list,
        outcome,
        residual: exe.residual,
        complete: exe.complete,
        worst_quote_amount,
        worst_base_amount,
    })
}

/// The worst amounts a take of `amount` with FOK's `max_left` can do on a list
/// whose worst entry bound is `bound`, the derived bounds TRANSACTIONS 2 calls enforced by the ticks.
pub fn worst_of(
    buy: bool,
    quote_mode: bool,
    amount: U256,
    max_left: U256,
    bound: Tick,
    fee_ppm: u32,
) -> Result<(U256, U256), EngineError> {
    let bound = if buy {
        bound.min(MAX_TICK)
    } else {
        bound
            .max(crate::protocol::grid::MIN_MAKER_TICK)
            .min(MAX_TICK)
    };
    let p = price_num(bound)?;
    let ppm = BigUint::from(1_000_000u64);
    let fee = BigUint::from(fee_ppm);
    let den = price_den();
    // The least a FOK take does: 0 when maxLeft covers all of it.
    let least = big(amount.saturating_sub(max_left));
    Ok(match (quote_mode, buy) {
        (false, true) => {
            let q_num = num::mul(&big(amount), &p)?;
            let quote = num::ceil_div(&q_num, &den)?;
            let fee_amount = num::ceil_div(&num::mul(&q_num, &fee)?, &num::mul(&den, &ppm)?)?;
            (
                num::to_u256(&num::add(&quote, &fee_amount)?)?,
                num::to_u256(&least)?,
            )
        }
        (false, false) => {
            let n0 = num::div(&num::mul(&least, &p)?, &den)?;
            let fee_amount = num::ceil_div(&num::mul(&num::add(&n0, &num::one())?, &fee)?, &ppm)?;
            (num::to_u256(&num::sub_or_zero(&n0, &fee_amount))?, amount)
        }
        (true, true) => {
            let paid = big(amount
                // The least a FOK quote buy pays, less its two roundings: 0 when maxLeft covers all of it.
                .saturating_sub(max_left)
                .saturating_sub(U256::from(2u8)));
            let top = num::mul(&num::mul(&paid, &ppm)?, &den)?;
            (
                amount,
                num::to_u256(&num::div(&top, &num::mul(&num::add(&ppm, &fee)?, &p)?)?)?,
            )
        }
        (true, false) => {
            let rest = num::sub_or_zero(&ppm, &fee).max(num::one());
            let top = num::mul(&num::mul(&big(amount), &ppm)?, &den)?;
            (
                num::to_u256(&least)?,
                num::to_u256(&num::div(&top, &num::mul(&rest, &p)?)?)?,
            )
        }
    })
}

#[cfg(test)]
mod tests;
