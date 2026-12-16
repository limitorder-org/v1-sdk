//! History rows (ALGORITHMS.md 10): per owner, its clones included, each row with its full key `(block, logIndex,
//! subIndex, seq, rank)`, listed by it descending (API.md 6.3, list 7). The indexing service reads the sources from
//! its history tables and builds each row here; swap rows follow 10.1. A batch call's sub-orders' settle rows give no
//! row of their own: the call is one Batch settle row.

use alloy_primitives::{Address, U256};

use crate::derived::error::DerivedError;
use crate::derived::prices::tick_price;
use crate::derived::rational::Rational;
use crate::derived::rebates::{fill_base, fill_quote, fill_rebate};
use crate::protocol::error::ArithmeticError;
use crate::protocol::ids::TokenId;
use crate::state::DeploymentState;
use crate::state::rows::{FillRow, OrderEventKind, OrderEventRow, TakeRow};

/// A row's full key (ALGORITHMS.md 10): unique to the row; the API lists rows by it, descending.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct FullKey {
    /// The block.
    pub block: u64,
    /// The log's index.
    pub log_index: u32,
    /// A fill's index in its Take, a settle row's sub-order, a take's `fill_count`.
    pub sub_index: u32,
    /// A settle row's `seq`.
    pub seq: u8,
    /// 1 for the cancel row of a cancel that also gives a claim row; else 0.
    pub rank: u8,
}

/// A Fill row: a fill of the owner's order (ALGORITHMS.md 10).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FillHistory {
    /// `(block, log_index, sub_index, 0, 0)`.
    pub key: FullKey,
    /// The order's side.
    pub is_bid: bool,
    /// `P(tick)`.
    pub price: Rational,
    /// `units × 10^q`.
    pub base: U256,
    /// `quoteDown(base, tick)`.
    pub quote: U256,
    /// The fill's rebate (ALGORITHMS.md 6).
    pub rebate: U256,
}

/// A fill's row.
pub fn fill_row(state: &DeploymentState, fill: &FillRow) -> Result<FillHistory, DerivedError> {
    Ok(FillHistory {
        key: FullKey {
            block: fill.block_number,
            log_index: fill.log_index,
            sub_index: fill.sub_index,
            seq: 0,
            rank: 0,
        },
        is_bid: fill.is_bid,
        price: tick_price(fill.tick)?,
        base: fill_base(fill)?,
        quote: fill_quote(fill)?,
        rebate: fill_rebate(state, fill)?,
    })
}

/// A Claim or a Cancel row of a pool settle (ALGORITHMS.md 10).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SettleHistory {
    /// The fills paid: a `claim` row, or a `cancel` or `modify` row with `filled_paid > 0`.
    Claim {
        /// `(block, log_index, sub_index, seq, 0)`.
        key: FullKey,
        /// The order's side.
        is_bid: bool,
        /// Base received: a bid's proceeds; null for an ask (API.md 6.3).
        base: Option<U256>,
        /// Quote received: an ask's proceeds; null for a bid.
        quote: Option<U256>,
        /// `maker_part`.
        rebate: U256,
    },
    /// A cancel's refund: an ask's base, a bid's quote.
    Cancel {
        /// `(block, log_index, sub_index, seq, 1)`.
        key: FullKey,
        /// The order's side.
        is_bid: bool,
        /// Base refunded: an ask's refund; null for a bid (API.md 6.3).
        base: Option<U256>,
        /// Quote refunded: a bid's refund; null for an ask.
        quote: Option<U256>,
    },
}

/// The rows of one `order_events` row (ALGORITHMS.md 10): a Claim when its fills were paid, a Cancel for a cancel, the
/// two of a cancel with fills ranked 0 and 1; none for a batch sub-order's settle (kinds 10 to 14), whose call is one
/// Batch settle row.
pub fn settle_rows(event: &OrderEventRow) -> Vec<SettleHistory> {
    let key = |rank| FullKey {
        block: event.block_number,
        log_index: event.log_index,
        sub_index: event.sub_index,
        seq: event.seq,
        rank,
    };
    let is_bid = event.is_bid_before.unwrap_or_default();
    let mut rows = Vec::new();
    let paid = match event.kind {
        OrderEventKind::Claim => true,
        OrderEventKind::Cancel | OrderEventKind::Modify => !event.filled_paid.is_zero(),
        OrderEventKind::Batch(_) => return rows,
    };
    if paid {
        // The side the claim does not receive is null, not 0 (API.md 6.3 "amount or null").
        let (base, quote) = if is_bid {
            (Some(event.proceeds), None)
        } else {
            (None, Some(event.proceeds))
        };
        rows.push(SettleHistory::Claim {
            key: key(0),
            is_bid,
            base,
            quote,
            rebate: event.maker_part,
        });
    }
    if event.kind == OrderEventKind::Cancel {
        // An ask refunds base, a bid quote; the other side is null.
        let (base, quote) = if is_bid {
            (None, Some(event.refund))
        } else {
            (Some(event.refund), None)
        };
        rows.push(SettleHistory::Cancel {
            key: key(1),
            is_bid,
            base,
            quote,
        });
    }
    rows
}

/// A Market order row: a take of the owner's that did not go through the router (a multicall TAKE op's included: an
/// uncross is two of them, EVENTS.md 3.3): its side, base, quote and fee (ALGORITHMS.md 10; its average prices are a client's, from these, `prices::take_row_prices`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarketHistory {
    /// The take's `(block, log_index, fill_count, 0, 0)`.
    pub key: FullKey,
    /// Buy or sell.
    pub is_buy: bool,
    /// Base.
    pub base: U256,
    /// Quote, before the fee.
    pub quote: U256,
    /// The taker fee.
    pub fee: U256,
}

/// A take's key: `(block, log_index, fill_count, 0, 0)`, after its fills' keys.
pub fn take_key(take: &TakeRow) -> FullKey {
    FullKey {
        block: take.block_number,
        log_index: take.log_index,
        sub_index: take.fill_count,
        seq: 0,
        rank: 0,
    }
}

/// A take's Market order row, or none for a router take: `taker ≠ router` (ALGORITHMS.md 10).
pub fn market_order_row(
    state: &DeploymentState,
    take: &TakeRow,
) -> Result<Option<MarketHistory>, DerivedError> {
    let config = state.config();
    if Some(take.taker) == config.router {
        return Ok(None);
    }
    Ok(Some(MarketHistory {
        key: take_key(take),
        is_buy: take.is_buy,
        base: take.base,
        quote: take.quote,
        fee: take.fee,
    }))
}

/// A row of `account_mismatches` (SCHEMA.md 4.8), the columns 10.1 reads: the router's money did not add up in the
/// batch `batch_from ..= block`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MismatchWindow {
    /// The checked account.
    pub account: Address,
    /// The token.
    pub token: TokenId,
    /// The batch's first block.
    pub batch_from: u64,
    /// The batch's last block.
    pub block: u64,
}

/// A swap row (ALGORITHMS.md 10.1). Each side's fields are none when the side is not determined.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SwapRow {
    /// The last of the transaction's router takes' key.
    pub key: FullKey,
    /// The takes' owner: the transaction's sender.
    pub sender: Address,
    /// Every take's flows are known.
    pub flows_known: bool,
    /// The pay side: `(tokenIn, amountIn, payer, nativeIn)`.
    pub pay: Option<SwapSide>,
    /// The receive side: `(tokenOut, amountOut, recipient, nativeOut)`.
    pub receive: Option<SwapSide>,
}

/// One determined side of a swap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SwapSide {
    /// The token.
    pub token: Address,
    /// `Σ paid` (pay side) or `Σ got` (receive side).
    pub amount: U256,
    /// The payer or the recipient; none for native ETH.
    pub party: Option<Address>,
    /// Native ETH in or out: the take's `in_from` or `out_to` is the router.
    pub native: bool,
}

/// A token and an amount of it.
type Leg = (Address, U256);

/// A take's input and output tokens and its `paid` and `got` (EVENTS.md 7.3): a buy pays `quote + fee` of the quote
/// token and gets `base`; a sell pays `base` and gets `quote − fee`.
fn flows(state: &DeploymentState, take: &TakeRow) -> Result<(Leg, Leg), DerivedError> {
    let market = state
        .book()
        .market(take.market_id)
        .ok_or(DerivedError::UnknownMarket(take.market_id))?;
    let address = |id: TokenId| {
        state
            .book()
            .token(id)
            .map(|t| t.address)
            .ok_or(DerivedError::UnknownToken(id))
    };
    let (base, quote) = (address(market.base_id)?, address(market.quote_id)?);
    let op = ArithmeticError {
        op: "a take's flows",
    };
    if take.is_buy {
        let paid = take.quote.checked_add(take.fee).ok_or(op)?;
        Ok(((quote, paid), (base, take.base)))
    } else {
        let got = take.quote.checked_sub(take.fee).ok_or(op)?;
        Ok(((base, take.base), (quote, got)))
    }
}

/// The swap row of one transaction's router takes of the owner, in log order (ALGORITHMS.md 10.1), with the router's
/// `account_mismatches` rows.
pub fn swap_row(
    state: &DeploymentState,
    takes: &[TakeRow],
    mismatches: &[MismatchWindow],
) -> Result<SwapRow, DerivedError> {
    let router = state.config().router;
    let last = takes.last().ok_or(ArithmeticError {
        op: "a swap of no take",
    })?;
    let covered = |block: u64| {
        mismatches
            .iter()
            .any(|m| Some(m.account) == router && m.batch_from <= block && block <= m.block)
    };
    let flows_known = takes
        .iter()
        .all(|t| t.flows_known == Some(true) && !covered(t.block_number));
    let mut legs = Vec::new();
    for take in takes {
        legs.push((take, flows(state, take)?));
    }
    let pay = side(
        flows_known,
        router,
        legs.iter().map(|(t, (input, _))| (t.in_from, *input)),
    )?;
    let receive = side(
        flows_known,
        router,
        legs.iter().map(|(t, (_, output))| (t.out_to, *output)),
    )?;
    Ok(SwapRow {
        key: take_key(last),
        sender: last.owner,
        flows_known,
        pay,
        receive,
    })
}

/// One side of 10.1: determined when the flows are known and the takes with the party set are not empty and share
/// one token and one party; the amount sums theirs. A party that is the router means native ETH.
fn side(
    flows_known: bool,
    router: Option<Address>,
    legs: impl Iterator<Item = (Option<Address>, (Address, U256))>,
) -> Result<Option<SwapSide>, DerivedError> {
    if !flows_known {
        return Ok(None);
    }
    let mut found: Option<(Address, Address, U256)> = None;
    for (party, (token, amount)) in legs {
        let Some(party) = party else { continue };
        found = match found {
            None => Some((party, token, amount)),
            Some((p, t, sum)) if p == party && t == token => Some((
                p,
                t,
                sum.checked_add(amount).ok_or(ArithmeticError {
                    op: "a swap's amount",
                })?,
            )),
            Some(_) => return Ok(None),
        };
    }
    Ok(found.map(|(party, token, amount)| {
        let native = Some(party) == router;
        SwapSide {
            token,
            amount,
            party: (!native).then_some(party),
            native,
        }
    }))
}

#[cfg(test)]
mod tests;
