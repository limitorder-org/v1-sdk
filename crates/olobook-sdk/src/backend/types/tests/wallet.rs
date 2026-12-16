//! A wallet's account, orders, trades and Broker clones read from bodies written by hand from BACKEND_API 4.3, 5.1 and
//! 5.3 (its history and Flip to Make pairs in `history.rs`, its rebates in `rebates.rs`).

use alloy_primitives::{U256, address, b256};
use olobook_core::protocol::ids::{MarketId, Pos, Slot, Tick, TokenId, VersionNo};
use olobook_core::protocol::intent::Side;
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

/// WETH's row: its native balance, a clone's allowance and a router's the providers did not agree on, and the wallet's
/// and a clone's parts, the clone's book balance not current.
fn weth_row() -> Value {
    json!({
        "tokenId": 2, "token": format!("0x{:040x}", 0xaa), "symbol": "WETH",
        "wallet": anchored("5000"), "native": anchored("70"),
        "book": "100", "claimable": "0", "locked": "1500", "internal": null, "flipPending": "40",
        "accounts": [
            { "address": format!("0x{:040x}", 0xc), "book": "100", "claimable": "0" },
            { "address": format!("0x{:040x}", 0xc1), "book": null, "claimable": "0" },
        ],
        "allowances": { "book": anchored("0"), "router": null,
                        "clones": { format!("0x{:040x}", 0xc1): anchored("9") } },
    })
}

/// Spec: BACKEND_API 5.1 (`account`: `{ view, address, asOfBlock, balances }`; a row's `tokenId`, `token`, `symbol`,
/// `wallet` `{ amount, block, hash }` or null without agreement, WETH's row alone with `native`, `book`, `claimable`,
/// `locked`, `internal`, `flipPending` (null where the indexing service says null), `accounts`
/// `[{ address, book, claimable }]` (`book` null when not current), and `allowances` `{ book, router, clones }`); 1.1
/// (`flipPending`, which a backend that predates it leaves out)
#[test]
fn an_account_reads_every_row_field() {
    let other = json!({
        "tokenId": 3, "token": format!("0x{:040x}", 0xbb), "symbol": null, "wallet": null,
        "book": "0", "claimable": "0", "locked": "0", "internal": "0",
        "allowances": { "book": null, "router": null, "clones": {} },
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
            claimable: Some(U256::ZERO),
            locked: Some(U256::from(1500u16)),
            internal: None,
            flip_pending: Some(U256::from(40u8)),
            accounts: Some(vec![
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
            ]),
            allowances: Allowances {
                book: Some(at_586(0)),
                router: None,
                clones: BTreeMap::from([(
                    address!("00000000000000000000000000000000000000c1"),
                    Some(at_586(9))
                )]),
            },
        }
    );
    // No `native` on another token's row; its wallet balance without agreement; no `flipPending`, as from a backend
    // that predates it, and null where the indexing service says null.
    assert_eq!(
        (
            account.balances[1].native,
            account.balances[1].wallet,
            account.balances[1].flip_pending
        ),
        (None, None, None)
    );
    let mut unknown = weth_row();
    unknown["flipPending"] = Value::Null;
    assert_eq!(Balance::read(&unknown).unwrap().flip_pending, None);
    assert_eq!(
        Account::read(&grown(&body, &["balances"])).unwrap(),
        account
    );
    refused_without(&weth_row(), "allowances", Balance::read);
    refused_without(&weth_row()["accounts"][0], "claimable", AccountPart::read);
    let mut keyed = weth_row();
    keyed["allowances"]["clones"] = json!({ "not an address": null });
    assert_eq!(Balance::read(&keyed).unwrap_err().field, "clones");
}

/// Spec: BACKEND_API 5.1 (`accounts`: `[]` for a token the indexing service does not list), 1.1 (`v1` grows: a backend
/// that predates `accounts` leaves it out)
#[test]
fn a_rows_accounts_are_none_where_a_backend_leaves_them_out() {
    for (accounts, expected) in [
        (Some(json!([])), Some(vec![])),
        (Some(json!(null)), None),
        (None, None),
    ] {
        let mut row = weth_row();
        let object = row.as_object_mut().unwrap();
        object.remove("accounts");
        if let Some(accounts) = accounts {
            object.insert("accounts".into(), accounts);
        }
        assert_eq!(Balance::read(&row).unwrap().accounts, expected);
    }
}

/// A batch sub-order, closed: no order id, no position (BACKEND_API 4.3).
fn sub_order() -> Value {
    json!({
        "orderId": null, "marketId": 4, "version": 2, "kind": "batch", "pos": null, "slot": 7, "index": 3,
        "side": "SELL", "type": "LIMIT", "timeInForce": "GTC", "price": null, "tick": 4_200,
        "origQty": "300", "executedQty": "300", "status": "FILLED", "claimable": "0",
        "time": 1_699_000_000_000_u64, "updateTime": 1_699_000_600_000_u64, "tx": format!("0x{:064x}", 5),
    })
}

/// Spec: BACKEND_API 4.3 (`openOrders` and `allOrders`: `{ asOfBlock, orders, next }`; an order's `orderId` (null for a
/// sub-order), `marketId`, `version`, `kind`, `pos`, `slot`, `index`, `side`, `price`, `tick`, `origQty`,
/// `executedQty`, `status`, `claimable`, `time`, `updateTime`, `tx`); 1.1 (an unknown enumeration value is accepted)
#[test]
fn orders_read_every_field_and_unknown_values() {
    let pool = json!({
        "orderId": "1", "marketId": 4, "version": 2, "kind": "pool", "pos": 1, "slot": null, "index": null,
        "side": "BUY", "type": "LIMIT", "timeInForce": "GTC", "price": "2499.900000000000000000",
        "tick": 26_249_990, "origQty": "1500", "executedQty": "500", "status": "PARTIALLY_FILLED",
        "claimable": "500", "time": 1_699_999_000_000_u64, "updateTime": 1_699_999_000_000_u64,
        "tx": format!("0x{:064x}", 8),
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
            Some(U256::from(1u8)),
            OrderKind::Pool,
            Some(Pos(1)),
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
            update_time: 1_699_000_600_000,
            tx: b256!("0000000000000000000000000000000000000000000000000000000000000005"),
            maker: None,
            flip_pending: None,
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
    refused_without(&sub_order(), "updateTime", Order::read);
}

/// Spec: BACKEND_API 4.3 (an order's `origQty`, its filled total and the amount it holds open, null for a closed order
/// whose closing row the indexing service no longer holds; `maker`, the wallet or one of its Broker clones;
/// `flipPending`, false for no Flip to Make leg; `orderListId`, `"<clone>:<pairId>"`, null for an order of no pair),
/// 1.1 (`v1` grows: a backend that predates `maker`, `flipPending` and `orderListId` leaves them out)
#[test]
fn an_orders_maker_flip_state_and_pair_are_read() {
    let mut leg = sub_order();
    leg["maker"] = json!(format!("0x{:040x}", 0xc1));
    leg["flipPending"] = json!(true);
    leg["orderListId"] = json!(format!("0x{:040x}:7", 0xc1));
    let leg = Order::read(&leg).unwrap();
    assert_eq!(
        (leg.maker, leg.flip_pending, leg.order_list_id.as_deref()),
        (
            Some(address!("00000000000000000000000000000000000000c1")),
            Some(true),
            Some("0x00000000000000000000000000000000000000c1:7")
        )
    );
    let mut alone = sub_order();
    alone["maker"] = json!(format!("0x{:040x}", 0xc));
    alone["flipPending"] = json!(false);
    alone["orderListId"] = json!(null);
    let alone = Order::read(&alone).unwrap();
    assert_eq!(
        (alone.maker, alone.flip_pending, alone.order_list_id),
        (
            Some(address!("000000000000000000000000000000000000000c")),
            Some(false),
            None
        )
    );
    let mut nulls = sub_order();
    nulls["maker"] = json!(null);
    nulls["flipPending"] = json!(null);
    let nulls = Order::read(&nulls).unwrap();
    assert_eq!((nulls.maker, nulls.flip_pending), (None, None));
    let mut unknown = sub_order();
    unknown["origQty"] = json!(null);
    assert_eq!(Order::read(&unknown).unwrap().orig_qty, None);
    refused_without(&sub_order(), "origQty", Order::read);
    let mut not_an_address = sub_order();
    not_an_address["maker"] = json!("clone");
    assert_eq!(Order::read(&not_an_address).unwrap_err().field, "maker");
}

/// Spec: BACKEND_API 4.3 (`myTrades`: `{ asOfBlock, trades, next }`; a fill of the wallet's order `{ id, isMaker: true,
/// isBuyer, marketId, price, tick, base, quote, rebate, time, tx, order: { kind, pos, slot, index } }`; a take of its
/// own `{ id, isMaker: false, isBuyer, marketId, averagePrice, firstPrice, firstTick, lastPrice, lastTick, base,
/// quote, fee, time, tx }`; each with `version`, the market's version it filled, none where a backend that predates it
/// leaves it out, 1.1)
#[test]
fn my_trades_read_both_row_shapes() {
    let fill = json!({
        "id": "586.3.1", "isMaker": true, "isBuyer": false, "marketId": 4, "price": null, "tick": 4_200,
        "base": "100", "quote": "42", "rebate": "1", "time": 1_699_000_300_000_u64, "tx": format!("0x{:064x}", 7),
        "order": { "kind": "batch", "pos": null, "slot": 7, "index": 3 },
    });
    let take = json!({
        "id": "585.2", "isMaker": false, "isBuyer": true, "marketId": 4, "averagePrice": "0.420000000000000000",
        "firstPrice": "0.419000000000000000", "firstTick": 4_190, "lastPrice": "0.421000000000000000",
        "lastTick": 4_210, "base": "1000", "quote": "420", "fee": "2", "time": 1_699_000_200_000_u64,
        "tx": format!("0x{:064x}", 6),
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
                order: FilledOrder {
                    kind: OrderKind::Batch,
                    pos: None,
                    slot: Some(Slot(7)),
                    index: Some(3),
                },
                version: None,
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
                version: None,
            }),
        ]
    );
    assert_eq!(MyTrades::read(&grown(&body, &["trades"])).unwrap(), read);
    for (version, expected) in [(json!(2), Some(VersionNo(2))), (json!(null), None)] {
        for row in body["trades"].as_array().unwrap() {
            let mut row = row.clone();
            row["version"] = version.clone();
            let got = match MyTrade::read(&row).unwrap() {
                MyTrade::Fill(f) => f.version,
                MyTrade::Take(t) => t.version,
            };
            assert_eq!(got, expected);
        }
    }
    refused_without(&body["trades"][0], "order", MyTrade::read);
    refused_without(&body["trades"][1], "fee", MyTrade::read);
}

/// A Broker clone with a FlipStrategy and one delegate's seat, allowed in market 4, refused in market 5, with an inflow
/// allowance of 0xaa.
fn clone_row() -> Value {
    json!({
        "clone": format!("0x{:040x}", 0xd1), "paused": true, "createdTime": 1_699_000_000_000_u64, "homeMarketId": 4,
        "strategy": { "address": format!("0x{:040x}", 0xd2), "enabled": true, "minEligibleFilled": "5000" },
        "delegates": [{
            "who": format!("0x{:040x}", 0xd3), "expiry": 1_800_000_000_000_u64, "actions": 13, "allMarkets": false,
            "retired": false, "markets": { "4": true, "5": false },
            "inflow": { format!("0x{:040x}", 0xaa): { "remaining": "700", "set": true } },
        }],
    })
}

/// Spec: BACKEND_API 5.3 (`brokers`: `{ view, asOfBlock, brokers }`; each clone `clone`, `paused`, `createdTime`,
/// `homeMarketId` (null before its first order), `strategy` `{ address, enabled, minEligibleFilled }` or null, and
/// `delegates`, each `{ who, expiry, actions, allMarkets, retired, markets, inflow }`, `markets` `{ "<marketId>": bool }`
/// and `inflow` `{ "<token>": { remaining, set } }`), 1.2 (times in unix milliseconds, amounts in wei)
#[test]
fn broker_clones_read_with_their_strategies_and_seats() {
    let body = json!({ "view": view(), "asOfBlock": 586, "brokers": [clone_row()] });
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
                inflow: BTreeMap::from([(
                    address!("00000000000000000000000000000000000000aa"),
                    Inflow {
                        remaining: U256::from(700u16),
                        set: true,
                    },
                )]),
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
    refused_without(&clone_row()["delegates"][0], "inflow", Delegate::read);
    let mut market = clone_row()["delegates"][0].clone();
    market["markets"] = json!({ "four": true });
    assert_eq!(Delegate::read(&market).unwrap_err().field, "markets");
    let mut token = clone_row()["delegates"][0].clone();
    token["inflow"] = json!({ format!("0x{:040X}", 0xaa): { "remaining": "1", "set": false } });
    assert_eq!(Delegate::read(&token).unwrap_err().field, "inflow");
}
