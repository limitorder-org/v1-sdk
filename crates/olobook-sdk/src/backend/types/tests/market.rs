//! The listing's settings (BACKEND_API 1.3), a book's JIT levels and a level's orders (BACKEND_API 2), read from bodies
//! written by hand from the document.

use alloy_primitives::{U256, address};
use olobook_core::protocol::ids::{MarketId, Pos, Slot, Tick, VersionNo};
use serde_json::{Value, json};

use super::super::*;
use super::{grown, market, refused_without, view};

/// `body` with `field` set to `value`, or without it for none.
fn with(body: &Value, field: &str, value: Option<Value>) -> Value {
    let mut body = body.clone();
    let object = body.as_object_mut().unwrap();
    match value {
        Some(v) => object.insert(field.to_owned(), v),
        None => object.remove(field),
    };
    body
}

/// Spec: BACKEND_API 1.3 (`exchangeInfo`'s `listing`, `{ fee, feeFloorPpm, makerBps, pairs }`: the listing fee in native
/// wei, the global fee floor and default maker share, and the pairs with their own, `[{ token0, token1, feeFloorPpm,
/// makerBps }]`, each value null where the pair sets none; null when the view holds no book settings)
#[test]
fn exchange_info_reads_its_listing_settings() {
    let listing = json!({ "fee": "10000000000000000", "feeFloorPpm": 100, "makerBps": 5000, "pairs": [
        { "token0": format!("0x{:040x}", 0xaa), "token1": format!("0x{:040x}", 0xbb), "feeFloorPpm": 300,
          "makerBps": null },
    ] });
    let body = json!({ "view": view(), "listing": listing, "markets": [market()] });
    let read = Viewed::read(&body, ExchangeInfo::read).unwrap();
    assert_eq!(read.value.markets.len(), 1);
    assert_eq!(
        read.value.listing,
        Some(Listing {
            fee: U256::from(10_000_000_000_000_000u64),
            fee_floor_ppm: 100,
            maker_bps: 5000,
            pairs: vec![ListingPair {
                token0: address!("00000000000000000000000000000000000000aa"),
                token1: address!("00000000000000000000000000000000000000bb"),
                fee_floor_ppm: Some(300),
                maker_bps: None,
            }],
        })
    );
    let wider = grown(&body, &["markets"]);
    assert_eq!(Viewed::read(&wider, ExchangeInfo::read).unwrap(), read);
    let none = with(&body, "listing", Some(json!(null)));
    assert_eq!(ExchangeInfo::read(&none).unwrap().listing, None);
    refused_without(&body, "listing", ExchangeInfo::read);
    let mut no_pairs = body.clone();
    no_pairs["listing"].as_object_mut().unwrap().remove("pairs");
    assert_eq!(ExchangeInfo::read(&no_pairs).unwrap_err().field, "pairs");
}

/// Spec: BACKEND_API 1.3 (`exchangeInfo`'s `next`: the `after` of the next page, a market id, or null when no market
/// follows), 2 (the tickers' lists page as it does). A service from before the pages writes no `next` and answers every
/// market at once: its answer is the last page
#[test]
fn a_page_of_markets_reads_its_next() {
    let markets = json!({ "view": view(), "listing": null, "markets": [], "next": 7 });
    let tickers = json!({ "view": view(), "tickers": [], "next": 7 });
    let next = |next: Option<Value>| {
        let markets = with(&markets, "next", next.clone());
        let tickers = with(&tickers, "next", next);
        let read = ExchangeInfo::read(&markets).map(|page| page.next);
        let days = Ticker24h::read_all(&tickers).map(|page| page.next);
        let prices = TickerPrice::read_all(&tickers).map(|page| page.next);
        assert_eq!((&days, &prices), (&read, &read));
        read
    };
    assert_eq!(next(Some(json!(7))), Ok(Some(MarketId(7))));
    assert_eq!(next(Some(json!(null))), Ok(None));
    assert_eq!(next(None), Ok(None));
    for wrong in [json!("7"), json!(-1), json!(1_u64 << 32)] {
        assert_eq!(next(Some(wrong)).unwrap_err().field, "next");
    }
}

/// Spec: BACKEND_API 2 (`depth`'s `jitBids` and `jitAsks`, levels as `bids`', the JIT orders of the market's Flip to
/// Make pairs; `@depth`'s messages carry them too, 6)
#[test]
fn depth_reads_its_jit_levels_apart() {
    let level = json!(["2500.100000000000000000", 26_250_010, "300"]);
    let body = json!({ "bids": [], "asks": [], "jitBids": [], "jitAsks": [level] });
    let depth = Depth::read(&body).unwrap();
    assert_eq!((depth.bids.len(), depth.asks.len()), (0, 0));
    assert_eq!(depth.jit_bids, []);
    assert_eq!(
        depth.jit_asks,
        [Level {
            price: Some("2500.100000000000000000".into()),
            tick: Tick(26_250_010),
            base: U256::from(300u16),
            orders: None,
        }]
    );
    let wrong = with(&body, "jitAsks", Some(json!([["2500.1", 26_250_010]])));
    assert_eq!(Depth::read(&wrong).unwrap_err().field, "level");
}

/// Spec: BACKEND_API 2 ("A level's orders": with `orders=true` a level is `[price, tick, baseAmount, orders]`; a level of
/// `bids` or `asks` holds its resting orders, `{ marketId, version, kind, pos, slot, index, maker, owner, quantity }`,
/// `kind`, `pos`, `slot` and `index` as an order's (4.3); a JIT level its JIT orders, `{ marketId, maker, owner,
/// orderListId, quantity }`)
#[test]
fn a_levels_orders_read_as_its_side_holds_them() {
    let pool = json!({ "marketId": 1, "version": 2, "kind": "pool", "pos": 5, "slot": null, "index": null,
                       "maker": format!("0x{:040x}", 0xdd), "owner": format!("0x{:040x}", 0xd0), "quantity": "7" });
    let sub = json!({ "marketId": 1, "version": 2, "kind": "batch", "pos": null, "slot": 9, "index": 1,
                      "maker": format!("0x{:040x}", 0xd0), "owner": format!("0x{:040x}", 0xd0), "quantity": "3" });
    let jit = json!({ "marketId": 1, "maker": format!("0x{:040x}", 0xee), "owner": format!("0x{:040x}", 0xd0),
                      "orderListId": format!("0x{:040x}:4", 0xee), "quantity": "2" });
    let body = json!({
        "bids": [["2499.900000000000000000", 26_249_990, "10", [pool.clone(), sub]]], "asks": [],
        "jitBids": [], "jitAsks": [["2500.100000000000000000", 26_250_010, "2", [jit.clone()]]],
    });
    let depth = Depth::read(&body).unwrap();
    let orders = depth.bids[0].orders.as_ref().unwrap();
    assert_eq!(
        orders[0],
        BookOrder {
            market_id: MarketId(1),
            version: VersionNo(2),
            kind: OrderKind::Pool,
            pos: Some(Pos(5)),
            slot: None,
            index: None,
            maker: address!("00000000000000000000000000000000000000dd"),
            owner: address!("00000000000000000000000000000000000000d0"),
            quantity: U256::from(7u8),
        }
    );
    assert_eq!(
        (orders[1].kind.clone(), orders[1].slot, orders[1].index),
        (OrderKind::Batch, Some(Slot(9)), Some(1))
    );
    assert_eq!(
        depth.jit_asks[0].orders,
        Some(vec![JitOrder {
            market_id: MarketId(1),
            maker: address!("00000000000000000000000000000000000000ee"),
            owner: address!("00000000000000000000000000000000000000d0"),
            order_list_id: "0x00000000000000000000000000000000000000ee:4".into(),
            quantity: U256::from(2u8),
        }])
    );
    let unowned = with(&pool, "owner", None);
    let level = json!(["2499.900000000000000000", 26_249_990, "7", [unowned]]);
    assert_eq!(Level::read(&level).unwrap_err().field, "owner");
    let level = json!([
        "2500.100000000000000000",
        26_250_010,
        "2",
        [with(&jit, "orderListId", None)]
    ]);
    assert_eq!(Level::read_jit(&level).unwrap_err().field, "orderListId");
    let level = json!(["2500.100000000000000000", 26_250_010, "2", "not a list"]);
    assert_eq!(Level::read(&level).unwrap_err().field, "orders");
}
