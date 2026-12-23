//! A wallet's maker rebates as the backend writes them (BACKEND_API 5.4): the indexing service's (IS API 6.4) for the
//! wallet and its Broker clones in one market or a pair's markets, in the API's encodings (1.2): the last 24 hours
//! (IS ALGORITHMS 6, 8, 9), its open orders, its rebates ever paid and owed now, and its rows, the unclaimed group whole
//! on the first page and one page of the settled rows, paged by the indexing service's cursors (1.6).

use alloy_primitives::{B256, I256, U256};
use olobook_core::protocol::ids::{MarketId, Tick, VersionNo};
use olobook_core::protocol::intent::Side;
use serde_json::Value;

use super::orders::{OrderName, side};
use super::{amount_or_null, or_null, small, small_or_null};
use crate::wire::{self, WireError};

/// Saved vs taking (BACKEND_API 5.4, the indexing service's, IS API 3.2): what an order's fills saved against taking
/// the same size, signed quote wei (IS ALGORITHMS 8.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SavedVsTaking {
    /// The spread part.
    pub spread: I256,
    /// The slippage part.
    pub slippage: I256,
    /// The fee part.
    pub fee: I256,
    /// The sum of the three.
    pub total: I256,
    /// Placed through the opposite best.
    pub through_best: bool,
    /// Left out of every sum.
    pub excluded: bool,
}

impl SavedVsTaking {
    /// `{ spread, slippage, fee, total, throughBest, excluded }`.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        Ok(Self {
            spread: signed(v, "spread")?,
            slippage: signed(v, "slippage")?,
            fee: signed(v, "fee")?,
            total: signed(v, "total")?,
            through_best: wire::flag(v, "throughBest")?,
            excluded: wire::flag(v, "excluded")?,
        })
    }
}

/// A signed amount (IS API 1.2): a decimal string, `-` first when negative; as [`wire::amount`], no leading zeros.
fn signed(v: &Value, name: &str) -> Result<I256, WireError> {
    let text = wire::text(v, name)?;
    let (negative, digits) = match text.strip_prefix('-') {
        Some(digits) => (true, digits),
        None => (false, text),
    };
    let canonical = !digits.is_empty()
        && digits.bytes().all(|b| b.is_ascii_digit())
        && if digits == "0" {
            !negative
        } else {
            !digits.starts_with('0')
        };
    if !canonical {
        return Err(WireError {
            field: name.to_owned(),
            problem: "not a signed decimal amount",
        });
    }
    I256::from_dec_str(text).map_err(|_| WireError {
        field: name.to_owned(),
        problem: "out of range",
    })
}

/// A rebate row's kind (BACKEND_API 5.4).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RebateKind {
    /// `unclaimed`: an order with fills not claimed.
    Unclaimed,
    /// `claim`: a claim that paid fills.
    Claim,
    /// `batch_settle`: a batch call that settled fills.
    BatchSettle,
    /// A value this version does not know, as sent (1.1).
    Other(String),
}

/// A batch settle's call (BACKEND_API 5.4 `call`): its `BatchUpdated` log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct BatchCall {
    /// The block.
    pub block: u64,
    /// The log's index.
    pub log_index: u32,
}

/// A row of a wallet's rebates (BACKEND_API 5.4): one order's rebate, or one batch call's.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct RebateRow {
    /// Its kind.
    pub kind: RebateKind,
    /// Its log's block: the order's last fill for an unclaimed row, the settle's for the others.
    pub block: u64,
    /// The log's index.
    pub log_index: u32,
    /// Its sub index.
    pub sub_index: u32,
    /// The block's time, unix milliseconds.
    pub time: u64,
    /// The log's transaction.
    pub tx: B256,
    /// Its market.
    pub market_id: MarketId,
    /// The market's version.
    pub version: VersionNo,
    /// The order's name (1.2); a batch settle's is its slot's, of `kind` `slot`.
    pub order: OrderName,
    /// Its side; none for a batch settle.
    pub side: Option<Side>,
    /// Its tick; none for a batch settle.
    pub tick: Option<Tick>,
    /// Its tick's price (1.2); none for a batch settle.
    pub price: Option<String>,
    /// The base filled, in wei.
    pub filled: U256,
    /// 1, or a batch settle's sub-orders.
    pub orders: u32,
    /// The rebate, quote wei.
    pub rebate: U256,
    /// A batch settle's call; none for the other kinds.
    pub call: Option<BatchCall>,
    /// The order's saved vs taking; none where the indexing service gives none.
    pub saved_vs_taking: Option<SavedVsTaking>,
}

impl RebateRow {
    /// A row.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        let kind = match wire::text(v, "kind")? {
            "unclaimed" => RebateKind::Unclaimed,
            "claim" => RebateKind::Claim,
            "batch_settle" => RebateKind::BatchSettle,
            other => RebateKind::Other(other.to_owned()),
        };
        Ok(Self {
            kind,
            block: wire::number(v, "block")?,
            log_index: small(v, "logIndex")?,
            sub_index: small(v, "subIndex")?,
            time: wire::number(v, "time")?,
            tx: wire::hash(v, "tx")?,
            market_id: MarketId(small(v, "marketId")?),
            version: VersionNo(small(v, "version")?),
            order: OrderName::read(wire::field(v, "order")?)?,
            side: or_null(wire::field(v, "side")?, |_| side(v, "side"))?,
            tick: small_or_null(v, "tick")?.map(Tick),
            price: wire::text_or_null(v, "price")?,
            filled: wire::amount(v, "filled")?,
            orders: small(v, "orders")?,
            rebate: wire::amount(v, "rebate")?,
            call: or_null(wire::field(v, "call")?, |c| {
                Ok(BatchCall {
                    block: wire::number(c, "block")?,
                    log_index: small(c, "logIndex")?,
                })
            })?,
            saved_vs_taking: or_null(wire::field(v, "savedVsTaking")?, SavedVsTaking::read)?,
        })
    }
}

/// A market's part of the last 24 hours (BACKEND_API 5.4 `markets`).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct MarketRebate {
    /// The market.
    pub market_id: MarketId,
    /// Its APR, a decimal string of 8 places; none when not computed.
    pub apr: Option<String>,
    /// Its rebate, quote wei; none when the last 24 hours are not covered.
    pub rebate_24h: Option<U256>,
    /// What its APR divides by, quote wei: its average liquidity, never less than the value of the orders that earned
    /// the rebate; the average alone when the last 24 hours are not covered.
    pub avg_liquidity_24h: U256,
}

/// One of the last 24 hours' 15-minute cells (BACKEND_API 5.4 `cells`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct RebateCell {
    /// The rebate, quote wei.
    pub rebate: U256,
    /// The fills.
    pub fills: u64,
    /// Their volume, quote wei.
    pub volume: U256,
}

/// The figures over a page's rows (BACKEND_API 5.4 `summary`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct RebateSummary {
    /// Their saved vs taking.
    pub saved_vs_taking: SavedVsTaking,
    /// Their rebate, quote wei.
    pub rebate: U256,
    /// Their orders.
    pub orders: u64,
}

/// The scope's rebates ever paid and owed now (BACKEND_API 5.4 `lifetime`), quote wei.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct RebateLifetime {
    /// What the scope's orders were ever paid; none when the indexing service imported its deployment from a snapshot,
    /// whose tables lack the orders that ended before the import.
    pub paid: Option<U256>,
    /// What claims of its live orders would pay now.
    pub unclaimed: U256,
}

/// A page of a wallet's maker rebates in one market or a pair's markets (BACKEND_API 5.4).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Rebates {
    /// The block the indexing service was read at.
    pub as_of_block: u64,
    /// The last 24 hours' APR, a decimal string of 8 places; none when not computed.
    pub apr: Option<String>,
    /// The last 24 hours' rebate, quote wei; none when they are not covered.
    pub rebate_24h: Option<U256>,
    /// Whether the indexing service's history covers the last 24 hours.
    pub covered_24h: bool,
    /// Why not, `history_incomplete`; none when it does.
    pub uncovered_reason: Option<String>,
    /// What the APR divides by, quote wei: the last 24 hours' average liquidity, never less than the value of the
    /// orders that earned the rebate; the average alone when they are not covered. Not the sum of the markets'.
    pub avg_liquidity_24h: U256,
    /// The same per market of the scope.
    pub markets: Vec<MarketRebate>,
    /// The last 24 hours' 96 15-minute cells, oldest first; none when they are not covered.
    pub cells: Option<Vec<RebateCell>>,
    /// The last 24 hours' saved vs taking; none when they are not covered.
    pub saved_vs_taking_24h: Option<SavedVsTaking>,
    /// The wallet's live orders in the scope.
    pub open_orders: u64,
    /// Their value now, quote wei.
    pub open_value: U256,
    /// The figures over this page's rows.
    pub summary: RebateSummary,
    /// The rebates ever paid and owed now.
    pub lifetime: RebateLifetime,
    /// One row per order with fills not claimed, newest last fill first, the whole group on the first page (no
    /// `before`); none on later pages.
    pub unclaimed: Option<Vec<RebateRow>>,
    /// False when only the group's first 10,000 rows are given; none on later pages.
    pub unclaimed_complete: Option<bool>,
    /// One page of the settled rows, claims and batch settles that paid fills, newest first.
    pub rows: Vec<RebateRow>,
    /// The next page's `before`, none on the last page.
    pub next: Option<String>,
}

impl Rebates {
    /// The body of `rebates`.
    pub fn read(v: &Value) -> Result<Self, WireError> {
        let rows = |v: &Value, name: &str| {
            wire::list(v, name)?
                .iter()
                .map(RebateRow::read)
                .collect::<Result<Vec<_>, _>>()
        };
        let summary = wire::field(v, "summary")?;
        let lifetime = wire::field(v, "lifetime")?;
        Ok(Self {
            as_of_block: wire::number(v, "asOfBlock")?,
            apr: wire::text_or_null(v, "apr")?,
            rebate_24h: amount_or_null(v, "rebate24h")?,
            covered_24h: wire::flag(v, "covered24h")?,
            uncovered_reason: wire::text_or_null(v, "uncoveredReason")?,
            avg_liquidity_24h: wire::amount(v, "avgLiquidity24h")?,
            markets: wire::list(v, "markets")?
                .iter()
                .map(|m| {
                    Ok(MarketRebate {
                        market_id: MarketId(small(m, "marketId")?),
                        apr: wire::text_or_null(m, "apr")?,
                        rebate_24h: amount_or_null(m, "rebate24h")?,
                        avg_liquidity_24h: wire::amount(m, "avgLiquidity24h")?,
                    })
                })
                .collect::<Result<_, WireError>>()?,
            cells: or_null(wire::field(v, "cells")?, |_| {
                wire::list(v, "cells")?
                    .iter()
                    .map(|c| {
                        Ok(RebateCell {
                            rebate: wire::amount(c, "rebate")?,
                            fills: wire::number(c, "fills")?,
                            volume: wire::amount(c, "volume")?,
                        })
                    })
                    .collect::<Result<_, WireError>>()
            })?,
            saved_vs_taking_24h: or_null(wire::field(v, "savedVsTaking24h")?, SavedVsTaking::read)?,
            open_orders: wire::number(v, "openOrders")?,
            open_value: wire::amount(v, "openValue")?,
            summary: RebateSummary {
                saved_vs_taking: SavedVsTaking::read(wire::field(summary, "savedVsTaking")?)?,
                rebate: wire::amount(summary, "rebate")?,
                orders: wire::number(summary, "orders")?,
            },
            lifetime: RebateLifetime {
                paid: amount_or_null(lifetime, "paid")?,
                unclaimed: wire::amount(lifetime, "unclaimed")?,
            },
            unclaimed: or_null(wire::field(v, "unclaimed")?, |_| rows(v, "unclaimed"))?,
            unclaimed_complete: or_null(wire::field(v, "unclaimedComplete")?, |_| {
                wire::flag(v, "unclaimedComplete")
            })?,
            rows: rows(v, "rows")?,
            next: wire::text_or_null(v, "next")?,
        })
    }
}
