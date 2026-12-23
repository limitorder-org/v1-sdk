//! A wallet's maker rebates read from bodies written by hand from BACKEND_API 5.4.

use alloy_primitives::{B256, I256, U256};
use olobook_core::protocol::ids::{MarketId, Pos, Slot, Tick, VersionNo};
use olobook_core::protocol::intent::{OrderRef, Side};
use serde_json::{Value, json};

use super::super::*;
use super::{grown, refused_without};

fn saved(spread: &str, total: &str) -> Value {
    json!({ "spread": spread, "slippage": "0", "fee": "3", "total": total, "throughBest": spread.starts_with('-'),
            "excluded": false })
}

fn signed(n: i64) -> I256 {
    I256::try_from(n).unwrap()
}

/// An unclaimed row: the pool order at position 5, a bid, its last fill's log, placed through the opposite best.
fn unclaimed() -> Value {
    json!({
        "kind": "unclaimed", "block": 589, "logIndex": 3, "subIndex": 1, "time": 1_699_000_000_000_u64,
        "tx": format!("0x{:064x}", 9), "marketId": 4, "version": 2,
        "order": { "kind": "pool", "version": 2, "pos": 5, "slot": null, "index": null }, "side": "BUY",
        "tick": 4_200, "price": null, "filled": "100", "orders": 1, "rebate": "1", "call": null,
        "savedVsTaking": saved("-12", "-9"),
    })
}

/// A batch settle row: slot 7 alone, no side, tick or price, its call's `BatchUpdated`.
fn batch_settle() -> Value {
    json!({
        "kind": "batch_settle", "block": 588, "logIndex": 2, "subIndex": 0, "time": 1_698_999_990_000_u64,
        "tx": format!("0x{:064x}", 8), "marketId": 4, "version": 2,
        "order": { "kind": "slot", "version": 2, "pos": null, "slot": 7, "index": null }, "side": null,
        "tick": null, "price": null, "filled": "300", "orders": 2, "rebate": "4", "call": { "block": 588, "logIndex": 2 },
        "savedVsTaking": null,
    })
}

/// A first page whose history covers the last 24 hours: 96 cells, the first with a fill.
fn first_page() -> Value {
    let mut cells = vec![json!({ "rebate": "1", "fills": 1, "volume": "42" })];
    cells.resize(96, json!({ "rebate": "0", "fills": 0, "volume": "0" }));
    json!({
        "asOfBlock": 590, "apr": "0.12345678", "rebate24h": "5", "covered24h": true, "uncoveredReason": null,
        "avgLiquidity24h": "1000000",
        "markets": [{ "marketId": 4, "apr": "0.12345678", "rebate24h": "5", "avgLiquidity24h": "1000000" }],
        "cells": cells, "savedVsTaking24h": saved("12", "15"), "openOrders": 3, "openValue": "4200",
        "summary": { "savedVsTaking": saved("0", "3"), "rebate": "4", "orders": 2 },
        "lifetime": { "paid": "40", "unclaimed": "1" },
        "unclaimed": [unclaimed()], "unclaimedComplete": true,
        "rows": [batch_settle()], "next": "opaque",
    })
}

/// Spec: BACKEND_API 5.4 (`rebates`: `{ asOfBlock, apr, rebate24h, covered24h, uncoveredReason, avgLiquidity24h,
/// markets, cells, savedVsTaking24h, openOrders, openValue, summary, lifetime, … }`: `apr` a decimal string of 8
/// places, `markets` `[{ marketId, apr, rebate24h, avgLiquidity24h }]`, `cells` the 96 15-minute cells `{ rebate,
/// fills, volume }`, `summary` `{ savedVsTaking, rebate, orders }`, `lifetime` `{ paid, unclaimed }`, quote wei;
/// a `savedVsTaking` `{ spread, slippage, fee, total, throughBest, excluded }`, signed quote wei, IS API 3.2)
#[test]
fn rebates_read_their_24_hours_and_lifetime() {
    let read = Rebates::read(&first_page()).unwrap();
    assert_eq!(
        (
            read.as_of_block,
            read.apr.as_deref(),
            read.rebate_24h,
            read.covered_24h,
            read.uncovered_reason.as_deref(),
            read.avg_liquidity_24h,
        ),
        (
            590,
            Some("0.12345678"),
            Some(U256::from(5u8)),
            true,
            None,
            U256::from(1_000_000u32)
        )
    );
    assert_eq!(
        read.markets,
        [MarketRebate {
            market_id: MarketId(4),
            apr: Some("0.12345678".into()),
            rebate_24h: Some(U256::from(5u8)),
            avg_liquidity_24h: U256::from(1_000_000u32),
        }]
    );
    let cells = read.cells.as_deref().unwrap();
    let first = RebateCell {
        rebate: U256::from(1u8),
        fills: 1,
        volume: U256::from(42u8),
    };
    assert_eq!((cells.len(), cells[0]), (96, first));
    assert_eq!(
        read.saved_vs_taking_24h.map(|s| (s.spread, s.total)),
        Some((signed(12), signed(15)))
    );
    assert_eq!(
        (read.open_orders, read.open_value),
        (3, U256::from(4_200u16))
    );
    let summary = read.summary;
    assert_eq!(
        (summary.rebate, summary.orders, summary.saved_vs_taking.fee),
        (U256::from(4u8), 2, signed(3))
    );
    assert_eq!(
        read.lifetime,
        RebateLifetime {
            paid: Some(U256::from(40u8)),
            unclaimed: U256::from(1u8),
        }
    );
    let wider = grown(&first_page(), &["markets", "unclaimed", "rows"]);
    assert_eq!(Rebates::read(&wider).unwrap(), read);
}

/// Spec: BACKEND_API 5.4 (`unclaimed`, the whole group on the first page, `unclaimedComplete`, `rows`, one page of the
/// settled rows, `next`; a row `{ kind, block, logIndex, subIndex, time, tx, marketId, version, order, side, tick,
/// price, filled, orders, rebate, call, savedVsTaking }`, a batch settle's `order` its slot (`kind` `slot`), its
/// `side`, `tick` and `price` null and `call` `{ block, logIndex }`), 1.2 (times in unix milliseconds, `BUY` and
/// `SELL`)
#[test]
fn rebates_read_their_unclaimed_and_settled_rows() {
    let read = Rebates::read(&first_page()).unwrap();
    assert_eq!(
        read.unclaimed.as_deref().unwrap(),
        [RebateRow {
            kind: RebateKind::Unclaimed,
            block: 589,
            log_index: 3,
            sub_index: 1,
            time: 1_699_000_000_000,
            tx: B256::with_last_byte(9),
            market_id: MarketId(4),
            version: VersionNo(2),
            order: OrderName {
                kind: OrderKind::Pool,
                version: VersionNo(2),
                pos: Some(Pos(5)),
                slot: None,
                index: None,
            },
            side: Some(Side::Buy),
            tick: Some(Tick(4_200)),
            price: None,
            filled: U256::from(100u8),
            orders: 1,
            rebate: U256::from(1u8),
            call: None,
            saved_vs_taking: Some(SavedVsTaking {
                spread: signed(-12),
                slippage: I256::ZERO,
                fee: signed(3),
                total: signed(-9),
                through_best: true,
                excluded: false,
            }),
        }]
    );
    assert_eq!(read.unclaimed_complete, Some(true));
    let settle = &read.rows[0];
    let call = BatchCall {
        block: 588,
        log_index: 2,
    };
    assert_eq!(
        (settle.kind.clone(), settle.order.order()),
        (
            RebateKind::BatchSettle,
            Some(OrderRef::Slot {
                version: VersionNo(2),
                slot: Slot(7)
            })
        )
    );
    assert_eq!(
        (settle.side, settle.tick, settle.price.as_deref()),
        (None, None, None)
    );
    assert_eq!(
        (settle.orders, settle.call, settle.saved_vs_taking),
        (2, Some(call), None)
    );
    assert_eq!(read.next.as_deref(), Some("opaque"));
}

/// Spec: BACKEND_API 5.4 (when the indexing service's history does not cover the last 24 hours, `covered24h` is false,
/// `uncoveredReason` `history_incomplete`, and `apr`, `rebate24h`, `cells` and `savedVsTaking24h` null; `lifetime.paid`
/// null for a deployment imported from a snapshot; `unclaimed` null on a page after the first, `next` null on the
/// last); IS API 6.4 (`unclaimedComplete` null on later pages)
#[test]
fn a_later_page_of_uncovered_rebates_reads_its_nulls() {
    let mut page = first_page();
    for field in [
        "apr",
        "rebate24h",
        "cells",
        "savedVsTaking24h",
        "unclaimed",
        "unclaimedComplete",
        "next",
    ] {
        page[field] = json!(null);
    }
    page["covered24h"] = json!(false);
    page["uncoveredReason"] = json!("history_incomplete");
    page["markets"][0]["apr"] = json!(null);
    page["markets"][0]["rebate24h"] = json!(null);
    page["lifetime"]["paid"] = json!(null);
    let read = Rebates::read(&page).unwrap();
    assert_eq!(
        (
            read.apr,
            read.rebate_24h,
            read.covered_24h,
            read.uncovered_reason.as_deref(),
            read.cells,
            read.saved_vs_taking_24h,
        ),
        (None, None, false, Some("history_incomplete"), None, None)
    );
    assert_eq!(
        (read.markets[0].apr.clone(), read.markets[0].rebate_24h),
        (None, None)
    );
    assert_eq!(
        (
            read.lifetime.paid,
            read.unclaimed,
            read.unclaimed_complete,
            read.next
        ),
        (None, None, None, None)
    );
}

/// Spec: BACKEND_API 5.4 (every field always written, null only where the section says), 1.1 (a client accepts a value
/// it does not know: such a row's kind is read as sent); IS API 1.2 (a signed amount: a decimal string, `-` first when
/// negative)
#[test]
fn rebates_refuse_a_missing_field_or_a_malformed_signed_amount() {
    refused_without(&first_page(), "covered24h", Rebates::read);
    refused_without(&first_page(), "lifetime", Rebates::read);
    refused_without(&first_page(), "unclaimedComplete", Rebates::read);
    refused_without(&unclaimed(), "subIndex", RebateRow::read);
    refused_without(&unclaimed(), "savedVsTaking", RebateRow::read);
    refused_without(&batch_settle(), "call", RebateRow::read);
    let mut later = unclaimed();
    later["kind"] = json!("airdrop");
    assert_eq!(
        RebateRow::read(&later).unwrap().kind,
        RebateKind::Other("airdrop".into())
    );
    for bad in ["", "-", "+1", "1.5", "-0", "007", "--1", "0x1"] {
        let mut row = unclaimed();
        row["savedVsTaking"]["spread"] = json!(bad);
        assert_eq!(RebateRow::read(&row).unwrap_err().field, "spread", "{bad}");
    }
    let mut big = unclaimed();
    big["savedVsTaking"]["total"] = json!(format!("-{}", U256::MAX));
    assert_eq!(RebateRow::read(&big).unwrap_err().field, "total");
}
