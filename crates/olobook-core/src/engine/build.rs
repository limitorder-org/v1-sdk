//! The build rules (TRANSACTIONS 1-4; BACKEND_API 3.1-3.6): an intent and the bounds the user confirmed become one main
//! call, its value, the approval it needs, what the chain enforces of it and what the build only estimates. The entry
//! is the one TRANSACTIONS 2's table allows for the intent's row (router `swap` for a wallet-funded take, the book's or
//! the clone's entry otherwise), its settle flags those of the funding, and a hard constraint is met only by a bound
//! the chain enforces: otherwise `unenforceable`, naming it. v1 builds and signs no permit entry and no `swapRoute`
//! (TRANSACTIONS 3; 4, "No permits in v1"). An account's deposit and withdrawal are `account`'s (TRANSACTIONS 2,
//! "Deposits and withdrawals").

use alloy_primitives::{Address, U256};
use std::collections::BTreeSet;

use crate::engine::error::EngineError;
use crate::engine::ladder::LadderRequest;
use crate::engine::overlay::Overlay;
use crate::engine::quote::{Fixed, TakeQuote, TakeRequest, quote};
use crate::engine::walk::TakeOutcome;
use crate::protocol::calls::{BookCall, BrokerCall, Call, RouterCall, Swap};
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

/// A build that cannot be made.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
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
    /// A take build without its confirmed bounds: a preview only (TRANSACTIONS 1).
    #[error("a preview: {bound} was not confirmed")]
    Preview {
        /// The bound missing.
        bound: &'static str,
    },
    /// A request that needs two main transactions (-1100: one build is one order).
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
    BuildError::Preview { bound }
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

/// The build of an intent under the bounds the user confirmed.
pub fn build(
    view: &Overlay<'_>,
    intent: &Intent,
    bounds: &ConfirmedBounds,
    ctx: &BuildContext,
) -> Result<Build, BuildError> {
    let row = intent.row()?;
    let router_row = matches!(row, Row::RouterSwap { .. });
    if bounds.deadline.is_some() && !router_row {
        return Err(unenforceable("deadline"));
    }
    match (row, intent.action) {
        (Row::RouterSwap { exact, fok }, Action::Order { side, amount, .. }) => {
            router_take(view, intent, bounds, ctx, (exact, fok, side, amount))
        }
        (Row::BookTake { exact, fok }, Action::Order { side, amount, .. }) => {
            book_take(view, intent, bounds, ctx, (exact, fok, side, amount))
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
        ) => amend(view, intent, bounds, ctx, (order, new_tick, new_quantity)),
        (Row::Settle, Action::Cancel { order }) => settle(view, intent, ctx, order, false),
        (Row::Settle, Action::Claim { order }) => settle(view, intent, ctx, order, true),
        (Row::Ladder, Action::Ladder { slot, orders, .. }) => ladder(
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

fn fixed_of(side: Side, amount: Amount) -> Fixed {
    match (side, amount) {
        (Side::Buy, Amount::Quantity(x)) => Fixed::BaseOut(x),
        (Side::Buy, Amount::QuoteOrderQty(q)) => Fixed::QuoteIn(q),
        (Side::Sell, Amount::Quantity(x)) => Fixed::BaseIn(x),
        (Side::Sell, Amount::QuoteOrderQty(x)) => Fixed::QuoteOut(x),
    }
}

/// The take a request is sent as, on the confirmed version and limit, the request maker's own orders left out
/// (TRANSACTIONS 3, "Own orders"), its rounding held to the confirmed bound (BACKEND_API 3.5's table).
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
    let q = quote(view, &req)?;
    check_rounding(&q, fixed, fok, bounds)?;
    Ok(q)
}

/// BACKEND_API 3.5: exact out `X ≤ A ≤ X + maxExtraOut` and `maxLeft ≤ A − X`; a quote buy `A ≤ Q` and with FOK `A −
/// maxLeft ≥ Q − maxUnspent`; a base sell `A ≤ X`, `X − A ≤ maxUnsold` and with FOK `maxLeft = 0`.
fn check_rounding(
    q: &TakeQuote,
    fixed: Fixed,
    fok: bool,
    bounds: &ConfirmedBounds,
) -> Result<(), BuildError> {
    let (a, left) = (q.params.amount, q.params.max_left);
    let ok = match fixed {
        Fixed::BaseOut(x) | Fixed::QuoteOut(x) => {
            let extra = bounds.max_extra_out.ok_or(preview("maxExtraOut"))?;
            // Each subtraction is after the comparison that orders its operands, or a clamp at 0 the check reads as such.
            a >= x && a.saturating_sub(x) <= extra && (!fok || left <= a.saturating_sub(x))
        }
        Fixed::QuoteIn(q_in) => {
            let unspent = bounds.max_unspent.ok_or(preview("maxUnspent"))?;
            // A clamp at 0: an unspent bound above Q asks nothing of A.
            a <= q_in && (!fok || a.saturating_sub(left) >= q_in.saturating_sub(unspent))
        }
        Fixed::BaseIn(x) => {
            let unsold = bounds.max_unsold.ok_or(preview("maxUnsold"))?;
            // a ≤ x is checked first: x − a does not saturate.
            a <= x && x.saturating_sub(a) <= unsold && (!fok || left.is_zero())
        }
    };
    if ok {
        Ok(())
    } else {
        Err(unenforceable("rounding"))
    }
}

/// A take's input and output tokens.
fn take_tokens(
    view: &Overlay<'_>,
    market: MarketId,
    buy: bool,
) -> Result<(TokenId, TokenId), BuildError> {
    let (base, quote) = tokens(view, market)?;
    Ok(if buy { (quote, base) } else { (base, quote) })
}

/// The worst entry tick of a quote's list.
fn worst_tick(q: &TakeQuote, buy: bool) -> Option<Tick> {
    use crate::protocol::take_list::ListItem;
    q.list
        .items()
        .flat_map(|item| match item {
            ListItem::Pool(e) => vec![e.tick],
            ListItem::Batch(g) => g.ticks,
        })
        .map(Tick)
        .reduce(|a, b| {
            if (buy && b > a) || (!buy && b < a) {
                b
            } else {
                a
            }
        })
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
) -> Result<Build, BuildError> {
    let (exact, fok, side, amount) = shape;
    let max_in = bounds.max_in.ok_or(preview("maxIn"))?;
    let min_out = bounds.min_out.ok_or(preview("minOut"))?;
    let fixed = fixed_of(side, amount);
    let q = take_quote(view, intent, bounds, fixed, fok)?;
    let buy = fixed.buy();
    let (token_in, token_out) = take_tokens(view, intent.market, buy)?;
    if ctx.fee_on_transfer.contains(&token_out) && !min_out.is_zero() {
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
    if amount_in > max_in {
        return Err(unenforceable("maxIn"));
    }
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
    let value = if intent.native_in {
        amount_in
    } else {
        U256::ZERO
    };
    let needs: Vec<Need> = (!intent.native_in)
        .then_some(Need {
            token: token_in,
            spender: ctx.router,
            amount: amount_in,
        })
        .into_iter()
        .collect();
    Ok(Build {
        main: Call::Router(RouterCall::Swap(swap)),
        to: ctx.router,
        value,
        needs,
        enforced: Enforced {
            limit_tick: worst_tick(&q, buy),
            max_in: Some(amount_in),
            min_out: Some(amount_out),
            deadline: bounds.deadline,
        },
        estimated: Estimated {
            take: Some(q.outcome),
            expected: None,
        },
    })
}

/// The book's `take` (or the clone's): settle bits by funding; the input bounded by the amount in its unit or the
/// ticks, the output by FOK in its unit or the ticks.
fn book_take(
    view: &Overlay<'_>,
    intent: &Intent,
    bounds: &ConfirmedBounds,
    ctx: &BuildContext,
    shape: TakeShape,
) -> Result<Build, BuildError> {
    let (_, fok, side, amount) = shape;
    let fixed = fixed_of(side, amount);
    let q = take_quote(view, intent, bounds, fixed, fok)?;
    let buy = fixed.buy();
    let params = TakeParams {
        mode: q.params.mode | take_settle(intent),
        ..q.params
    };
    let op = MarketOp::Take {
        k: q.k,
        list: q.list.clone(),
        p: params,
    };
    let (main, to) = match intent.via {
        Some(clone) => (
            Call::Broker(BrokerCall::Op {
                op,
                settlement: None,
            }),
            clone,
        ),
        None => (Call::Book(BookCall::Op(op)), ctx.book),
    };
    let (token_in, _) = take_tokens(view, intent.market, buy)?;
    let max_in = if buy {
        if fixed.quote_mode() {
            q.params.amount
        } else {
            q.worst_quote_amount
        }
    } else if fixed.quote_mode() {
        q.worst_base_amount
    } else {
        q.params.amount
    };
    let min_out = if buy {
        q.worst_base_amount
    } else {
        q.worst_quote_amount
    };
    let needs: Vec<Need> = (intent.funding == Funding::BookThenWallet)
        .then_some(Need {
            token: token_in,
            spender: to,
            amount: max_in,
        })
        .into_iter()
        .collect();
    Ok(Build {
        main,
        to,
        value: U256::ZERO,
        needs,
        enforced: Enforced {
            limit_tick: worst_tick(&q, buy),
            max_in: Some(max_in),
            min_out: Some(min_out),
            deadline: None,
        },
        estimated: Estimated {
            take: Some(q.outcome),
            expected: None,
        },
    })
}

mod account;
mod maker;
use maker::{amend, ladder, limit_order, settle};

#[cfg(test)]
mod tests;
