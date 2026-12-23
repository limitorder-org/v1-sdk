//! The swap build's plan (BACKEND_API 3.7; TRANSACTIONS 3, "Swaps"): one token of a pair sold for the other, all of
//! `amountIn`, for a caller that names no market and confirms no bounds. The best take is chosen among those of every
//! market of the two tokens that is not proprietary, or of the one named ("Picking orders", "Better", `engine::quote`),
//! one a version, and of more than 16 versions among the 16 that a simple take of `amountIn` ranks first (`weighed`).
//! When the best take runs out of orders before `amountIn` is spent, the swap is refused with an amount that a swap
//! would not be refused for (`depth`), even where another market would spend all of `amountIn`, since that market gives
//! no more for it. The slippage becomes an absolute `limitTick` and `minOut` once, here. The take is of the router's
//! auto amount, 0, so that a caller may write another `amountIn` over the call's: its orders are named best price
//! first, then backups by price up to the limit, and [`SwapPlan::max_amount_in`] is what fills them all.

use alloy_primitives::{Address, U256};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

use crate::engine::build::router::{call_of, is_weth, planned, recipient, weth_address};
use crate::engine::build::{Build, BuildContext, BuildError, Enforced, Need, past};
use crate::engine::error::EngineError;
use crate::engine::estimate::EstimatedTake;
use crate::engine::gas::GasPrice;
use crate::engine::jit;
use crate::engine::overlay::Overlay;
use crate::engine::quote::{
    BackupPolicy, MAX_AMOUNT, MAX_FLIPS, TakeQuote, TakeRequest, at_least, firsts, limit_of,
    quote_in_turn, quote_version, resent, versions,
};
use crate::engine::router::{RouterContext, RouterRefusal, replay};
use crate::protocol::calls::RouterCall;
use crate::protocol::ids::{MarketId, Tick, TokenId, VersionNo};
use crate::protocol::intent::{Fixed, Illegal, Side};
use crate::protocol::router_words::{Amounts, Dest};

/// The most slippage a swap build takes, all of the output (TRANSACTIONS 1, "Slippage"): with a least output of 0 the
/// chain holds nothing of what the caller receives, which is then the caller's to check.
pub const MAX_SLIPPAGE_BPS: u32 = 10_000;

/// The most amounts tried for one that a swap refused for want of orders can swap.
const HINTS: usize = 4;

/// The most takes a swap weighs, one a version of a market (TRANSACTIONS 3, "Swaps", "At most 16 takes"): each is a
/// whole pick ("The work"), and a pair has as many markets as are listed for it.
const WEIGHED: usize = 16;

/// A swap's backups (TRANSACTIONS 3, "Swaps", "The list"): by price until they cover the base it fills once more, at
/// most 16, as far as the swap's limit.
const BACKUPS: BackupPolicy = BackupPolicy {
    cover: (1, 1),
    counts_partial: false,
    max_orders: 16,
    max_bps: None,
    maker_share: (1, 1),
    min_notional: U256::ZERO,
    min_ticks: 0,
};

/// A swap to plan (BACKEND_API 3.7, the body). Native ETH is the router's WETH with its flag set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SwapRequest {
    /// Who pays the input and sends the call.
    pub from: Address,
    /// The token sold.
    pub token_in: TokenId,
    /// The token bought.
    pub token_out: TokenId,
    /// What to sell, wei: above 0 and below 2^112.
    pub amount_in: U256,
    /// The one market to take, or every one of the two tokens but the proprietary ones.
    pub market: Option<MarketId>,
    /// How far below the output the least output may be, bps: at most [`MAX_SLIPPAGE_BPS`].
    pub slippage_bps: u32,
    /// Who receives the output: `from` when none is named.
    pub recipient: Option<Address>,
    /// The most flips the take may carry, at most [`MAX_FLIPS`]: that many when none is named.
    pub max_flips: Option<u8>,
    /// The input is native ETH, the call's value.
    pub native_in: bool,
    /// The output is delivered as native ETH.
    pub native_out: bool,
    /// Unix seconds after which the call must not run.
    pub deadline: Option<u64>,
}

/// A planned swap.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SwapPlan {
    /// The call, its need and value, what the chain enforces of it (its `limit_tick` the one the slippage gives) and
    /// its take on the view, always one (`estimated`).
    pub build: Build,
    /// The market taken.
    pub market: MarketId,
    /// Its version taken.
    pub version: VersionNo,
    /// The side of the market's base: a sale when it is the token sold.
    pub side: Side,
    /// What the take gives on the view, after its fee.
    pub amount_out: U256,
    /// What it leaves of `amount_in` on the view: dust, less than one more unit of an order on offer.
    pub unspent: U256,
    /// The most input the call fills on the view, every order it names whole; at least `amount_in`.
    pub max_amount_in: U256,
    /// Where the call's amounts are in its calldata ([`RouterCall::amounts_offset`]).
    pub amounts_offset: usize,
}

/// A version of a market of the two tokens, as the swap takes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Member {
    market: MarketId,
    version: VersionNo,
    /// The input is its quote: a buy.
    buy: bool,
    /// What a unit of gas costs in its quote.
    gas: Option<GasPrice>,
}

/// A member's take of the whole amount.
#[derive(Clone)]
struct Candidate {
    member: Member,
    take: TakeQuote,
}

impl Candidate {
    /// What ranks it net of gas, where its market's gas is priced.
    fn net(&self) -> (&TakeQuote, MarketId, Option<GasPrice>) {
        (&self.take, self.member.market, self.member.gas)
    }

    /// What ranks it before gas.
    fn before_gas(&self) -> (&TakeQuote, MarketId, Option<GasPrice>) {
        (&self.take, self.member.market, None)
    }
}

fn illegal(parameter: &'static str) -> BuildError {
    BuildError::Illegal(Illegal { parameter })
}

/// The plan of `req` at the view (BACKEND_API 3.7). `ctx.gas` prices the gas its takes count.
pub fn plan(
    view: &Overlay<'_>,
    req: &SwapRequest,
    ctx: &BuildContext,
) -> Result<SwapPlan, BuildError> {
    check(view, req, ctx)?;
    let recipient = recipient(view, ctx, req.from, req.recipient)?;
    let members = members(view, req, ctx)?;
    let best = best_take(view, req, &members)?;
    if !best.take.complete {
        let max_amount_in = depth(view, req, &members, &best.take);
        return Err(EngineError::InsufficientDepth { max_amount_in }.into());
    }
    let member = best.member;
    let within = take_request(req, member);
    let limit = limit_of(view, &within, &best.take, req.slippage_bps)?;
    let auto = TakeRequest {
        limit_tick: Some(limit),
        backups: BACKUPS,
        auto: true,
        ..within
    };
    let take = resent(view, &auto, &best.take)?;
    let (paid, amount_out) = take.amounts();
    let amounts = Amounts {
        amount_in: req.amount_in,
        amount_out: at_least(amount_out, req.slippage_bps)?,
    };
    let dest = Dest {
        recipient,
        deadline: req.deadline.unwrap_or(u64::MAX),
        unwrap: req.native_out,
    };
    let call = call_of(view, member.market, &take, amounts, dest)?;
    let estimated = take.estimated(view, member.market, true)?;
    Ok(SwapPlan {
        market: member.market,
        version: take.version,
        side: if member.buy { Side::Buy } else { Side::Sell },
        amount_out,
        // The router refuses a take that pays more than amountIn, and the walk never does.
        unspent: req.amount_in.saturating_sub(paid),
        max_amount_in: most_in(view, &call, req, ctx)?.max(req.amount_in),
        amounts_offset: call.amounts_offset(),
        build: built(req, ctx, limit, call, estimated),
    })
}

/// What a request must be before any market is read (BACKEND_API 3.7, the fields and the refusals).
fn check(view: &Overlay<'_>, req: &SwapRequest, ctx: &BuildContext) -> Result<(), BuildError> {
    if req.amount_in.is_zero() || req.amount_in > MAX_AMOUNT {
        return Err(illegal("amountIn"));
    }
    if req.slippage_bps > MAX_SLIPPAGE_BPS {
        return Err(illegal("slippageBps"));
    }
    if req.max_flips.is_some_and(|most| most > MAX_FLIPS) {
        return Err(illegal("maxFlips"));
    }
    if req.native_in && !is_weth(ctx, req.token_in) {
        return Err(illegal("tokenIn"));
    }
    // One token for itself, or native ETH for WETH: a wrap is no trade.
    if req.token_in == req.token_out || (req.native_out && !is_weth(ctx, req.token_out)) {
        return Err(illegal("tokenOut"));
    }
    if past(view, req.deadline) {
        return Err(illegal("deadline"));
    }
    if ctx.fee_on_transfer.contains(&req.token_out) {
        return Err(BuildError::Unenforceable {
            constraint: "minOut",
        });
    }
    Ok(())
}

/// The versions a request may take, those with an order for it ([`on_offer`]): of the market it names, or of every one
/// of its two tokens that is not proprietary.
fn members(
    view: &Overlay<'_>,
    req: &SwapRequest,
    ctx: &BuildContext,
) -> Result<Vec<Member>, BuildError> {
    let book = view.state().book();
    let of_the_pair = book.markets().filter_map(|(id, market)| {
        let buy = match (market.base_id, market.quote_id) {
            (base, quote) if (quote, base) == (req.token_in, req.token_out) => true,
            (base, quote) if (base, quote) == (req.token_in, req.token_out) => false,
            _ => return None,
        };
        let member = Member {
            market: *id,
            version: market.current_version,
            buy,
            gas: ctx.gas.in_token(market.quote_id),
        };
        Some((member, market.proprietary))
    });
    if let Some(named) = req.market {
        let mut found = of_the_pair.filter(|(member, _)| member.market == named);
        return match found.next() {
            Some((member, _)) => Ok(on_offer(view, req, vec![member])),
            None => Err(illegal("marketId")),
        };
    }
    let members: Vec<Member> = of_the_pair
        .filter(|(_, proprietary)| !proprietary)
        .map(|(member, _)| member)
        .collect();
    if members.is_empty() {
        return Err(EngineError::NoMarket.into());
    }
    Ok(on_offer(view, req, members))
}

/// The versions of `markets`, each given at its current one, that have an order for the swap, by market, the higher
/// first: one that rests or, in the current version, one that a flip would bring (TRANSACTIONS 3, "Flips").
fn on_offer(view: &Overlay<'_>, req: &SwapRequest, markets: Vec<Member>) -> Vec<Member> {
    let (mut members, mut bare) = (Vec::new(), BTreeMap::new());
    for current in markets {
        let mut resting = take_request(req, current);
        let flips = std::mem::take(&mut resting.max_flips);
        let resting = versions(view, &resting);
        if flips > 0 && !resting.contains(&current.version) {
            bare.insert(current.market, current);
        }
        let of = |version| Member { version, ..current };
        members.extend(resting.into_iter().map(of));
    }
    // A buy consumes asks.
    let consumes_bids = |market| bare.get(&market).map(|current: &Member| !current.buy);
    let brought = jit::brought_to(view, consumes_bids, &BTreeSet::from([req.from]));
    members.extend(brought.iter().filter_map(|market| bare.get(market)));
    members.sort_by_key(|member| (member.market, Reverse(member.version)));
    members
}

/// The take of a member for the whole input, as `GET quote` asks for it for `from`.
fn take_request(req: &SwapRequest, member: Member) -> TakeRequest {
    let fixed = if member.buy {
        Fixed::QuoteIn(req.amount_in)
    } else {
        Fixed::BaseIn(req.amount_in)
    };
    let mut take = TakeRequest::new(member.market, fixed, None);
    take.exclude.insert(req.from);
    take.gas = member.gas;
    take.max_flips = req.max_flips.unwrap_or(MAX_FLIPS);
    take
}

/// The best take of the input ("Better", between markets; TRANSACTIONS 3, "Swaps", "The market"), one that runs out of
/// orders before it is spent included, of the versions weighed.
fn best_take(
    view: &Overlay<'_>,
    req: &SwapRequest,
    members: &[Member],
) -> Result<Candidate, BuildError> {
    let weighed = weighed(view, req, members)?;
    let (takes, refusal) = takes(req, &weighed, |whole, version| {
        quote_version(view, whole, version)
    });
    let best = best_of(&takes, 1)?.pop().cloned();
    best.ok_or_else(|| {
        // An amount below a unit of every order is no want of depth.
        let refusal = if refusal == EngineError::NothingExecutable {
            EngineError::InsufficientDepth {
                max_amount_in: Some(U256::ZERO),
            }
        } else {
            refusal
        };
        refusal.into()
    })
}

/// The versions whose takes of the input are weighed (TRANSACTIONS 3, "Swaps", "At most 16 takes"): all of them, or of
/// more than [`WEIGHED`] the first by their simple takes, compared as the takes themselves are. The versions whose
/// simple take fills nothing come after the others, by market, the higher version first.
fn weighed(
    view: &Overlay<'_>,
    req: &SwapRequest,
    members: &[Member],
) -> Result<Vec<Member>, EngineError> {
    if members.len() <= WEIGHED {
        return Ok(members.to_vec());
    }
    let (simple, _) = takes(req, members, |whole, version| {
        quote_in_turn(view, whole, version)
    });
    let first: Vec<Member> = best_of(&simple, WEIGHED)?
        .iter()
        .map(|take| take.member)
        .collect();
    let others = members.iter().filter(|member| !first.contains(member));
    Ok(first.iter().chain(others).copied().take(WEIGHED).collect())
}

/// The take that `quote` makes of each member for the whole input, and the first refusal that says more than that one
/// has nothing on offer.
fn takes(
    req: &SwapRequest,
    members: &[Member],
    quote: impl Fn(&TakeRequest, VersionNo) -> Result<TakeQuote, EngineError>,
) -> (Vec<Candidate>, EngineError) {
    let mut takes = Vec::new();
    let mut refusal = EngineError::NothingExecutable;
    for member in members {
        let member = *member;
        match quote(&take_request(req, member), member.version) {
            Ok(take) => takes.push(Candidate { member, take }),
            Err(e) if refusal == EngineError::NothingExecutable => refusal = e,
            Err(_) => {}
        }
    }
    (takes, refusal)
}

/// The first `most` of `takes` ("Better", between markets; TRANSACTIONS 3, "Swaps", "The market"): those of the markets
/// whose gas is priced are compared net of it, the others before it, and the best that is left of each before it.
fn best_of(takes: &[Candidate], most: usize) -> Result<Vec<&Candidate>, EngineError> {
    let (priced, unpriced) = takes.iter().partition(|c| c.member.gas.is_some());
    let mut net = firsts(priced, most, |c: &&Candidate| c.net())?.into_iter();
    let mut gross = firsts(unpriced, most, |c: &&Candidate| c.net())?.into_iter();
    let mut heads: Vec<&Candidate> = net.next().into_iter().chain(gross.next()).collect();
    let mut first = Vec::new();
    while first.len() < most {
        let mut bests = firsts(heads, 2, |c| c.before_gas())?.into_iter();
        let Some(best) = bests.next() else {
            break;
        };
        let next = if best.member.gas.is_some() {
            net.next()
        } else {
            gross.next()
        };
        heads = bests.chain(next).collect();
        first.push(best);
    }
    Ok(first)
}

/// What a swap refused for want of orders can swap: what its best take, `short`, spends, or what the best take of that
/// does when it runs out in its turn, and so on, each less than the one before: of a little less, one that passes over
/// an order for its gas, or carries other flips, can be the best, and another 16 be weighed. So a swap of exactly that
/// is not refused for depth; none when the amounts tried are all refused.
fn depth(
    view: &Overlay<'_>,
    req: &SwapRequest,
    members: &[Member],
    short: &TakeQuote,
) -> Option<U256> {
    let (mut amount_in, _) = short.amounts();
    for _ in 0..HINTS {
        match best_take(view, &SwapRequest { amount_in, ..*req }, members) {
            Ok(best) if best.take.complete => return Some(amount_in),
            Ok(best) => (amount_in, _) = best.take.amounts(),
            Err(_) => return None,
        }
    }
    None
}

/// The most input the call spends on the view, whatever its `amountIn`: what the router charges for the largest auto
/// amount, which fills every order its list names.
fn most_in(
    view: &Overlay<'_>,
    call: &RouterCall,
    req: &SwapRequest,
    ctx: &BuildContext,
) -> Result<U256, BuildError> {
    let call = call.clone().with_amounts(Amounts {
        amount_in: MAX_AMOUNT,
        amount_out: U256::ZERO,
    });
    let router = RouterContext {
        router: ctx.router,
        book: ctx.book,
        weth: ctx.weth,
        weth_address: weth_address(view, ctx),
        sender: req.from,
        value: U256::ZERO,
        now: view.state().book().cursor().time,
    };
    match replay(&mut view.clone(), &call, &router) {
        Ok(filled) => Ok(filled.charged),
        Err(RouterRefusal::Take { refusal, .. }) => Err(EngineError::Refused(refusal).into()),
        // The router's own checks pass on every call planned: its recipient, its tokens and its deadline were checked,
        // and it asks for no output.
        Err(_) => Err(EngineError::NothingExecutable.into()),
    }
}

/// The build of a planned call: the router's need of the whole input, unless it is native ETH, and the bounds the plan
/// set.
fn built(
    req: &SwapRequest,
    ctx: &BuildContext,
    limit: Tick,
    call: RouterCall,
    estimated: EstimatedTake,
) -> Build {
    let need = Need {
        token: req.token_in,
        spender: ctx.router,
        amount: req.amount_in,
    };
    let amounts = call.amounts();
    let planned = planned(ctx, call, estimated, req.native_in.then_some(req.amount_in));
    Build {
        main: planned.main,
        to: planned.to,
        value: planned.value,
        needs: if req.native_in {
            Vec::new()
        } else {
            vec![need]
        },
        enforced: Enforced {
            limit_tick: Some(limit),
            max_in: Some(amounts.amount_in),
            min_out: Some(amounts.amount_out),
            deadline: req.deadline,
        },
        estimated: planned.estimated,
        crosses: None,
        expected_order: None,
        expected_pair: None,
    }
}

#[cfg(test)]
mod tests;
