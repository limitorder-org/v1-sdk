//! The build rules (TRANSACTIONS 1-4; BACKEND_API 3.1-3.6): an intent and the bounds the user confirmed become one main
//! call, its value, the approval it needs, what the chain enforces of it and what the build only estimates: the take
//! (`engine::estimate`), whether a limit order crosses, and the order a place would make. The entry is the one
//! TRANSACTIONS 2's table allows for the intent's row (router `swap` for a wallet-funded take, or `swapRoute` of one
//! hop when it carries flips; the book's or the clone's entry otherwise), its settle flags those of the funding, and a
//! hard constraint is met only by a bound the chain enforces: every bound the user confirmed is held, as TRANSACTIONS
//! 1's table says the request reads it, to what the call built enforces (`protocol::enforce`, the same the checks
//! before signing run on the calldata), otherwise `unenforceable`, naming it, and a build without a bound the request
//! requires is refused, naming every one it lacks; a take picked with gas counted that misses one gives way to the take
//! by price alone, so that only the best prices can fail it (TRANSACTIONS 3, "When gas moves"); the approvals are what
//! the call can spend of each token it pulls from the wallet. v1 builds and signs no permit entry and no other
//! `swapRoute` (TRANSACTIONS 3; 4, "No permits in v1"). An account's deposit and withdrawal are `account`'s
//! (TRANSACTIONS 2, "Deposits and withdrawals").

use alloy_primitives::{Address, U256};
use std::collections::BTreeSet;

use crate::engine::error::EngineError;
use crate::engine::estimate::EstimatedTake;
use crate::engine::gas::GasPrices;
use crate::engine::ladder::LadderRequest;
use crate::engine::overlay::Overlay;
use crate::engine::quote::{MAX_FLIPS, TakeQuote, TakeRequest, quote_by_price, quote_version};
use crate::protocol::calls::Call;
use crate::protocol::enforce::{self, Held, Mismatch, Reads, Spend, Underived};
use crate::protocol::ids::{MarketId, Tick, TokenId};
use crate::protocol::intent::{
    Action, ConfirmedBounds, Fixed, Funding, Illegal, Intent, OrderRef, Row,
};
use crate::protocol::market_op::MarketOp;
use crate::protocol::params::{TakeParams, mode};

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
    /// What gas costs on the chain now, which every IOC and FOK take counts; none, by default, when it is not known
    /// (TRANSACTIONS 3, "Picking orders").
    pub gas: GasPrices,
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
    /// A build without a bound its request requires (TRANSACTIONS 1; BACKEND_API 3.6, "A bound left out": -1100,
    /// `details.missing`).
    #[error("{missing:?} not confirmed")]
    MissingBounds {
        /// Every bound missing, in TRANSACTIONS 1's order (`limitTick`, `maxIn`, `minOut`, the rounding bound, then
        /// `version`), or a ladder's `mask`.
        missing: Vec<&'static str>,
    },
    /// A request that needs two main transactions (-1100: one build is one order): a ladder that changes some
    /// sub-orders and drops others, the drops cancelled first, or one of a slot that rests in an older version, its
    /// sub-orders there cancelled first, each by its own cancel (TRANSACTIONS 3, "Ladders").
    #[error("two transactions")]
    TwoTransactions,
    /// Nothing to cancel, amend or claim (-2011).
    #[error("nothing to do")]
    NothingToDo,
    /// An amend of a Flip to Make leg that its strategy would not make (-1100; TRANSACTIONS 3, "Amending a leg").
    #[error(transparent)]
    Leg(#[from] LegRefusal),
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

/// A build: the main call, where it goes, its value, its need, what is enforced, and what the build read at its view,
/// which the chain may have left by inclusion (BACKEND_API 3.6, `estimated`, `crosses`, `expectedOrder`,
/// `expectedPair`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Build {
    /// The call.
    pub main: Call,
    /// Its target: the book, the router, the clone, or the clone's FlipStrategy for an amend of a Flip to Make leg.
    pub to: Address,
    /// Its value: 0, or a native swap's amountIn.
    pub value: U256,
    /// The approvals it needs, one per token it pulls from a wallet (a ladder of both sides pulls two).
    pub needs: Vec<Need>,
    /// What the chain enforces.
    pub enforced: Enforced,
    /// The take on the view, after the flips it carries: for a crossing LIMIT GTC its take alone, not its rest; none
    /// for a build that takes nothing.
    pub estimated: Option<EstimatedTake>,
    /// Whether a LIMIT GTC or a LIMIT_MAKER crosses at the view (TRANSACTIONS 3, "Crossing"), so false for every
    /// LIMIT_MAKER built; none for any other build.
    pub crosses: Option<bool>,
    /// The order a place would make at the view, in the market's current version at the position picked (not a
    /// promise); none for any other build.
    pub expected_order: Option<OrderRef>,
    /// The pair of an amended Flip to Make leg as the call would leave it at the view (not a promise); none for any
    /// other build.
    pub expected_pair: Option<ExpectedPair>,
}

fn unenforceable(constraint: &'static str) -> BuildError {
    BuildError::Unenforceable { constraint }
}

fn missing(bound: &'static str) -> BuildError {
    BuildError::MissingBounds {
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

/// A bound the build does not meet: one the request requires and lacks, else `unenforceable`, naming it.
fn mismatch(m: Mismatch) -> BuildError {
    match m {
        Mismatch::Missing(missing) => BuildError::MissingBounds { missing },
        Mismatch::Unenforceable(constraint) | Mismatch::Exceeded(constraint) => {
            unenforceable(constraint)
        }
    }
}

/// What an entry's plan builds: the main call, its target and value, who pulls what it pays from the wallet, what it
/// reads at the view (as [`Build`] has it), and for an amend of a pool order the order's side, which its params do not
/// carry.
pub(crate) struct Planned {
    pub(crate) main: Call,
    pub(crate) to: Address,
    pub(crate) value: U256,
    spender: Address,
    pub(crate) estimated: Option<EstimatedTake>,
    crosses: Option<bool>,
    expected_order: Option<OrderRef>,
    expected_pair: Option<ExpectedPair>,
    order_side: Option<bool>,
}

impl Planned {
    fn of(main: Call, to: Address) -> Self {
        Self {
            main,
            to,
            value: U256::ZERO,
            spender: to,
            estimated: None,
            crosses: None,
            expected_order: None,
            expected_pair: None,
            order_side: None,
        }
    }

    /// The call of a take, `estimated` on the view.
    fn taking(main: Call, to: Address, estimated: EstimatedTake) -> Self {
        Self {
            estimated: Some(estimated),
            ..Self::of(main, to)
        }
    }
}

/// The build of an intent under the bounds the user confirmed: the entry its row allows, planned at the view; then what
/// the chain enforces of the call built, against every bound the user confirmed as the request reads it
/// (`protocol::enforce`: missing; unread, past what the call enforces, or not bounded by it, `unenforceable`), and the
/// approvals of what it pulls from the wallet.
pub fn build(
    view: &Overlay<'_>,
    intent: &Intent,
    bounds: &ConfirmedBounds,
    ctx: &BuildContext,
) -> Result<Build, BuildError> {
    let row = intent.row()?;
    let reads = enforce::reads(intent, bounds)?;
    // A bound the request does not read is refused, and one it requires missed, before the request is planned.
    enforce::given(&reads, bounds).map_err(mismatch)?;
    // The checks before signing hold a call to the number the user named, not that number to the limit.
    if intent.max_flips.is_some_and(|most| most > MAX_FLIPS) {
        return Err(BuildError::Illegal(Illegal {
            parameter: "maxFlips",
        }));
    }
    if past(view, bounds.deadline) {
        return Err(BuildError::Illegal(Illegal {
            parameter: "deadline",
        }));
    }
    let made = |picking| made(view, intent, bounds, ctx, (row, &reads), picking);
    match made(Picking::Best) {
        // The best prices alone can fail a bound: a take that misses one for the gas it saves gives way to them.
        Err(BuildError::Unenforceable { .. } | BuildError::Engine(_))
            if matches!(row, Row::RouterSwap { .. } | Row::BookTake { .. }) =>
        {
            made(Picking::ByPrice)
        }
        built => built,
    }
}

/// Whether a deadline is at or before the view's block time: the router would revert the call (`Expired`).
pub(crate) fn past(view: &Overlay<'_>, deadline: Option<u64>) -> bool {
    deadline.is_some_and(|d| d <= view.state().book().cursor().time)
}

/// How a take's orders are picked (TRANSACTIONS 3, "Picking orders").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Picking {
    /// The better of the take with gas counted and the one by price alone.
    Best,
    /// By price alone.
    ByPrice,
}

/// The build of an intent whose bounds are given, a take's orders picked as `picking` says.
fn made(
    view: &Overlay<'_>,
    intent: &Intent,
    bounds: &ConfirmedBounds,
    ctx: &BuildContext,
    (row, reads): (Row, &Reads),
    picking: Picking,
) -> Result<Build, BuildError> {
    let planned = plan(view, intent, bounds, ctx, row, picking)?;
    let held = enforce::enforced(&planned.main, planned.order_side).map_err(|e| match e {
        Underived::Arithmetic(e) => BuildError::Engine(EngineError::Arithmetic(e)),
        // The plans build only the entries TRANSACTIONS 2 allows, and give an amend's side.
        Underived::Form(_) | Underived::Side => BuildError::Illegal(Illegal { parameter: "type" }),
    })?;
    enforce::compare(reads, bounds, &held).map_err(mismatch)?;
    let needs = needs(view, intent, planned.spender, held.spend)?;
    Ok(Build {
        main: planned.main,
        to: planned.to,
        value: planned.value,
        needs,
        enforced: enforced_of(row, &held),
        estimated: planned.estimated,
        crosses: planned.crosses,
        expected_order: planned.expected_order,
        expected_pair: planned.expected_pair,
    })
}

/// The entry an intent's row allows, planned at the view.
fn plan(
    view: &Overlay<'_>,
    intent: &Intent,
    bounds: &ConfirmedBounds,
    ctx: &BuildContext,
    row: Row,
    picking: Picking,
) -> Result<Planned, BuildError> {
    match (row, intent.action) {
        (Row::RouterSwap { exact, fok }, Action::Order { side, amount, .. }) => {
            let shape = (exact, fok, side, amount);
            router::take(view, intent, bounds, ctx, shape, picking)
        }
        (Row::BookTake { fok, .. }, Action::Order { side, amount, .. }) => {
            let fixed = Fixed::of(side, amount);
            book_take(view, intent, bounds, ctx, (fixed, fok), picking)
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
/// it, to `spender`, the contract that pulls it: the main's target, or the clone for its strategy's `amendPair`; none
/// when it does not pull.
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
        // A router call without a confirmed deadline names the last second (`router`): none.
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
/// (TRANSACTIONS 3, "Own orders"), its flips those the router may run for it; its rounding is held to the confirmed
/// bound with the rest (`build`).
fn take_quote(
    view: &Overlay<'_>,
    intent: &Intent,
    bounds: &ConfirmedBounds,
    ctx: &BuildContext,
    (fixed, fok): (Fixed, bool),
    picking: Picking,
) -> Result<TakeQuote, BuildError> {
    let limit_tick = bounds.limit_tick.ok_or(missing("limitTick"))?;
    let version = bounds.version.ok_or(missing("version"))?;
    let (_, quote_token) = tokens(view, intent.market)?;
    let mut req = TakeRequest::new(intent.market, fixed, Some(limit_tick));
    req.version = Some(version);
    req.fok = fok;
    // TRANSACTIONS 3, "Own orders": the request's maker alone, the wallet or the clone it goes via.
    req.exclude.insert(maker_of(intent));
    req.gas = ctx.gas.in_token(quote_token);
    if matches!(intent.row()?, Row::RouterSwap { .. }) {
        req.max_flips = intent.max_flips.unwrap_or(MAX_FLIPS);
    }
    Ok(match picking {
        Picking::Best => quote_version(view, &req, version),
        Picking::ByPrice => quote_by_price(view, &req, version),
    }?)
}

/// The book's `take` (or the clone's): settle bits by funding; what it enforces, the input bounded by the amount in its
/// unit or the ticks and the output by FOK in its unit or the ticks, `build` derives from the call.
fn book_take(
    view: &Overlay<'_>,
    intent: &Intent,
    bounds: &ConfirmedBounds,
    ctx: &BuildContext,
    shape: (Fixed, bool),
    picking: Picking,
) -> Result<Planned, BuildError> {
    let q = take_quote(view, intent, bounds, ctx, shape, picking)?;
    let estimated = q.estimated(view, intent.market, false)?;
    let params = TakeParams {
        mode: q.params.mode | take_settle(intent),
        ..q.params
    };
    let op = MarketOp::Take {
        k: q.k,
        list: q.list,
        p: params,
    };
    let (main, to) = maker_call(intent, ctx, op)?;
    Ok(Planned::taking(main, to, estimated))
}

mod account;
mod maker;
mod pair;
pub(crate) mod router;
use maker::{amend, ladder, limit_order, maker_call, settle};
pub use pair::{ExpectedLeg, ExpectedPair, LegRefusal};

#[cfg(test)]
mod tests;
