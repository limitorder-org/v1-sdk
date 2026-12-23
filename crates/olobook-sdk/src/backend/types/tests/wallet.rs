//! A wallet's account, orders, trades and Broker clones read from bodies written by hand from BACKEND_API 4.3, 5.1 and
//! 5.3 (its history and Flip to Make pairs in `history.rs`, its rebates in `rebates.rs`).

use alloy_primitives::{U256, address, b256};
use olobook_core::protocol::ids::{MarketId, Pos, Slot, Tick, TokenId, VersionNo};
use olobook_core::protocol::intent::{OrderRef, Side};
use serde_json::{Value, json};
use std::collections::BTreeMap;

use super::super::*;
use super::{grown, refused_without, view};

fn anchored(amount: &str) -> Value {
    json!({ "amount": amount, "block": 586, "hash": format!("0x{:064x}", 0x24a) })
}

fn at_586(amount: u64) -> Anchored {
    Anchored {
        amount: U256::from(amount),
        block: 586,
        hash: b256!("000000000000000000000000000000000000000000000000000000000000024a"),
    }
}

/// WETH's row: its native balance, a router's allowance the providers did not agree on, and the wallet's and a clone's
/// parts, the clone's book balance not current.
fn weth_row() -> Value {
    json!({
        "tokenId": 2, "token": format!("0x{:040x}", 0xaa), "symbol": "WETH",
        "wallet": anchored("5000"), "native": anchored("70"),
        "book": "100", "claimable": "0", "locked": "1500", "internal": null, "flipPending": "40",
        "accounts": [
            { "address": format!("0x{:040x}", 0xc), "book": "100", "claimable": "0" },
            { "address": format!("0x{:040x}", 0xc1), "book": null, "claimable": "0" },
        ],
        "allowances": { "book": anchored("9"), "router": null },
    })
}

/// Spec: BACKEND_API 5.1 (`account`: `{ view, address, asOfBlock, balances }`; a row's `tokenId`, `token`, `symbol`,
/// `wallet` `{ amount, block, hash }` or null without agreement, WETH's row alone with `native`, `book`, `claimable`,
/// `locked`, `internal`, `flipPending`, `accounts` `[{ address, book, claimable }]` (`book` null when not current, `[]`
/// for a token the indexing service does not list), and `allowances` `{ book, router }`); IS API 6.1 (`book`
/// and `internal` null when not current; `claimable`, `locked` and `flipPending` never)
#[test]
fn an_account_reads_every_row_field() {
    let other = json!({
        "tokenId": 3, "token": format!("0x{:040x}", 0xbb), "symbol": null, "wallet": null,
        "book": "0", "claimable": "0", "locked": "0", "internal": "0", "flipPending": "0", "accounts": [],
        "allowances": { "book": null, "router": anchored("8") },
    });
    let body = json!({ "view": view(), "address": format!("0x{:040x}", 0xc), "asOfBlock": 586,
                       "balances": [weth_row(), other] });
    let read = Viewed::read(&body, Account::read).unwrap();
    assert_eq!(read.view.block, 587);
    let account = read.value;
    assert_eq!(
        (account.address, account.as_of_block),
        (address!("000000000000000000000000000000000000000c"), 586)
    );
    assert_eq!(
        account.balances[0],
        Balance {
            token_id: TokenId(2),
            token: address!("00000000000000000000000000000000000000aa"),
            symbol: Some("WETH".into()),
            wallet: Some(at_586(5000)),
            native: Some(at_586(70)),
            book: Some(U256::from(100u8)),
            claimable: U256::ZERO,
            locked: U256::from(1500u16),
            internal: None,
            flip_pending: U256::from(40u8),
            accounts: vec![
                AccountPart {
                    address: address!("000000000000000000000000000000000000000c"),
                    book: Some(U256::from(100u8)),
                    claimable: U256::ZERO,
                },
                AccountPart {
                    address: address!("00000000000000000000000000000000000000c1"),
                    book: None,
                    claimable: U256::ZERO,
                },
            ],
            allowances: Allowances {
                book: Some(at_586(9)),
                router: None,
            },
        }
    );
    // No `native` on another token's row; its wallet balance without agreement; no account of the wallet's holds any.
    let other = &account.balances[1];
    assert_eq!((other.native, other.wallet), (None, None));
    assert_eq!((other.flip_pending, other.accounts.len()), (U256::ZERO, 0));
    let allowances = (other.allowances.book, other.allowances.router);
    assert_eq!(allowances, (None, Some(at_586(8))));
    assert_eq!(
        Account::read(&grown(&body, &["balances"])).unwrap(),
        account
    );
    for field in [
        "allowances",
        "accounts",
        "flipPending",
        "claimable",
        "locked",
    ] {
        refused_without(&weth_row(), field, Balance::read);
    }
    refused_without(&weth_row()["accounts"][0], "claimable", AccountPart::read);
    refused_without(&weth_row()["allowances"], "book", Allowances::read);
    refused_without(&weth_row()["allowances"], "router", Allowances::read);
}

/// A batch sub-order, closed: no order id, no position (BACKEND_API 4.3).
fn sub_order() -> Value {
    json!({
        "orderId": null, "marketId": 4, "version": 2, "kind": "batch", "pos": null, "slot": 7, "index": 3,
        "side": "SELL", "type": "LIMIT", "timeInForce": "GTC", "price": null, "tick": 4_200,
        "origQty": "300", "executedQty": "300", "status": "FILLED", "claimable": "0",
        "time": 1_699_000_000_000_u64, "closedTime": 1_699_000_600_000_u64, "tx": format!("0x{:064x}", 5),
        "maker": format!("0x{:040x}", 0xc), "flipPending": false, "orderListId": null,
    })
}

/// The order id BACKEND_API 1.2 writes as its example: position 7 of a version 1 whose fee is 200 ppm and maker share 0
/// (OLO_INDEXING 1.4: `pos | makerBps << 206 | feePpm << 220 | version << 240`).
const ORDER_ID: &str = "0x0001000c80000000000000000000000000000000000000000000000000000007";

/// Spec: BACKEND_API 1.2 (an `orderId` is `pos | tag << 206`, written `0x` and 64 lowercase hex digits, [`ORDER_ID`]),
/// 4.3 (`openOrders` and `allOrders`: `{ asOfBlock, orders, next }`; an order's `orderId` (null for a sub-order),
/// `marketId`, `version`, `kind`, `pos`, `slot`, `index`, `side`, `price`, `tick`, `origQty`, `executedQty`, `status`,
/// `claimable`, `time`, `closedTime`, `tx`, `maker`, `flipPending`, `orderListId`); 1.1 (an unknown enumeration value
/// is accepted)
#[test]
fn orders_read_every_field_and_unknown_values() {
    let pool = json!({
        "orderId": ORDER_ID, "marketId": 4, "version": 1, "kind": "pool", "pos": 7, "slot": null, "index": null,
        "side": "BUY", "type": "LIMIT", "timeInForce": "GTC", "price": "2499.900000000000000000",
        "tick": 26_249_990, "origQty": "1500", "executedQty": "500", "status": "PARTIALLY_FILLED",
        "claimable": "500", "time": 1_699_999_000_000_u64, "closedTime": null, "tx": format!("0x{:064x}", 8),
        "maker": format!("0x{:040x}", 0xc), "flipPending": false, "orderListId": null,
    });
    let body = json!({ "asOfBlock": 586, "orders": [pool, sub_order()], "next": "opaque" });
    let read = Orders::read(&body).unwrap();
    assert_eq!(
        (read.as_of_block, read.next.as_deref()),
        (586, Some("opaque"))
    );
    let open = &read.orders[0];
    assert_eq!(
        (open.order_id, open.kind.clone(), open.pos, open.side),
        (
            Some(U256::from(7u8) | (U256::from(200u8) << 220) | (U256::from(1u8) << 240)),
            OrderKind::Pool,
            Some(Pos(7)),
            Side::Buy
        )
    );
    assert_eq!(
        (open.status.clone(), open.executed_qty, open.claimable),
        (
            OrderStatus::PartiallyFilled,
            U256::from(500u16),
            U256::from(500u16)
        )
    );
    assert_eq!(
        read.orders[1],
        Order {
            order_id: None,
            market_id: MarketId(4),
            version: VersionNo(2),
            kind: OrderKind::Batch,
            pos: None,
            slot: Some(Slot(7)),
            index: Some(3),
            side: Side::Sell,
            price: None,
            tick: Tick(4_200),
            orig_qty: Some(U256::from(300u16)),
            executed_qty: U256::from(300u16),
            status: OrderStatus::Filled,
            claimable: U256::ZERO,
            time: 1_699_000_000_000,
            closed_time: Some(1_699_000_600_000),
            tx: b256!("0000000000000000000000000000000000000000000000000000000000000005"),
            maker: address!("000000000000000000000000000000000000000c"),
            flip_pending: false,
            order_list_id: None,
        }
    );
    assert_eq!(Orders::read(&grown(&body, &["orders"])).unwrap(), read);
    let mut later = sub_order();
    later["status"] = json!("EXPIRED_IN_MATCH");
    later["kind"] = json!("routed");
    let later = Order::read(&later).unwrap();
    assert_eq!(later.status, OrderStatus::Other("EXPIRED_IN_MATCH".into()));
    assert_eq!(later.kind, OrderKind::Other("routed".into()));
    let mut no_side = sub_order();
    no_side["side"] = json!("BOTH");
    assert_eq!(Order::read(&no_side).unwrap_err().field, "side");
    for field in sub_order().as_object().unwrap().keys() {
        // Always `LIMIT` and `GTC`: no field of the typed order.
        if !["type", "timeInForce"].contains(&field.as_str()) {
            refused_without(&sub_order(), field, Order::read);
        }
    }
    // An id in any other form is none of the API's.
    let bare = "0001000c80000000000000000000000000000000000000000000000000000007";
    for id in ["7", "0x7", bare] {
        let mut wrong = sub_order();
        wrong["orderId"] = json!(id);
        assert_eq!(Order::read(&wrong).unwrap_err().field, "orderId", "{id}");
    }
}

/// Spec: BACKEND_API 4.3 (an order's `origQty`, its filled total and the amount it holds open, null for a closed order
/// whose closing row the indexing service no longer holds; `maker`, the wallet or one of its Broker clones;
/// `flipPending`, false for no Flip to Make leg; `orderListId`, `"<clone>:<pairId>"`, null for an order of no pair;
/// `closedTime`, null while the order is open)
#[test]
fn an_orders_maker_flip_state_pair_and_close_are_read() {
    let mut leg = sub_order();
    leg["maker"] = json!(format!("0x{:040x}", 0xc1));
    leg["flipPending"] = json!(true);
    leg["orderListId"] = json!(format!("0x{:040x}:7", 0xc1));
    leg["closedTime"] = json!(null);
    let leg = Order::read(&leg).unwrap();
    assert_eq!(
        (leg.maker, leg.flip_pending, leg.order_list_id.as_deref()),
        (
            address!("00000000000000000000000000000000000000c1"),
            true,
            Some("0x00000000000000000000000000000000000000c1:7")
        )
    );
    assert_eq!(leg.closed_time, None);
    let mut unknown = sub_order();
    unknown["origQty"] = json!(null);
    assert_eq!(Order::read(&unknown).unwrap().orig_qty, None);
    let mut not_an_address = sub_order();
    not_an_address["maker"] = json!("clone");
    assert_eq!(Order::read(&not_an_address).unwrap_err().field, "maker");
}

/// Spec: BACKEND_API 1.2 ("An order's name": `{ kind, version, pos, slot, index }`, `kind` `pool`, a position; `batch`,
/// a slot and an index; `slot`, a slot alone; a field its kind does not have null), 1.1 (a kind this version does not
/// know is accepted, and names no order the SDK can cancel or claim)
#[test]
fn an_orders_name_is_the_order_an_intent_names() {
    let name = |kind: &str, pos: Value, slot: Value, index: Value| {
        let name = json!({ "kind": kind, "version": 3, "pos": pos, "slot": slot, "index": index });
        OrderName::read(&name).unwrap().order()
    };
    let null = Value::Null;
    let version = VersionNo(3);
    assert_eq!(
        name("pool", json!(9), null.clone(), null.clone()),
        Some(OrderRef::Pool {
            version,
            pos: Pos(9)
        })
    );
    assert_eq!(
        name("batch", null.clone(), json!(4), json!(2)),
        Some(OrderRef::Batch {
            version,
            slot: Slot(4),
            index: 2
        })
    );
    assert_eq!(
        name("slot", null.clone(), json!(4), null.clone()),
        Some(OrderRef::Slot {
            version,
            slot: Slot(4)
        })
    );
    assert_eq!(name("routed", null.clone(), json!(4), json!(2)), None);
    // A name that lacks what its kind is named by is no order's.
    assert_eq!(name("pool", null.clone(), json!(4), json!(2)), None);
    assert_eq!(name("batch", json!(9), json!(4), null), None);
    let whole = json!({ "kind": "pool", "version": 3, "pos": 9, "slot": null, "index": null });
    for field in ["kind", "version", "pos", "slot", "index"] {
        refused_without(&whole, field, OrderName::read);
    }
}

/// Spec: BACKEND_API 4.3 (`myTrades`: `{ asOfBlock, trades, next }`; a fill of the wallet's order `{ id, isMaker: true,
/// isBuyer, marketId, price, tick, base, quote, rebate, time, tx, order, orderListId, version }`, `order` the order's
/// name, 1.2, `orderListId` its Flip to Make pair, null for an order of none; a take of its own `{ id, isMaker: false,
/// isBuyer, marketId, averagePrice, firstPrice, firstTick, lastPrice, lastTick, base, quote, fee, time, tx, version }`;
/// `version` the market's version it filled). A service from before `orderListId` writes none of it, which reads as null
/// does.
#[test]
fn my_trades_read_both_row_shapes() {
    let fill = json!({
        "id": "586.3.1", "isMaker": true, "isBuyer": false, "marketId": 4, "price": null, "tick": 4_200,
        "base": "100", "quote": "42", "rebate": "1", "time": 1_699_000_300_000_u64, "tx": format!("0x{:064x}", 7),
        "order": { "kind": "batch", "version": 2, "pos": null, "slot": 7, "index": 3 }, "version": 2,
        "orderListId": format!("0x{:040x}:7", 0xc1),
    });
    let take = json!({
        "id": "585.2", "isMaker": false, "isBuyer": true, "marketId": 4, "averagePrice": "0.420000000000000000",
        "firstPrice": "0.419000000000000000", "firstTick": 4_190, "lastPrice": "0.421000000000000000",
        "lastTick": 4_210, "base": "1000", "quote": "420", "fee": "2", "time": 1_699_000_200_000_u64,
        "tx": format!("0x{:064x}", 6), "version": 1,
    });
    let body = json!({ "asOfBlock": 586, "trades": [fill, take], "next": null });
    let read = MyTrades::read(&body).unwrap();
    assert_eq!(read.next, None);
    let tx = |n: u8| B256::with_last_byte(n);
    assert_eq!(
        read.trades,
        [
            MyTrade::Fill(MakerFill {
                id: "586.3.1".into(),
                is_buyer: false,
                market_id: MarketId(4),
                price: None,
                tick: Tick(4_200),
                base: U256::from(100u8),
                quote: U256::from(42u8),
                rebate: U256::from(1u8),
                time: 1_699_000_300_000,
                tx: tx(7),
                order: OrderName {
                    kind: OrderKind::Batch,
                    version: VersionNo(2),
                    pos: None,
                    slot: Some(Slot(7)),
                    index: Some(3),
                },
                version: VersionNo(2),
                order_list_id: Some("0x00000000000000000000000000000000000000c1:7".into()),
            }),
            MyTrade::Take(OwnTake {
                id: "585.2".into(),
                is_buyer: true,
                market_id: MarketId(4),
                average_price: Some("0.420000000000000000".into()),
                first_price: Some("0.419000000000000000".into()),
                first_tick: Tick(4_190),
                last_price: Some("0.421000000000000000".into()),
                last_tick: Tick(4_210),
                base: U256::from(1000u16),
                quote: U256::from(420u16),
                fee: U256::from(2u8),
                time: 1_699_000_200_000,
                tx: tx(6),
                version: VersionNo(1),
            }),
        ]
    );
    assert_eq!(MyTrades::read(&grown(&body, &["trades"])).unwrap(), read);
    for row in body["trades"].as_array().unwrap() {
        for field in row.as_object().unwrap().keys() {
            if field != "orderListId" {
                refused_without(row, field, MyTrade::read);
            }
        }
    }
    let of_no_pair = |mut fill: Value| {
        let row = fill.as_object_mut().unwrap();
        row.insert("orderListId".into(), Value::Null);
        let null = MyTrade::read(&fill).unwrap();
        fill.as_object_mut().unwrap().remove("orderListId");
        (null, MyTrade::read(&fill).unwrap())
    };
    let (null, missing) = of_no_pair(body["trades"][0].clone());
    assert_eq!(null, missing);
    assert!(matches!(null, MyTrade::Fill(fill) if fill.order_list_id.is_none()));
}

/// A Broker clone with a FlipStrategy and one delegate's seat, allowed in market 4, refused in market 5.
fn clone_row() -> Value {
    json!({
        "clone": format!("0x{:040x}", 0xd1), "paused": true, "createdTime": 1_699_000_000_000_u64, "homeMarketId": 4,
        "strategy": { "address": format!("0x{:040x}", 0xd2), "enabled": true, "minEligibleFilled": "5000" },
        "delegates": [{
            "who": format!("0x{:040x}", 0xd3), "expiry": 1_800_000_000_000_u64, "actions": 13, "allMarkets": false,
            "retired": false, "markets": { "4": true, "5": false },
        }],
    })
}

/// Spec: BACKEND_API 5.3 (`brokers`: `{ view, asOfBlock, brokers, next }`; each clone `clone`, `paused`, `createdTime`,
/// `homeMarketId` (null before its first order), `strategy` `{ address, enabled, minEligibleFilled }` or null, and
/// `delegates`, each `{ who, expiry, actions, allMarkets, retired, markets }`, `markets` `{ "<marketId>": bool }`; a
/// seat that never ends has the `expiry` `18446744073709551615`), 1.2 (times in unix milliseconds, amounts in wei)
#[test]
fn broker_clones_read_with_their_strategies_and_seats() {
    let body = json!({ "view": view(), "asOfBlock": 586, "brokers": [clone_row()], "next": null });
    let read = Viewed::read(&body, Brokers::read).unwrap();
    assert_eq!(read.view.block, 587);
    assert_eq!(read.value.as_of_block, 586);
    assert_eq!(
        read.value.brokers,
        [Broker {
            clone: address!("00000000000000000000000000000000000000d1"),
            paused: true,
            created_time: 1_699_000_000_000,
            home_market_id: Some(MarketId(4)),
            strategy: Some(FlipStrategy {
                address: address!("00000000000000000000000000000000000000d2"),
                enabled: true,
                min_eligible_filled: U256::from(5_000u16),
            }),
            delegates: vec![Delegate {
                who: address!("00000000000000000000000000000000000000d3"),
                expiry: 1_800_000_000_000,
                actions: 13,
                all_markets: false,
                retired: false,
                markets: BTreeMap::from([(MarketId(4), true), (MarketId(5), false)]),
            }],
        }]
    );
    let wider = grown(&body, &["brokers"]);
    assert_eq!(Viewed::read(&wider, Brokers::read).unwrap(), read);
    let mut bare = clone_row();
    bare["homeMarketId"] = json!(null);
    bare["strategy"] = json!(null);
    let bare = Broker::read(&bare).unwrap();
    assert_eq!((bare.home_market_id, bare.strategy), (None, None));
    refused_without(&clone_row(), "strategy", Broker::read);
    let mut forever = clone_row()["delegates"][0].clone();
    forever["expiry"] = json!(18_446_744_073_709_551_615_u64);
    assert_eq!(Delegate::read(&forever).unwrap().expiry, u64::MAX);
    refused_without(&clone_row()["delegates"][0], "expiry", Delegate::read);
    let mut market = clone_row()["delegates"][0].clone();
    market["markets"] = json!({ "four": true });
    assert_eq!(Delegate::read(&market).unwrap_err().field, "markets");
}

/// Spec: BACKEND_API 5.3 (`brokers`' `next`: the `after` of the next page, a clone's address, or null when no clone
/// follows). A service from before the pages writes no `next` and answers every clone at once: its answer is the last
/// page
#[test]
fn a_page_of_clones_reads_its_next() {
    let next = |next: Option<Value>| {
        let mut page = json!({ "asOfBlock": 586, "brokers": [] });
        if let Some(next) = next {
            page["next"] = next;
        }
        Brokers::read(&page).map(|page| page.next)
    };
    let clone = address!("00000000000000000000000000000000000000d1");
    let written = json!("0x00000000000000000000000000000000000000d1");
    assert_eq!(next(Some(written)), Ok(Some(clone)));
    assert_eq!(next(Some(json!(null))), Ok(None));
    assert_eq!(next(None), Ok(None));
    for wrong in [json!("d1"), json!(209)] {
        assert_eq!(next(Some(wrong)).unwrap_err().field, "next");
    }
}
