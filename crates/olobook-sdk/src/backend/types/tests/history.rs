//! A wallet's history and its live Flip to Make pairs read from bodies written by hand from BACKEND_API 4.4 and 4.5
//! (its rebates in `rebates.rs`).

use alloy_primitives::{Address, B256, U256, address};
use olobook_core::protocol::ids::{MarketId, Pos, Slot, Tick, VersionNo};
use olobook_core::protocol::intent::Side;
use serde_json::{Value, json};

use super::super::*;
use super::{grown, refused_without, view};

fn tx(n: u8) -> B256 {
    B256::with_last_byte(n)
}

/// A row's common fields (4.4): its key, time, transaction, market and version, with its kind's `fields`.
fn row(kind: &str, id: &str, market: Value, fields: Value) -> Value {
    let mut row = json!({
        "kind": kind, "id": id, "time": 1_699_000_000_000_u64, "tx": format!("0x{:064x}", 9),
        "marketId": market, "version": if market.is_null() { json!(null) } else { json!(2) },
    });
    row.as_object_mut()
        .unwrap()
        .extend(fields.as_object().unwrap().clone());
    row
}

/// A pool order at position 5, a bid at tick 4,200 with no price (an unknown token's decimals, 1.2).
fn pool_bid() -> Value {
    json!({ "order": { "kind": "pool", "version": 2, "pos": 5, "slot": null, "index": null }, "side": "BUY",
            "tick": 4_200, "price": null })
}

fn pool_bid_read() -> HistoryOrder {
    HistoryOrder {
        order: OrderName {
            kind: OrderKind::Pool,
            version: VersionNo(2),
            pos: Some(Pos(5)),
            slot: None,
            index: None,
        },
        side: Side::Buy,
        tick: Tick(4_200),
        price: None,
    }
}

/// A take as `myTrades` writes one (4.3).
fn take() -> Value {
    json!({
        "id": "590.4", "isMaker": false, "isBuyer": true, "marketId": 4, "averagePrice": "0.420000000000000000",
        "firstPrice": "0.420000000000000000", "firstTick": 4_200, "lastPrice": "0.420000000000000000",
        "lastTick": 4_200, "base": "1000", "quote": "420", "fee": "2", "time": 1_699_000_000_000_u64,
        "tx": format!("0x{:064x}", 9), "version": 2,
    })
}

fn take_read() -> OwnTake {
    OwnTake::read(&take()).unwrap()
}

/// One row of each kind of 4.4, newest first.
fn rows() -> Vec<Value> {
    let pair = |id: u8| format!("0x{:040x}:{id}", 0xc1);
    let fill = json!({ "base": "100", "quote": "42", "rebate": "1", "orderListId": pair(7) });
    let claim = json!({ "base": null, "quote": "42", "rebate": "1", "orderListId": pair(8) });
    let cancel = json!({ "base": "0", "quote": null, "orderListId": pair(9) });
    let with = |fields: Value| {
        let mut order = pool_bid();
        order
            .as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        order
    };
    let flip = with(json!({
        "orderListId": format!("0x{:040x}:7", 0xc1), "fromVersion": 1, "quantity": "30", "legQty": "130",
        "roundTrip": true,
    }));
    vec![
        row("fill", "590.3.1.0", json!(4), with(fill)),
        row("claim", "590.2.0.0", json!(4), with(claim)),
        row("cancel", "590.1.0.1", json!(4), with(cancel)),
        row(
            "market",
            "590.0.0.0",
            json!(4),
            json!({ "side": "SELL", "base": "1000", "quote": "420", "fee": "2", "take": take() }),
        ),
        row(
            "swap",
            "589.5.0.0",
            json!(null),
            json!({ "swap": {
                "sender": format!("0x{:040x}", 0xc), "flowsKnown": true, "tokenIn": format!("0x{:040x}", 0xbb),
                "amountIn": "420", "payer": format!("0x{:040x}", 0xc), "tokenOut": format!("0x{}", "ee".repeat(20)),
                "amountOut": "1000", "recipient": null, "takes": [take()],
            } }),
        ),
        row("flip", "589.4.0.0", json!(4), flip),
        row(
            "batch_settle",
            "589.3.0.0",
            json!(4),
            json!({ "order": { "kind": "slot", "version": 2, "pos": null, "slot": 7, "index": null }, "orders": 2,
                    "base": "100", "quote": null, "fee": "5", "rebate": "2" }),
        ),
        row(
            "pair_cancelled",
            "589.2.0.0",
            json!(4),
            json!({
                "orderListId": format!("0x{:040x}:7", 0xc1), "clone": format!("0x{:040x}", 0xc1), "pairId": 7,
                "bidTick": 4_200, "bidPrice": null, "askTick": 4_300, "askPrice": "0.430000000000000000",
                "bidQty": "130", "askQty": "0",
            }),
        ),
    ]
}

fn page() -> Value {
    json!({ "view": view(), "asOfBlock": 590, "rows": rows(), "next": "opaque" })
}

fn events() -> Vec<HistoryEvent> {
    let read = Viewed::read(&page(), History::read).unwrap();
    read.value.rows.into_iter().map(|r| r.event).collect()
}

/// Spec: BACKEND_API 4.4 (`history`: `{ view, asOfBlock, rows, next }`; every row's `kind`, `id`
/// (`"<block>.<logIndex>.<subIndex>.<seq>"`), `time`, `tx`, `marketId` and `version`, both null for a swap), 1.2
/// (times in unix milliseconds)
#[test]
fn history_reads_its_page_and_each_rows_key() {
    let read = Viewed::read(&page(), History::read).unwrap();
    assert_eq!(read.view.block, 587);
    assert_eq!(
        (read.value.as_of_block, read.value.next.as_deref()),
        (590, Some("opaque"))
    );
    let first = &read.value.rows[0];
    assert_eq!(
        (
            first.id.as_str(),
            first.time,
            first.tx,
            first.market_id,
            first.version
        ),
        (
            "590.3.1.0",
            1_699_000_000_000,
            tx(9),
            Some(MarketId(4)),
            Some(VersionNo(2))
        )
    );
    let swap = &read.value.rows[4];
    assert_eq!((swap.market_id, swap.version), (None, None));
    let wider = grown(&page(), &["rows"]);
    assert_eq!(Viewed::read(&wider, History::read).unwrap(), read);
}

/// Spec: BACKEND_API 4.4 (`fill`, `claim` and `cancel`: the order's `order`, `side`, `tick` and `price`, and `base` and
/// `quote`, each null where the indexing service gives none, `fill` and `claim` with their `rebate`, and each its
/// `orderListId`, the order's Flip to Make pair, 4.3; `market`: `side`, `base`, `quote`, `fee` and `take`, a take as
/// `myTrades` writes one, 4.3), 1.2 (`BUY` and `SELL`, a price beside each tick)
#[test]
fn history_reads_its_orders_fills_claims_cancels_and_market_orders() {
    let pair = |id: u8| Some(format!("0x00000000000000000000000000000000000000c1:{id}"));
    assert_eq!(
        events()[..4],
        [
            HistoryEvent::Fill {
                order: pool_bid_read(),
                base: Some(U256::from(100u8)),
                quote: Some(U256::from(42u8)),
                rebate: U256::from(1u8),
                order_list_id: pair(7),
            },
            HistoryEvent::Claim {
                order: pool_bid_read(),
                base: None,
                quote: Some(U256::from(42u8)),
                rebate: U256::from(1u8),
                order_list_id: pair(8),
            },
            HistoryEvent::Cancel {
                order: pool_bid_read(),
                base: Some(U256::ZERO),
                quote: None,
                order_list_id: pair(9),
            },
            HistoryEvent::Market {
                side: Side::Sell,
                base: Some(U256::from(1000u16)),
                quote: Some(U256::from(420u16)),
                fee: U256::from(2u8),
                take: take_read(),
            },
        ]
    );
}

/// Spec: BACKEND_API 4.4 (`fill`, `claim` and `cancel`: `orderListId` null for an order of no pair, 4.3). A service
/// from before the field writes none of it, which reads as null does.
#[test]
fn a_row_of_an_order_of_no_pair_has_none_and_so_has_one_without_the_field() {
    let list_of = |row: &Value| match HistoryRow::read(row).unwrap().event {
        HistoryEvent::Fill { order_list_id, .. }
        | HistoryEvent::Claim { order_list_id, .. }
        | HistoryEvent::Cancel { order_list_id, .. } => order_list_id,
        other => panic!("{other:?}"),
    };
    for mut row in rows().into_iter().take(3) {
        assert!(list_of(&row).is_some());
        row["orderListId"] = json!(null);
        assert_eq!(list_of(&row), None);
        row.as_object_mut().unwrap().remove("orderListId");
        assert_eq!(list_of(&row), None);
        row["orderListId"] = json!(7);
        assert_eq!(HistoryRow::read(&row).unwrap_err().field, "orderListId");
    }
}

/// Spec: BACKEND_API 4.4 (`swap`: `{ sender, flowsKnown, tokenIn, amountIn, payer, tokenOut, amountOut, recipient,
/// takes }`, each side's fields null when not determined, each take as `myTrades` writes one; a side in native ETH has
/// the native token's address, 1.2, and no `payer` or `recipient`; `flip`: the leg's `order`, `side`, `tick` and
/// `price`, `orderListId`, `fromVersion`, `quantity`, `legQty`, `roundTrip`; `batch_settle`: `order`, its slot (`kind`
/// `slot`), `orders`, `base`, `quote`, `fee`, `rebate`; the `pair_*` kinds: `orderListId`, `clone`, `pairId`,
/// `bidTick`, `bidPrice`, `askTick`, `askPrice`, `bidQty`, `askQty`)
#[test]
fn history_reads_its_swaps_flips_batch_settles_and_pairs_changes() {
    let clone = address!("00000000000000000000000000000000000000c1");
    let pair_id = format!("{clone:#x}:7");
    assert_eq!(
        events()[4..],
        [
            HistoryEvent::Swap(Swap {
                sender: Address::with_last_byte(0xc),
                flows_known: true,
                token_in: Some(Address::with_last_byte(0xbb)),
                amount_in: Some(U256::from(420u16)),
                payer: Some(Address::with_last_byte(0xc)),
                token_out: Some(Address::repeat_byte(0xee)),
                amount_out: Some(U256::from(1000u16)),
                recipient: None,
                takes: vec![take_read()],
            }),
            HistoryEvent::Flip(Flip {
                leg: pool_bid_read(),
                order_list_id: pair_id.clone(),
                from_version: VersionNo(1),
                quantity: U256::from(30u8),
                leg_qty: U256::from(130u8),
                round_trip: true,
            }),
            HistoryEvent::BatchSettle(BatchSettle {
                order: OrderName {
                    kind: OrderKind::Slot,
                    version: VersionNo(2),
                    pos: None,
                    slot: Some(Slot(7)),
                    index: None,
                },
                orders: 2,
                base: Some(U256::from(100u8)),
                quote: None,
                fee: U256::from(5u8),
                rebate: U256::from(2u8),
            }),
            HistoryEvent::Pair {
                change: PairChange::Cancelled,
                pair: FlipPair {
                    order_list_id: pair_id,
                    clone,
                    pair_id: 7,
                    bid_tick: Tick(4_200),
                    bid_price: None,
                    ask_tick: Tick(4_300),
                    ask_price: Some("0.430000000000000000".into()),
                    bid_qty: U256::from(130u8),
                    ask_qty: U256::ZERO,
                },
            },
        ]
    );
}

/// Spec: BACKEND_API 4.4 (the four `pair_*` kinds: a Flip to Make pair hosted, amended or relocated in its version,
/// moved to a newer version, or cancelled), 1.1 (a client accepts a value it does not know: such a kind is read as
/// sent)
#[test]
fn a_pairs_changes_and_an_unknown_kind_read_by_their_kind() {
    let cancelled = rows()[7].clone();
    for (kind, change) in [
        ("pair_hosted", PairChange::Hosted),
        ("pair_updated", PairChange::Updated),
        ("pair_moved", PairChange::Moved),
    ] {
        let mut row = cancelled.clone();
        row["kind"] = json!(kind);
        assert!(matches!(
            HistoryRow::read(&row).unwrap().event,
            HistoryEvent::Pair { change: c, .. } if c == change
        ));
    }
    let mut later = cancelled;
    later["kind"] = json!("deposit");
    assert_eq!(
        HistoryRow::read(&later).unwrap().event,
        HistoryEvent::Other("deposit".into())
    );
}

/// Spec: BACKEND_API 4.4 (a row's common fields and its kind's fields are always written, an amount null only where
/// the indexing service gives none), 1.2 (`BUY` and `SELL`)
#[test]
fn a_history_row_without_a_field_is_refused_by_its_name() {
    let rows = rows();
    refused_without(&rows[0], "tx", HistoryRow::read);
    refused_without(&rows[0], "marketId", HistoryRow::read);
    refused_without(&rows[0], "rebate", HistoryRow::read);
    refused_without(&rows[2], "quote", HistoryRow::read);
    refused_without(&rows[3], "take", HistoryRow::read);
    for field in rows[4]["swap"].as_object().unwrap().keys() {
        refused_without(&rows[4]["swap"], field, |v| {
            HistoryRow::read(&row("swap", "1.0.0.0", json!(null), json!({ "swap": v })))
        });
    }
    refused_without(&rows[5], "legQty", HistoryRow::read);
    refused_without(&rows[6], "order", HistoryRow::read);
    refused_without(&rows[7], "askQty", HistoryRow::read);
    let mut fee = rows[3].clone();
    fee["fee"] = json!(null);
    assert_eq!(HistoryRow::read(&fee).unwrap_err().field, "fee");
    let mut side = rows[0].clone();
    side["side"] = json!("bid");
    assert_eq!(HistoryRow::read(&side).unwrap_err().field, "side");
}

/// Spec: BACKEND_API 4.4 (`kinds`, a comma list of `fill`, `claim`, `cancel`, `market`, `swap`, `flip`,
/// `batch_settle`, `pair_hosted`, `pair_updated`, `pair_moved` and `pair_cancelled`; a market by `marketId`, or a pair
/// by `base` and `quote`, its tokens' addresses)
#[test]
fn the_history_kinds_and_scopes_are_named_as_the_api_names_them() {
    let kinds = [
        HistoryKind::Fill,
        HistoryKind::Claim,
        HistoryKind::Cancel,
        HistoryKind::Market,
        HistoryKind::Swap,
        HistoryKind::Flip,
        HistoryKind::BatchSettle,
        HistoryKind::PairHosted,
        HistoryKind::PairUpdated,
        HistoryKind::PairMoved,
        HistoryKind::PairCancelled,
    ];
    assert_eq!(
        kinds.map(HistoryKind::name),
        [
            "fill",
            "claim",
            "cancel",
            "market",
            "swap",
            "flip",
            "batch_settle",
            "pair_hosted",
            "pair_updated",
            "pair_moved",
            "pair_cancelled"
        ]
    );
    assert_eq!(
        MarketScope::Market(MarketId(4)).query(),
        [("marketId", "4".to_owned())]
    );
    let pair = MarketScope::Pair {
        base: Address::with_last_byte(0xaa),
        quote: Address::with_last_byte(0xbb),
    };
    assert_eq!(
        pair.query(),
        [
            ("base", format!("0x{:040x}", 0xaa)),
            ("quote", format!("0x{:040x}", 0xbb))
        ]
    );
}

/// A pair's leg: an order of 4.3 with its `storedQty`.
fn leg(side: &str, tick: u32, stored: Value) -> Value {
    json!({
        "orderId": format!("0x{:064x}", 5), "marketId": 4, "version": 2, "kind": "pool", "pos": 5, "slot": null, "index": null,
        "side": side, "type": "LIMIT", "timeInForce": "GTC", "price": null, "tick": tick,
        "origQty": "130", "executedQty": "30", "status": "PARTIALLY_FILLED", "claimable": "30",
        "time": 1_699_000_000_000_u64, "closedTime": null, "tx": format!("0x{:064x}", 8),
        "maker": format!("0x{:040x}", 0xc1), "flipPending": true, "orderListId": format!("0x{:040x}:7", 0xc1),
        "storedQty": stored,
    })
}

/// Clone 0xc1's pair 7 in market 4: two legs, its bid leg flip-pending, hosted at block time 1,698,000,000.
fn order_list() -> Value {
    json!({
        "orderListId": format!("0x{:040x}:7", 0xc1), "contingencyType": "FTM", "clone": format!("0x{:040x}", 0xc1),
        "strategy": format!("0x{:040x}", 0xc2), "pairId": 7, "marketId": 4, "version": 2,
        "bidTick": 4_200, "bidPrice": null, "askTick": 4_300, "askPrice": "0.430000000000000000",
        "orders": [leg("BUY", 4_200, json!("160")), leg("SELL", 4_300, json!(null))],
        "flips": { "bid": 3, "ask": 2 }, "roundTrips": 2, "roundTrips24h": 1,
        "hostedTime": 1_698_000_000_000_u64, "hostedTx": format!("0x{:064x}", 3),
        "hostedQty": { "bid": "100", "ask": "0" }, "updatedTime": null,
        "pending": [{ "side": "SELL", "tick": 4_300, "price": "0.430000000000000000", "quantity": "30" }],
    })
}

/// Spec: BACKEND_API 4.5 (`openOrderList`: `{ view, asOfBlock, orderLists }`; each pair's `orderListId`,
/// `contingencyType` `"FTM"`, `clone`, `strategy`, `pairId`, `marketId`, `version`, `bidTick`, `bidPrice`, `askTick`,
/// `askPrice`; `orders`, its legs that hold an order, each an order of 4.3 with `storedQty`, null when the indexing
/// service no longer holds that row; `flips: { bid, ask }`, `roundTrips`, `roundTrips24h`; `hostedTime`, `hostedTx`
/// and `hostedQty: { bid, ask }`; `updatedTime`; `pending`, each `{ side, tick, price, quantity }`)
#[test]
fn open_order_lists_read_each_pair_with_its_legs_and_pending_flips() {
    let body = json!({ "view": view(), "asOfBlock": 590, "orderLists": [order_list()] });
    let read = Viewed::read(&body, OrderLists::read).unwrap();
    assert_eq!((read.view.block, read.value.as_of_block), (587, 590));
    let pair = &read.value.order_lists[0];
    assert_eq!(
        (
            pair.order_list_id.as_str(),
            pair.contingency_type.as_str(),
            pair.clone,
            pair.strategy,
            (pair.pair_id, pair.market_id, pair.version),
        ),
        (
            "0x00000000000000000000000000000000000000c1:7",
            "FTM",
            address!("00000000000000000000000000000000000000c1"),
            address!("00000000000000000000000000000000000000c2"),
            (7, MarketId(4), VersionNo(2)),
        )
    );
    assert_eq!(
        (pair.bid_tick, pair.bid_price.as_deref(), pair.ask_tick),
        (Tick(4_200), None, Tick(4_300))
    );
    assert_eq!(
        pair.orders
            .iter()
            .map(|l| (l.order.side, l.order.flip_pending, l.stored_qty))
            .collect::<Vec<_>>(),
        [
            (Side::Buy, true, Some(U256::from(160u8))),
            (Side::Sell, true, None)
        ]
    );
    assert_eq!(
        (pair.flips, pair.round_trips, pair.round_trips_24h),
        (Legs { bid: 3, ask: 2 }, 2, Some(1))
    );
    let hosted = Legs {
        bid: U256::from(100u8),
        ask: U256::ZERO,
    };
    assert_eq!(
        (
            pair.hosted_time,
            pair.hosted_tx,
            pair.hosted_qty,
            pair.updated_time
        ),
        (Some(1_698_000_000_000), Some(tx(3)), Some(hosted), None)
    );
    assert_eq!(
        pair.pending,
        [PendingFlip {
            side: Side::Sell,
            tick: Tick(4_300),
            price: Some("0.430000000000000000".into()),
            quantity: U256::from(30u8),
        }]
    );
    let wider = grown(&body, &["orderLists"]);
    assert_eq!(Viewed::read(&wider, OrderLists::read).unwrap(), read);
}

/// Spec: BACKEND_API 4.5 (an empty leg is absent from `orders`; `roundTrips24h` null when the indexing service's
/// history does not cover them; `hostedTime`, `hostedTx` and `hostedQty` null without a hosting row; `updatedTime`
/// its last amend or relocation; `pending` `[]` when neither leg is flip-pending; every field always written)
#[test]
fn an_order_list_without_a_hosting_or_a_pending_flip_reads_its_nulls() {
    let mut bare = order_list();
    bare["orders"] = json!([leg("BUY", 4_200, json!("160"))]);
    for field in ["roundTrips24h", "hostedTime", "hostedTx", "hostedQty"] {
        bare[field] = json!(null);
    }
    bare["updatedTime"] = json!(1_699_500_000_000_u64);
    bare["pending"] = json!([]);
    let bare = OrderList::read(&bare).unwrap();
    assert_eq!(
        (
            bare.orders.len(),
            bare.round_trips_24h,
            (bare.hosted_time, bare.hosted_tx, bare.hosted_qty),
            bare.updated_time,
            bare.pending.len()
        ),
        (1, None, (None, None, None), Some(1_699_500_000_000), 0)
    );
    refused_without(&order_list(), "pending", OrderList::read);
    refused_without(&order_list(), "hostedQty", OrderList::read);
    refused_without(&order_list()["orders"][0], "storedQty", OrderListLeg::read);
    refused_without(&order_list()["pending"][0], "quantity", PendingFlip::read);
    let mut flips = order_list();
    flips["flips"] = json!({ "bid": 3 });
    assert_eq!(OrderList::read(&flips).unwrap_err().field, "ask");
}
