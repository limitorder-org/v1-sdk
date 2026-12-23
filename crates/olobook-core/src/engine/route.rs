//! Route search for thick SDKs (OLO_ROUTER "Routes", "How an SDK builds a swap"; BACKEND_API 3.3: the backend builds
//! no route in v1): an exact input over a pair's members (each market of the two tokens and each version with orders,
//! a proprietary market only when asked), as one take, a split over up to three members, or two hops through an
//! intermediate token, each replayed through the router (`router`) and ranked by what it delivers exactly. A plan of
//! more takes must deliver at least `min_gain_bps` more than the best plan of fewer (a configuration field, 5 by
//! default). A split allocates the input over the members' orders best net
//! price first, as one merged book, in exact rationals; its last hop takes what is left of amountIn (OLO_ROUTER,
//! "Routes", the split shape). Exact outputs are quoted as one take (`quote`), not searched here.

use alloy_primitives::{Address, U256};
use num_bigint::BigUint;
use std::collections::BTreeSet;

use crate::engine::book::{SideFilter, side};
use crate::engine::error::EngineError;
use crate::engine::num::{self, big, price_num};
use crate::engine::overlay::Overlay;
use crate::engine::quote::{TakeQuote, TakeRequest, quote_version};
use crate::engine::router::{RouterContext, SwapOutcome, replay};
use crate::protocol::calls::{RouterCall, Swap};
use crate::protocol::ids::{MarketId, TokenId, VersionNo};
use crate::protocol::intent::Fixed;
use crate::protocol::params::{Tag, TakeParams, hop};
use crate::protocol::router_words::{Amounts, Dest, Hop};

/// A route request: an exact input of one token for another.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RouteRequest {
    /// The input token.
    pub token_in: TokenId,
    /// The output token.
    pub token_out: TokenId,
    /// The exact input.
    pub amount_in: U256,
    /// Makers whose orders are left out, by the address each order's word holds, never its attribution: the taker's own
    /// (TRANSACTIONS 3, "Own orders": the request's maker; the wallet's clones are other makers).
    pub exclude: BTreeSet<Address>,
    /// Proprietary markets are members too.
    pub include_proprietary: bool,
    /// The tokens a two-hop route may pass through (an allowlist: listings are permissionless).
    pub intermediates: Vec<TokenId>,
    /// At most this many members a split uses (1 to 3).
    pub max_split: usize,
    /// How much more a plan of more takes must deliver, bps.
    pub min_gain_bps: u32,
    /// The deadline written in `dest`.
    pub deadline: u64,
}

/// A route: its router call (amountOut the expected delivery) and its replay.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoutePlan {
    /// `swap` for one take, else `swapRoute`.
    pub call: RouterCall,
    /// The replay on the view.
    pub outcome: SwapOutcome,
    /// The takes.
    pub takes: usize,
}

/// A member of a pair: a market's version, and whether the input is its quote (a buy).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Member {
    market: MarketId,
    version: VersionNo,
    buy: bool,
}

/// The members trading `token_in` for `token_out`.
fn members(
    view: &Overlay<'_>,
    token_in: TokenId,
    token_out: TokenId,
    include_proprietary: bool,
) -> Vec<Member> {
    let mut out = Vec::new();
    for (id, m) in view.state().book().markets() {
        if m.proprietary && !include_proprietary {
            continue;
        }
        let buy = match (m.base_id, m.quote_id) {
            (b, q) if b == token_out && q == token_in => true,
            (b, q) if b == token_in && q == token_out => false,
            _ => continue,
        };
        let filter = SideFilter {
            version: None,
            resting: true,
            crossing: false,
        };
        let versions: BTreeSet<VersionNo> = side(view, *id, !buy, filter)
            .iter()
            .map(|o| o.version)
            .collect();
        out.extend(versions.into_iter().map(|version| Member {
            market: *id,
            version,
            buy,
        }));
    }
    out
}

fn take_of(
    view: &Overlay<'_>,
    m: Member,
    amount: U256,
    exclude: &BTreeSet<Address>,
) -> Result<TakeQuote, EngineError> {
    let fixed = if m.buy {
        Fixed::QuoteIn(amount)
    } else {
        Fixed::BaseIn(amount)
    };
    let mut req = TakeRequest::new(m.market, fixed, None);
    req.exclude = exclude.clone();
    req.fok = false;
    quote_version(view, &req, m.version)
}

fn c_of(view: &Overlay<'_>, m: Member) -> Result<U256, EngineError> {
    view.config_word((m.market, m.version))
        .ok_or(EngineError::UnknownVersion(m.market, m.version))
}

/// A hop of a take quote: its C, its take word without the tag, the router bits.
fn hop_of(
    view: &Overlay<'_>,
    m: Member,
    q: &TakeQuote,
    router: u8,
    auto: bool,
) -> Result<Hop, EngineError> {
    let mut take = TakeParams {
        router,
        tag: Tag::default(),
        ..q.params
    };
    if auto {
        take.amount = U256::ZERO;
    }
    Ok(Hop {
        c: c_of(view, m)?,
        take,
        keep: U256::ZERO,
        list: q.list.clone(),
        flips: Vec::new(),
    })
}

fn evaluate(
    view: &Overlay<'_>,
    call: RouterCall,
    ctx: &RouterContext,
    takes: usize,
) -> Option<RoutePlan> {
    let outcome = replay(&mut view.clone(), &call, ctx).ok()?;
    let call = with_out(call, outcome.received);
    Some(RoutePlan {
        call,
        outcome,
        takes,
    })
}

fn with_out(call: RouterCall, out: U256) -> RouterCall {
    match call {
        RouterCall::Swap(mut s) => {
            s.amounts.amount_out = out;
            RouterCall::Swap(s)
        }
        RouterCall::SwapRoute {
            mut amounts,
            dest,
            hops,
        } => {
            amounts.amount_out = out;
            RouterCall::SwapRoute {
                amounts,
                dest,
                hops,
            }
        }
        other @ (RouterCall::SwapWithPermit(..) | RouterCall::SwapRouteWithPermit { .. }) => other,
    }
}

/// The plans of a request, best first: what each delivers, a plan of more takes kept ahead of a plan of fewer only
/// when it delivers `min_gain_bps` more.
pub fn search(
    view: &Overlay<'_>,
    req: &RouteRequest,
    ctx: &RouterContext,
) -> Result<Vec<RoutePlan>, EngineError> {
    let dest = Dest {
        recipient: Address::ZERO,
        deadline: req.deadline,
        unwrap: false,
    };
    let amounts = Amounts {
        amount_in: req.amount_in,
        amount_out: U256::ZERO,
    };
    let pair = members(view, req.token_in, req.token_out, req.include_proprietary);
    let mut plans: Vec<RoutePlan> = Vec::new();
    for m in &pair {
        let Ok(q) = take_of(view, *m, req.amount_in, &req.exclude) else {
            continue;
        };
        let swap = Swap {
            c: c_of(view, *m)?,
            take: TakeParams {
                tag: Tag::default(),
                ..q.params
            },
            amounts,
            dest,
            list: q.list,
        };
        plans.extend(evaluate(view, RouterCall::Swap(swap), ctx, 1));
    }
    if req.max_split > 1 && pair.len() > 1 {
        plans.extend(split(view, req, &pair, amounts, dest, ctx)?);
    }
    for x in &req.intermediates {
        plans.extend(two_hops(view, req, *x, amounts, dest, ctx)?);
    }
    Ok(rank(plans, req.min_gain_bps))
}

/// Ranked by delivery, a plan of more takes ahead of a better-delivering plan of fewer only past the gain threshold.
fn rank(mut plans: Vec<RoutePlan>, min_gain_bps: u32) -> Vec<RoutePlan> {
    plans.sort_by(|a, b| {
        b.outcome
            .received
            .cmp(&a.outcome.received)
            .then(a.takes.cmp(&b.takes))
    });
    let Some(fewest) = plans.iter().map(|p| p.takes).min() else {
        return plans;
    };
    let simple = plans
        .iter()
        .find(|p| p.takes == fewest)
        .map(|p| p.outcome.received)
        .unwrap_or_default();
    let scaled = |v: U256, by: u32| num::mul(&big(v), &BigUint::from(by)).unwrap_or_default();
    // A bps factor: at most 10,000 + 2^32.
    let bar = scaled(simple, 10_000u32.saturating_add(min_gain_bps));
    let (mut ahead, mut behind): (Vec<RoutePlan>, Vec<RoutePlan>) = plans
        .into_iter()
        .partition(|p| p.takes == fewest || scaled(p.outcome.received, 10_000) >= bar);
    ahead.append(&mut behind);
    ahead
}

/// A split: the input allocated over the members' orders best net price first, each member a hop, the last auto.
fn split(
    view: &Overlay<'_>,
    req: &RouteRequest,
    pair: &[Member],
    amounts: Amounts,
    dest: Dest,
    ctx: &RouterContext,
) -> Result<Vec<RoutePlan>, EngineError> {
    let shares = allocate(view, req, pair)?;
    let used: Vec<(Member, U256)> = shares
        .into_iter()
        .filter(|(_, a)| !a.is_zero())
        .take(req.max_split)
        .collect();
    if used.len() < 2 {
        return Ok(Vec::new());
    }
    let both = hop::FROM_PAYER | hop::TO_RECIPIENT;
    let mut hops = Vec::new();
    // used.len() ≥ 2 here.
    let last = used.len().saturating_sub(1);
    for (i, (m, amount)) in used.iter().enumerate() {
        let Ok(q) = take_of(view, *m, *amount, &req.exclude) else {
            return Ok(Vec::new());
        };
        hops.push(hop_of(view, *m, &q, both, i == last)?);
    }
    let takes = hops.len();
    Ok(evaluate(
        view,
        RouterCall::SwapRoute {
            amounts,
            dest,
            hops,
        },
        ctx,
        takes,
    )
    .into_iter()
    .collect())
}

/// Each member's share of the input: the merged book of the members' resting orders, best net price first (a buy's
/// cost `P × (1 + f)` per base wei the lowest, a sell's proceeds `P × (1 − f)` the highest), filled until the input is
/// spent.
fn allocate(
    view: &Overlay<'_>,
    req: &RouteRequest,
    pair: &[Member],
) -> Result<Vec<(Member, U256)>, EngineError> {
    let mut levels: Vec<(BigUint, usize, BigUint)> = Vec::new();
    for (i, m) in pair.iter().enumerate() {
        let fee = view
            .state()
            .book()
            .version((m.market, m.version))
            .map_or(0, |v| v.fee_ppm);
        let factor = if m.buy {
            // feePpm ≤ 1,000,000: no saturation either way.
            1_000_000u64.saturating_add(u64::from(fee))
        } else {
            1_000_000u64.saturating_sub(u64::from(fee))
        };
        let filter = SideFilter {
            version: Some(m.version),
            resting: true,
            crossing: false,
        };
        for o in side(view, m.market, !m.buy, filter)
            .iter()
            .filter(|o| !req.exclude.contains(&o.maker()))
        {
            let net = num::mul(&price_num(o.order.tick)?, &BigUint::from(factor))?;
            let base = big(o.open_base()?);
            // What the order takes of the input: a buy's quote, its base × net / (10^43 × 10^6); a sell's base.
            let input = if m.buy {
                num::ceil_div(
                    &num::mul(&base, &net)?,
                    &num::mul(&num::price_den(), &BigUint::from(1_000_000u32))?,
                )?
            } else {
                base
            };
            levels.push((net, i, input));
        }
    }
    let buy = pair.first().is_some_and(|m| m.buy);
    levels.sort_by(|a, b| if buy { a.0.cmp(&b.0) } else { b.0.cmp(&a.0) });
    let mut left = big(req.amount_in);
    let mut shares: Vec<BigUint> = vec![BigUint::default(); pair.len()];
    for (_, i, input) in &levels {
        if left == BigUint::default() {
            break;
        }
        let part = input.clone().min(left.clone());
        left = num::sub_or_zero(&left, &part);
        if let Some(s) = shares.get_mut(*i) {
            *s = num::add(s, &part)?;
        }
    }
    let mut out: Vec<(Member, U256)> = Vec::new();
    for (m, s) in pair.iter().zip(shares) {
        out.push((*m, num::to_u256(&s)?));
    }
    out.sort_by_key(|a| std::cmp::Reverse(a.1));
    Ok(out)
}

/// Two hops through `x`: the best member A → X for the input, then X → B for its output, auto (OLO_ROUTER "Routes":
/// [A -> X, FROM_PAYER, keep], [X -> B, TO_RECIPIENT, auto]; the keep 0, so leftovers go back to the sender).
fn two_hops(
    view: &Overlay<'_>,
    req: &RouteRequest,
    x: TokenId,
    amounts: Amounts,
    dest: Dest,
    ctx: &RouterContext,
) -> Result<Vec<RoutePlan>, EngineError> {
    if x == req.token_in || x == req.token_out {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for first in members(view, req.token_in, x, req.include_proprietary) {
        let Ok(q1) = take_of(view, first, req.amount_in, &req.exclude) else {
            continue;
        };
        let mid = if first.buy {
            q1.outcome.base
        } else {
            q1.outcome.quote_amount
        };
        let mut after = view.clone();
        if crate::engine::walk::take(&mut after, q1.k, &q1.params, &q1.list).is_err() {
            continue;
        }
        for second in members(&after, x, req.token_out, req.include_proprietary) {
            let Ok(q2) = take_of(&after, second, mid, &req.exclude) else {
                continue;
            };
            let hops = vec![
                hop_of(view, first, &q1, hop::FROM_PAYER, false)?,
                hop_of(view, second, &q2, hop::TO_RECIPIENT, true)?,
            ];
            out.extend(evaluate(
                view,
                RouterCall::SwapRoute {
                    amounts,
                    dest,
                    hops,
                },
                ctx,
                2,
            ));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
