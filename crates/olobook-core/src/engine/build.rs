//! The build rules (TRANSACTIONS 1-4; BACKEND_API 3.1-3.6): an intent and the bounds the user confirmed become one main
//! call, its value, the approval it needs, what the chain enforces of it and what the build only estimates. The entry
//! is the one TRANSACTIONS 2's table allows for the intent's row (router `swap` for a wallet-funded take, the book's or
//! the clone's entry otherwise), its settle flags those of the funding, and a hard constraint is met only by a bound
//! the chain enforces: every bound the user confirmed is held, as TRANSACTIONS 1's table says the request reads it, to
//! what the call built enforces (`protocol::enforce`, the same the checks before signing run on the calldata),
//! otherwise `unenforceable`, naming it, or a preview without a bound the request requires; the approvals are what the
//! call can spend of each token it pulls from the wallet. v1 builds and signs no permit entry and no `swapRoute`
//! (TRANSACTIONS 3; 4, "No permits in v1"). An account's deposit and withdrawal are `account`'s (TRANSACTIONS 2,
//! "Deposits and withdrawals").

use alloy_primitives::{Address, U256};
use std::collections::BTreeSet;

use crate::engine::error::EngineError;
use crate::engine::ladder::LadderRequest;
use crate::engine::overlay::Overlay;
use crate::engine::quote::{Fixed, TakeQuote, TakeRequest, quote};
use crate::engine::walk::TakeOutcome;
use crate::protocol::calls::{Call, RouterCall, Swap};
use crate::protocol::enforce::{self, Held, Mismatch, Spend, Underived};
use crate::protocol::ids::{MarketId, Pos, Tick, TokenId, VersionNo};
use crate::protocol::intent::{
    Action, Amount, ConfirmedBounds, Exact, Funding, Illegal, Intent, Row, Side,
};
use crate::protocol::market_op::MarketOp;
use crate::protocol::params::{Tag, TakeParams, mode};
use crate::protocol::router_words::{Amounts, Dest};

/// The SDK's configuration a build reads: the contracts, WETH, the tokens flagged for a fee on transfer, the seed of
/// the position draws.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuildContext {
    /// The book.
    pub book: Address,
    /// The router.
    pub router: Address,
    /// WETH's registry id, when the router has one.
    pub weth: Option<TokenId>,
    /// Output tokens known to take a fee on transfer (TRANSACTIONS 2).
    pub fee_on_transfer: BTreeSet<TokenId>,
    /// The seed of position draws (OLO_INDEXING 6; the core has no randomness).
    pub seed: u64,
}

/// A build that cannot be made. New refusals may come in a minor version: a caller's match keeps an arm for others.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum BuildError {
    /// A request no row allows (-1100).
    #[error(transparent)]
    Illegal(#[from] Illegal),
    /// A hard constraint no allowed entry enforces (-1013).
    #[error("unenforceable: {constraint}")]
    Unenforceable {
        /// The constraint.
        constraint: &'static str,
    },
    /// A build without a bound its request requires: a preview only (TRANSACTIONS 1; BACKEND_API 3.6, `missing`).
    #[error("a preview: {missing:?} not confirmed")]
    Preview {
        /// Every bound missing, in TRANSACTIONS 1's order (`limitTick`, `maxIn`, `minOut`, the rounding bound, then
        /// `version`), or a ladder's `mask`.
        missing: Vec<&'static str>,
    },
    /// A request that needs two main transactions (-1100: one build is one order): a ladder that changes some sub-orders
    /// and drops others, the drops cancelled first, or one of a slot that rests in an older version, its sub-orders
    /// there cancelled first, each by its own cancel (TRANSACTIONS 3, "Ladders").
    #[error("two transactions")]
    TwoTransactions,
    /// Nothing to cancel, amend or claim (-2011).
    #[error("nothing to do")]
    NothingToDo,
    /// The engine's refusal.
    #[error(transparent)]
    Engine(#[from] EngineError),
}

/// What the chain enforces of a build, decoded from its calldata (TRANSACTIONS 1, 2).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Enforced {
    /// The worst tick a take's entries name, or the tick an order rests at.
    pub limit_tick: Option<Tick>,
    /// The most of the input token spent: amountIn, the amount in the input's unit, the ticks' bound, an escrow.
    pub max_in: Option<U256>,
    /// The least of the output token received: amountOut, FOK in the output's unit, or the ticks' bound.
    pub min_out: Option<U256>,
    /// The router's deadline.
    pub deadline: Option<u64>,
}

/// What a build read at its view and the chain may have left by inclusion.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Estimated {
    /// The take's fills and amounts on the view.
    pub take: Option<TakeOutcome>,
    /// The order's version and position where a place lands (not a promise, BACKEND_API 3.6).
    pub expected: Option<(VersionNo, Pos)>,
}

/// The approval a build needs: `approve(spender, amount)` on the token (TRANSACTIONS 4). The allowance is the SDK's to
/// read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Need {
    /// The token paid.
    pub token: TokenId,
    /// The spender: the book, the router or the clone.
    pub spender: Address,
    /// The allowance the entry needs.
    pub amount: U256,
}

/// A build: the main call, where it goes, its value, its need, and what is enforced and estimated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Build {
    /// The call.
    pub main: Call,
    /// Its target: the book, the router or the clone.
    pub to: Address,
    /// Its value: 0, or a native swap's amountIn.
    pub value: U256,
    /// The approvals it needs, one per token it pulls from a wallet (a ladder of both sides pulls two).
    pub needs: Vec<Need>,
    /// What the chain enforces.
    pub enforced: Enforced,
    /// What the build estimates.
    pub estimated: Estimated,
}

fn unenforceable(constraint: &'static str) -> BuildError {
    BuildError::Unenforceable { constraint }
}

fn preview(bound: &'static str) -> BuildError {
    BuildError::Preview {
        missing: vec![bound],
    }
}

/// The market's tokens: (base, quote).
fn tokens(view: &Overlay<'_>, market: MarketId) -> Result<(TokenId, TokenId), BuildError> {
    let m = view
        .state()
        .book()
        .market(market)
        .ok_or(EngineError::UnknownMarket(market))?;
    Ok((m.base_id, m.quote_id))
}

/// A bound the build does not meet: a preview without one the request requires, else `unenforceable`, naming it.
fn mismatch(m: Mismatch) -> BuildError {
    match m {
        Mismatch::Missing(missing) => BuildError::Preview { missing },
        Mismatch::Unenforceable(constraint) | Mismatch::Exceeded(constraint) => {
            unenforceable(constraint)
        }
    }
}

/// What an entry's plan builds: the main call, its target and value, its estimate, and for an amend of a pool order the
/// order's side, which its params do not carry.
struct Planned {
    main: Call,
    to: Address,
    value: U256,
    estimated: Estimated,
    order_side: Option<bool>,
}

impl Planned {
    fn of(main: Call, to: Address, estimated: Estimated) -> Self {
        Self {
            main,
            to,
            value: U256::ZERO,
            estimated,
            order_side: None,
        }
    }
}

/// The build of an intent under the bounds the user confirmed: the entry its row allows, planned at the view; then what
/// the chain enforces of the call built, against every bound the user confirmed as the request reads it
/// (`protocol::enforce`: missing, a preview; unread, past what the call enforces, or not bounded by it,
/// `unenforceable`), and the approvals of what it pulls from the wallet.
pub fn build(
    view: &Overlay<'_>,
    intent: &Intent,
    bounds: &ConfirmedBounds,
    ctx: &BuildContext,
) -> Result<Build, BuildError> {
    let row = intent.row()?;
    let reads = enforce::reads(intent)?;
    // A bound the request does not read is refused, and one it requires missed, before the request is planned.
    enforce::given(&reads, bounds).map_err(mismatch)?;
    // A deadline at or before the view's block time: the router would revert it (`Expired`).
    if bounds
        .deadline
        .is_some_and(|d| d <= view.state().book().cursor().time)
    {
        return Err(BuildError::Illegal(Illegal {
            parameter: "deadline",
        }));
    }
    let planned = plan(view, intent, bounds, ctx, row)?;
    let held = enforce::enforced(&planned.main, planned.order_side).map_err(|e| match e {
        Underived::Arithmetic(e) => BuildError::Engine(EngineError::Arithmetic(e)),
        // The plans build only the entries TRANSACTIONS 2 allows, and give an amend's side.
        Underived::Form(_) | Underived::Side => BuildError::Illegal(Illegal { parameter: "type" }),
    })?;
    enforce::compare(&reads, bounds, &held).map_err(mismatch)?;
    let needs = needs(view, intent, planned.to, held.spend)?;
    Ok(Build {
        main: planned.main,
        to: planned.to,
        value: planned.value,
        needs,
        enforced: enforced_of(row, &held),
        estimated: planned.estimated,
    })
}

/// The entry an intent's row allows, planned at the view.
fn plan(
    view: &Overlay<'_>,
    intent: &Intent,
    bounds: &ConfirmedBounds,
    ctx: &BuildContext,
    row: Row,
) -> Result<Planned, BuildError> {
    match (row, intent.action) {
        (Row::RouterSwap { exact, fok }, Action::Order { side, amount, .. }) => {
            router_take(view, intent, bounds, ctx, (exact, fok, side, amount))
        }
        (Row::BookTake { fok, .. }, Action::Order { side, amount, .. }) => {
            book_take(view, intent, bounds, ctx, (fok, side, amount))
        }
        (Row::LimitGtc | Row::LimitMaker, Action::Order { side, amount, .. }) => limit_order(
            view,
            intent,
            bounds,
            ctx,
            row == Row::LimitMaker,
            (side, amount),
        ),
        (
            Row::Amend,
            Action::Amend {
                order,
                new_tick,
                new_quantity,
            },
        ) => amend(view, intent, ctx, (order, new_tick, new_quantity)),
        (Row::Settle, Action::Cancel { order }) => settle(view, intent, ctx, order, false),
        (Row::Settle, Action::Claim { order }) => settle(view, intent, ctx, order, true),
        (Row::Ladder, Action::Ladder { slot, orders, mask }) => ladder(
            view,
            intent,
            ctx,
            LadderRequest {
                market: intent.market,
                maker: maker_of(intent),
                slot,
                orders,
                flags: place_flags(intent),
            },
            mask,
        ),
        (Row::Deposit, Action::Deposit { token, amount }) => {
            account::deposit(view, intent, ctx, (token, amount))
        }
        (Row::Withdraw, Action::Withdraw { token, amount }) => {
            account::withdraw(view, intent, ctx, (token, amount))
        }
        _ => Err(BuildError::Illegal(Illegal { parameter: "type" })),
    }
}

/// The approvals a build needs (TRANSACTIONS 4): for each token the main pulls from the wallet, all it can spend of
/// it, to the main's target; none when it does not pull.
fn needs(
    view: &Overlay<'_>,
    intent: &Intent,
    spender: Address,
    spend: Spend,
) -> Result<Vec<Need>, BuildError> {
    if !enforce::pulls(intent) {
        return Ok(Vec::new());
    }
    let each = match spend {
        Spend::Market { base, quote } => {
            let (base_id, quote_id) = tokens(view, intent.market)?;
            vec![(base_id, base), (quote_id, quote)]
        }
        Spend::Token { token, amount } => vec![(account::token_id(view, token)?, amount)],
    };
    Ok(each
        .into_iter()
        .filter(|(_, amount)| !amount.is_zero())
        .map(|(token, amount)| Need {
            token,
            spender,
            amount,
        })
        .collect())
}

/// What a build answers as enforced (BACKEND_API 3.6, `enforced`): the worst tick a take's entries name or the tick an
/// order rests at, the most of the input token spent, the least of the output received and the router's deadline,
/// each null where the call has none; a ladder's all null, which no one `maxIn` holds (TRANSACTIONS 2).
fn enforced_of(row: Row, held: &Held) -> Enforced {
    if row == Row::Ladder {
        return Enforced::default();
    }
    Enforced {
        limit_tick: held.limit.map(|(tick, _)| tick),
        max_in: held.spend.one(),
        min_out: held.min_out,
        // A router swap without a confirmed deadline names the last second (`router_take`): none.
        deadline: held.deadline.filter(|d| *d != u64::MAX),
    }
}

/// The maker or taker of the book: the clone when the user trades through one.
fn maker_of(intent: &Intent) -> Address {
    intent.via.unwrap_or(intent.from)
}

/// The settle flags of a maker entry (OLO_INDEXING 3): wallet → WALLET, book_only → none, book_then_wallet → AUTO; a
/// clone's AUTO at most (TRANSACTIONS 2, the clone adds CALLBACK).
fn place_flags(intent: &Intent) -> u8 {
    match intent.funding {
        Funding::Wallet => 0x02,
        Funding::BookOnly => 0,
        Funding::BookThenWallet => 0x04,
    }
}

/// The mode settle bits of a take (OLO_INDEXING 3): wallet → WALLET 0x01, book_only → none, book_then_wallet → AUTO.
fn take_settle(intent: &Intent) -> u8 {
    match intent.funding {
        Funding::Wallet => mode::WALLET,
        Funding::BookOnly => 0,
        Funding::BookThenWallet => mode::AUTO,
    }
}

/// The take a request is sent as, on the confirmed version and limit, the request maker's own orders left out
/// (TRANSACTIONS 3, "Own orders"); its rounding is held to the confirmed bound with the rest (`build`).
fn take_quote(
    view: &Overlay<'_>,
    intent: &Intent,
    bounds: &ConfirmedBounds,
    fixed: Fixed,
    fok: bool,
) -> Result<TakeQuote, BuildError> {
    let limit_tick = bounds.limit_tick.ok_or(preview("limitTick"))?;
    let version = bounds.version.ok_or(preview("version"))?;
    let mut req = TakeRequest::new(intent.market, fixed, Some(limit_tick));
    req.version = Some(version);
    req.fok = fok;
    // TRANSACTIONS 3, "Own orders": the request's maker alone, the wallet or the clone it goes via.
    req.exclude.insert(maker_of(intent));
    Ok(quote(view, &req)?)
}

/// A take's output token.
fn output_token(view: &Overlay<'_>, market: MarketId, buy: bool) -> Result<TokenId, BuildError> {
    let (base, quote) = tokens(view, market)?;
    Ok(if buy { base } else { quote })
}

type TakeShape = (Exact, bool, Side, Amount);

/// Router `swap` (TRANSACTIONS 2, the first row): amountIn ≤ maxIn and amountOut ≥ minOut enforced, the deadline in
/// `dest`; native ETH in by value, out by UNWRAP_OUT; a hard minOut on a fee-on-transfer output refused.
fn router_take(
    view: &Overlay<'_>,
    intent: &Intent,
    bounds: &ConfirmedBounds,
    ctx: &BuildContext,
    shape: TakeShape,
) -> Result<Planned, BuildError> {
    let (exact, fok, side, amount) = shape;
    let max_in = bounds.max_in.ok_or(preview("maxIn"))?;
    let min_out = bounds.min_out.ok_or(preview("minOut"))?;
    let fixed = Fixed::of(side, amount);
    let q = take_quote(view, intent, bounds, fixed, fok)?;
    let buy = fixed.buy();
    let token_out = output_token(view, intent.market, buy)?;
    let token_in = output_token(view, intent.market, !buy)?;
    if enforce::fee_on_transfer_refuses(token_out, min_out, &ctx.fee_on_transfer) {
        return Err(unenforceable("minOut"));
    }
    if (intent.native_in && Some(token_in) != ctx.weth)
        || (intent.unwrap_out && Some(token_out) != ctx.weth)
    {
        return Err(BuildError::Illegal(Illegal {
            parameter: "native",
        }));
    }
    let amount_in = match exact {
        Exact::In => q.params.amount,
        Exact::Out => max_in,
    };
    let amount_out = match fixed {
        Fixed::BaseOut(x) | Fixed::QuoteOut(x) => x.max(min_out),
        Fixed::BaseIn(_) | Fixed::QuoteIn(_) => min_out,
    };
    let c = view
        .config_word((intent.market, q.version))
        .ok_or(EngineError::UnknownVersion(intent.market, q.version))?;
    let swap = Swap {
        c,
        take: TakeParams {
            tag: Tag::default(),
            ..q.params
        },
        amounts: Amounts {
            amount_in,
            amount_out,
        },
        dest: Dest {
            recipient: Address::ZERO,
            deadline: bounds.deadline.unwrap_or(u64::MAX),
            unwrap: intent.unwrap_out,
        },
        list: q.list.clone(),
    };
    Ok(Planned {
        value: if intent.native_in {
            amount_in
        } else {
            U256::ZERO
        },
        ..Planned::of(
            Call::Router(RouterCall::Swap(swap)),
            ctx.router,
            Estimated {
                take: Some(q.outcome),
                expected: None,
            },
        )
    })
}

/// The book's `take` (or the clone's): settle bits by funding; what it enforces, the input bounded by the amount in its
/// unit or the ticks and the output by FOK in its unit or the ticks, `build` derives from the call.
fn book_take(
    view: &Overlay<'_>,
    intent: &Intent,
    bounds: &ConfirmedBounds,
    ctx: &BuildContext,
    shape: (bool, Side, Amount),
) -> Result<Planned, BuildError> {
    let (fok, side, amount) = shape;
    let q = take_quote(view, intent, bounds, Fixed::of(side, amount), fok)?;
    let params = TakeParams {
        mode: q.params.mode | take_settle(intent),
        ..q.params
    };
    let op = MarketOp::Take {
        k: q.k,
        list: q.list.clone(),
        p: params,
    };
    let (main, to) = maker_call(intent, ctx, op)?;
    Ok(Planned::of(
        main,
        to,
        Estimated {
            take: Some(q.outcome),
            expected: None,
        },
    ))
}

mod account;
mod maker;
use maker::{amend, ladder, limit_order, maker_call, settle};

#[cfg(test)]
mod tests;
