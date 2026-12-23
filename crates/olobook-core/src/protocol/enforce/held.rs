//! What the chain holds of one main call (TRANSACTIONS 2's table): `amountIn`, `amountOut` and the deadline of a router
//! call of one take, a `swap` or a `swapRoute` of one hop; a take's bounds derived from its entries' ticks ("Price":
//! every fill at its entry's tick or better, one rounding on the exact sum, OLO_INDEXING 3); a takeThenRest's fills and
//! rest at its limit; an order's escrow, an amend's whole (OLO_INDEXING 1.2: an ask's stored base, a bid's
//! `quoteUp(stored, tick)`); a ladder's escrows on each side; a deposit's amount. Prices are `P(t) = m × 10^(d − 43)`
//! (OLO_INDEXING 1.2), in exact wide integers.

use alloy_primitives::{Address, U256, U512};

use crate::protocol::amount::{div_wide, mul_wide, narrow, pow10_wide};
use crate::protocol::batch_word::BatchKind;
use crate::protocol::calls::{BookCall, BrokerCall, Call};
use crate::protocol::error::ArithmeticError;
use crate::protocol::grid::{MAX_TICK, MIN_MAKER_TICK, Stored, price, quote_up};
use crate::protocol::ids::Tick;
use crate::protocol::market_op::MarketOp;
use crate::protocol::params::{BatchParams, TakeParams, mode};
use crate::protocol::take_list::{ListItem, TakeList};

const PPM: u64 = 1_000_000;
/// The decade at which a mantissa is quote wei: `P(t)`'s denominator is `10^43`.
const UNIT_DECADE: u32 = 43;

/// The most a call can spend, from the wallet and the book account alike (TRANSACTIONS 1, `maxIn`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Spend {
    /// Of the market's base and quote: a take's or an order's input on its side, a ladder's on each.
    Market {
        /// Base wei.
        base: U256,
        /// Quote wei.
        quote: U256,
    },
    /// Of a deposit's token, which no market names; a withdrawal's 0.
    Token {
        /// The token.
        token: Address,
        /// Its wei.
        amount: U256,
    },
}

impl Spend {
    fn nothing() -> Self {
        Self::Market {
            base: U256::ZERO,
            quote: U256::ZERO,
        }
    }

    /// `amount` of a side's input: a buy's (a bid's) quote, a sell's (an ask's) base.
    fn input(buy: bool, amount: U256) -> Self {
        if buy {
            Self::Market {
                base: U256::ZERO,
                quote: amount,
            }
        } else {
            Self::Market {
                base: amount,
                quote: U256::ZERO,
            }
        }
    }

    /// The one amount a `maxIn` bounds: none for a call that spends nothing, and none for one that can spend two tokens,
    /// whose amounts no one `maxIn` holds (TRANSACTIONS 1).
    pub(crate) fn one(&self) -> Option<U256> {
        match *self {
            Self::Market { base, quote } if base.is_zero() => Some(quote).filter(|q| !q.is_zero()),
            Self::Market { base, quote } if quote.is_zero() => Some(base),
            Self::Market { .. } => None,
            Self::Token { amount, .. } => Some(amount).filter(|a| !a.is_zero()),
        }
    }
}

/// A take's encoded amount `A`, FOK's `maxLeft`, and whether it is FOK (BACKEND_API 3.2, 3.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TakeAmounts {
    /// `A`.
    pub(crate) amount: U256,
    /// `maxLeft`.
    pub(crate) max_left: U256,
    /// Fill or kill.
    pub(crate) fok: bool,
}

/// What the chain holds of one main call (TRANSACTIONS 2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Held {
    /// The worst tick its take's entries name, or the tick its one order rests at, and whether it buys (a bid): none for
    /// a call that names no one price.
    pub(crate) limit: Option<(Tick, bool)>,
    /// The most it can spend.
    pub(crate) spend: Spend,
    /// The least of the output it receives, where its entry bounds one.
    pub(crate) min_out: Option<U256>,
    /// The router's deadline.
    pub(crate) deadline: Option<u64>,
    /// A take's amounts, which the rounding bounds.
    pub(crate) take: Option<TakeAmounts>,
}

impl Held {
    fn spending(spend: Spend) -> Self {
        Self {
            limit: None,
            spend,
            min_out: None,
            deadline: None,
            take: None,
        }
    }
}

/// Why no bound is derived from a call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Underived {
    /// Arithmetic past its types.
    Arithmetic(ArithmeticError),
    /// A call no row of TRANSACTIONS 2 builds in v1, or a take list naming nothing.
    Form(&'static str),
    /// An amend of a pool order whose side the caller does not know: a modify's params do not carry it, and an
    /// `amendPair` names both.
    Side,
}

impl From<ArithmeticError> for Underived {
    fn from(e: ArithmeticError) -> Self {
        Self::Arithmetic(e)
    }
}

/// What the chain holds of `call`; `order_side` an amended pool order's side, which a modify's params do not carry. An
/// `amendPair` spends the whole new escrow of that side (TRANSACTIONS 2, "Bounds"): its flip pays from the pair's own
/// fills, and the other side, its tick and amount kept, pays nothing. The spend here does not count what that side can
/// pay when another transaction has changed its tick by inclusion and the call puts it back: the calldata does not hold
/// what rests there (3, "Amending a leg"). An amount of 0 on the order's own side keeps what rests, so no spend is
/// derived from it either: the amount is always written.
pub(crate) fn enforced(call: &Call, order_side: Option<bool>) -> Result<Held, Underived> {
    match call {
        Call::Router(router) => {
            let t = router
                .one_take()
                .ok_or(Underived::Form("a route of more hops or a permit entry"))?;
            let buy = t.take.buy_base;
            Ok(Held {
                limit: Some((worst_tick(t.list, buy)?, buy)),
                spend: Spend::input(buy, t.amounts.amount_in),
                min_out: Some(t.amounts.amount_out),
                deadline: Some(t.dest.deadline),
                take: Some(take_amounts(t.take)),
            })
        }
        Call::Book(BookCall::Op(op)) | Call::Broker(BrokerCall::Op { op, .. }) => {
            operation(op, order_side)
        }
        Call::Book(BookCall::Deposit { token, amount })
        | Call::Broker(BrokerCall::DepositToBook { token, amount }) => {
            Ok(Held::spending(Spend::Token {
                token: *token,
                amount: *amount,
            }))
        }
        Call::Book(BookCall::Withdraw { token, .. })
        | Call::Broker(BrokerCall::Withdraw { token, .. }) => Ok(Held::spending(Spend::Token {
            token: *token,
            amount: U256::ZERO,
        })),
        Call::Book(
            BookCall::TakeAndPay { .. } | BookCall::Multicall { .. } | BookCall::WithdrawTo { .. },
        )
        | Call::Broker(BrokerCall::ClaimToPlace { .. } | BrokerCall::RunBulk { .. }) => {
            Err(Underived::Form("an entry v1 does not build"))
        }
        Call::Strategy(amend) => {
            let bid = order_side.ok_or(Underived::Side)?;
            let (tick, amount) = amend.side(bid);
            if amount.is_zero() {
                return Err(Underived::Form("an amendPair without the order's amount"));
            }
            Ok(Held {
                limit: Some((tick, bid)),
                ..Held::spending(Spend::input(bid, escrow(amount, tick, bid)?))
            })
        }
        Call::Approve { .. } => Err(Underived::Form("an approve")),
    }
}

/// A book operation's, the book's own or a clone's.
fn operation(op: &MarketOp, order_side: Option<bool>) -> Result<Held, Underived> {
    match op {
        MarketOp::Take { list, p, .. } => {
            let buy = p.buy_base;
            let worst = worst_tick(list, buy)?;
            let amounts = take_amounts(p);
            let tolerance = if amounts.fok { p.max_left } else { p.amount };
            let quote_mode = p.mode & mode::QUOTE != 0;
            let (pay, receive) =
                take_bounds(buy, quote_mode, p.amount, tolerance, worst, p.tag.fee_ppm)?;
            Ok(Held {
                limit: Some((worst, buy)),
                spend: Spend::input(buy, pay),
                min_out: Some(receive),
                deadline: None,
                take: Some(amounts),
            })
        }
        MarketOp::TakeThenRest { list, p, .. } => {
            // The fills at the entries' ticks, the rest at the limit: the worse of them bounds both.
            let buy = p.buy_base;
            let worst =
                entry_ticks(list).fold(p.limit_tick, |w, t| if worse(buy, t, w) { t } else { w });
            // A buy's fills F at `worst` or better pay at most `ceil(F × P) + ceil(F × P × f)` and its rest R ≤ A − F
            // escrows `quoteUp(stored ≤ R, worst) ≤ ceil(R × P)`: together at most `ceil(A × P) + ceil(A × P × f) + 1`
            // (TRANSACTIONS 2). A sell spends its amount.
            let spent = if buy {
                rest_buy_max_in(p.amount, worst, p.tag.fee_ppm)?
            } else {
                p.amount
            };
            Ok(Held {
                limit: Some((worst, buy)),
                ..Held::spending(Spend::input(buy, spent))
            })
        }
        MarketOp::Place { p, .. } => Ok(Held {
            limit: Some((p.tick, p.is_bid)),
            ..Held::spending(Spend::input(p.is_bid, escrow(p.amount, p.tick, p.is_bid)?))
        }),
        MarketOp::Modify { p, .. } => {
            let bid = order_side.ok_or(Underived::Side)?;
            Ok(Held {
                limit: Some((p.new_tick, bid)),
                ..Held::spending(Spend::input(bid, escrow(p.new_amount, p.new_tick, bid)?))
            })
        }
        MarketOp::Cancel { .. } | MarketOp::Claim { .. } => Ok(Held::spending(Spend::nothing())),
        MarketOp::Batch { p, amounts, .. } => Ok(batch(p, amounts)?),
    }
}

/// The most a takeThenRest buy of `amount` pulls when its fills and its rest are at `worst` or better (TRANSACTIONS 2):
/// its fills F pay at most `ceil(F × P) + ceil(F × P × f)` and its rest R ≤ A − F escrows `quoteUp(stored ≤ R, worst) ≤
/// ceil(R × P)`, together at most `ceil(A × P) + ceil(A × P × f) + 1`.
pub(crate) fn rest_buy_max_in(
    amount: U256,
    worst: Tick,
    fee_ppm: u32,
) -> Result<U256, ArithmeticError> {
    let (most, _) = take_bounds(true, false, amount, amount, worst, fee_ppm)?;
    most.checked_add(U256::from(1u8)).ok_or(ArithmeticError {
        op: "takeThenRest max in",
    })
}

/// What a batch operation escrows on each side, (base, quote): its rested orders' escrows, each whole.
pub(crate) fn batch_escrows(
    p: &BatchParams,
    amounts: &[U256; 4],
) -> Result<(U256, U256), ArithmeticError> {
    match batch(p, amounts)?.spend {
        Spend::Market { base, quote } => Ok((base, quote)),
        // A batch operation spends the market's tokens alone.
        Spend::Token { .. } => Ok((U256::ZERO, U256::ZERO)),
    }
}

/// A batch operation: the orders it rests (a post's or a replace's named orders, a modify's masked ones), each escrowed
/// whole on its side; a cancel or a claim spends nothing. The tick of the one order it rests, when it rests one.
fn batch(p: &BatchParams, amounts: &[U256; 4]) -> Result<Held, ArithmeticError> {
    let rests = |i: usize, amount: &U256| match p.kind {
        BatchKind::Post | BatchKind::Replace => !amount.is_zero(),
        BatchKind::Modify => p.mask >> i & 1 == 1,
        BatchKind::Cancel | BatchKind::Claim => false,
    };
    let (mut base, mut quote) = (U256::ZERO, U256::ZERO);
    let mut ticks = Vec::new();
    for (i, ((tick, bid), amount)) in p.ticks.iter().zip(p.sides).zip(amounts).enumerate() {
        if !rests(i, amount) {
            continue;
        }
        let e = escrow(*amount, *tick, bid)?;
        let total = if bid { &mut quote } else { &mut base };
        *total = total
            .checked_add(e)
            .ok_or(ArithmeticError { op: "batch escrow" })?;
        ticks.push((*tick, bid));
    }
    let limit = match ticks.as_slice() {
        [one] => Some(*one),
        _ => None,
    };
    Ok(Held {
        limit,
        ..Held::spending(Spend::Market { base, quote })
    })
}

fn take_amounts(p: &TakeParams) -> TakeAmounts {
    TakeAmounts {
        amount: p.amount,
        max_left: p.max_left,
        fok: p.mode & mode::FOK != 0,
    }
}

/// Whether `a` is a worse price than `b` for the taker: a buy's higher, a sell's lower.
fn worse(buy: bool, a: Tick, b: Tick) -> bool {
    if buy { a > b } else { a < b }
}

/// Every entry tick of a list.
fn entry_ticks(list: &TakeList) -> impl Iterator<Item = Tick> + '_ {
    list.items()
        .flat_map(|item| match item {
            ListItem::Pool(e) => vec![e.tick],
            ListItem::Batch(g) => g.ticks,
        })
        .map(Tick)
}

/// A list's worst entry tick; a list naming nothing executes nothing and bounds nothing.
fn worst_tick(list: &TakeList, buy: bool) -> Result<Tick, Underived> {
    entry_ticks(list)
        .reduce(|a, b| if worse(buy, b, a) { b } else { a })
        .ok_or(Underived::Form("a take list naming nothing"))
}

/// An order's whole escrow (OLO_INDEXING 1.2): an ask's stored base, a bid's `quoteUp(stored, t)`.
pub(crate) fn escrow(amount: U256, t: Tick, is_bid: bool) -> Result<U256, ArithmeticError> {
    let stored = Stored::of(amount)?.amount()?;
    if is_bid {
        quote_up(stored, t)
    } else {
        Ok(stored)
    }
}

fn ceil_div(a: U512, b: U512) -> Result<U512, ArithmeticError> {
    let (q, inexact) = div_wide(a, b)?;
    if inexact {
        q.checked_add(U512::from(1u8))
            .ok_or(ArithmeticError { op: "ceil div" })
    } else {
        Ok(q)
    }
}

fn floor_div(a: U512, b: U512) -> Result<U512, ArithmeticError> {
    Ok(div_wide(a, b)?.0)
}

fn mul3(a: U512, b: U512, c: U512) -> Result<U512, ArithmeticError> {
    mul_wide(mul_wide(a, b)?, c)
}

/// What a take of `amount` (in quote wei in `quote_mode`, else base wei) can do when every fill is at `worst` or better
/// and it does at least `amount − tolerance` (FOK's `maxLeft`; the amount itself without FOK, which guarantees nothing):
/// (the most it pays, the least it receives), the bounds TRANSACTIONS 2 calls enforced by the ticks. With `Q = A ×
/// P(worst)` and `f` the fee rate (OLO_INDEXING 3: one rounding on the exact sum):
///
/// - a base-mode buy pays at most `ceil(Q) + ceil(Q × f)` and receives at least `A − tolerance` base;
/// - a base-mode sell pays `A` base and receives at least `floor(L × P) − ceil((floor(L × P) + 1) × f)` quote, `L = A −
///   tolerance`;
/// - a quote-mode buy pays at most `A` and receives at least `(A − tolerance − 2) / ((1 + f) × P)` base, the 2 its two
///   roundings;
/// - a quote-mode sell pays at most `A / ((1 − f) × P)` base (`1 − f` taken as 1 ppm at a fee of 100%, as the book's
///   budget takes it) and receives at least `A − tolerance` quote.
///
/// A tick past the maker grid bounds no fill a resting order makes: a buy's is taken at the highest maker tick at
/// most, a sell's between the lowest and the highest.
pub(crate) fn take_bounds(
    buy: bool,
    quote_mode: bool,
    amount: U256,
    tolerance: U256,
    worst: Tick,
    fee_ppm: u32,
) -> Result<(U256, U256), ArithmeticError> {
    let worst = if buy {
        worst.min(MAX_TICK)
    } else {
        worst.max(MIN_MAKER_TICK).min(MAX_TICK)
    };
    let p = price(worst);
    let p_num = mul_wide(U512::from(p.mantissa), pow10_wide(p.decade)?)?;
    let den = pow10_wide(UNIT_DECADE)?;
    let ppm = U512::from(PPM);
    let fee = U512::from(fee_ppm);
    let a = U512::from(amount);
    // The least a FOK take does: a clamp at 0 when its tolerance covers all of it.
    let least = amount.saturating_sub(tolerance);
    let wide = |v: U512, op| narrow(v, op);
    Ok(match (quote_mode, buy) {
        (false, true) => {
            let q_num = mul_wide(a, p_num)?;
            let quote = ceil_div(q_num, den)?;
            let fee_amount = ceil_div(mul_wide(q_num, fee)?, mul_wide(den, ppm)?)?;
            let paid = quote
                .checked_add(fee_amount)
                .ok_or(ArithmeticError { op: "max pay" })?;
            (wide(paid, "max pay")?, least)
        }
        (false, false) => {
            let n0 = floor_div(mul_wide(U512::from(least), p_num)?, den)?;
            let next = n0
                .checked_add(U512::from(1u8))
                .ok_or(ArithmeticError { op: "min receive" })?;
            let fee_amount = ceil_div(mul_wide(next, fee)?, ppm)?;
            // A clamp at 0: a fee past the proceeds leaves nothing.
            (amount, wide(n0.saturating_sub(fee_amount), "min receive")?)
        }
        (true, true) => {
            // The least a FOK quote buy pays, less its two roundings: a clamp at 0 when its tolerance covers all of it.
            let paid = U512::from(least.saturating_sub(U256::from(2u8)));
            let one_plus_fee = PPM
                .checked_add(u64::from(fee_ppm))
                .map(U512::from)
                .ok_or(ArithmeticError { op: "min receive" })?;
            let base = floor_div(mul3(paid, ppm, den)?, mul_wide(one_plus_fee, p_num)?)?;
            (amount, wide(base, "min receive")?)
        }
        (true, false) => {
            // A clamp at 1 ppm: a fee of 100% or more leaves the budget's own floor.
            let rest = U512::from(PPM.saturating_sub(u64::from(fee_ppm)).max(1));
            let sold = floor_div(mul3(a, ppm, den)?, mul_wide(rest, p_num)?)?;
            (wide(sold, "max sell")?, least)
        }
    })
}

#[cfg(test)]
mod tests;
