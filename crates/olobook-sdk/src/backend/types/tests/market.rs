//! The market data's fields `v1` added after its first backends (BACKEND_API 1.1), read from bodies written by hand
//! from 1.3 and 2: each read where given, none where null, and none where a backend that predates it leaves it out.

use alloy_primitives::{U256, address};
use olobook_core::protocol::ids::{Tick, TokenId, VersionNo};
use serde_json::{Value, json};

use super::super::*;
use super::{grown, market, view};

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

/// Spec: BACKEND_API 1.3 (a market's `base` and `quote` with `tokenId`, the book's registry id, and `name`, null when
/// unreadable, IS SYNC 5.3; `versions`, every version oldest first, `{ version, feePpm, makerBps, time }`; `listedTime`,
/// the block time of its listing), 1.1 (none where a backend that predates them leaves them out)
#[test]
fn a_markets_tokens_and_versions_read_where_given() {
    let base = market()["base"].clone();
    let named = with(
        &with(&base, "tokenId", Some(json!(9))),
        "name",
        Some(json!("Wrapped Ether")),
    );
    let token = Token::read(&named).unwrap();
    assert_eq!(
        (token.token_id, token.name.as_deref()),
        (Some(TokenId(9)), Some("Wrapped Ether"))
    );
    let unnamed = with(
        &with(&base, "tokenId", Some(json!(9))),
        "name",
        Some(json!(null)),
    );
    assert_eq!(Token::read(&unnamed).unwrap().name, None);
    let token = Token::read(&base).unwrap();
    assert_eq!((token.token_id, token.name), (None, None));
    let bad = with(&base, "tokenId", Some(json!("9")));
    assert_eq!(Token::read(&bad).unwrap_err().field, "tokenId");

    let versions = json!([
        { "version": 1, "feePpm": 3000, "makerBps": 5000, "time": 1_699_000_000_000_u64 },
        { "version": 2, "feePpm": 2500, "makerBps": 5000, "time": 1_699_500_000_000_u64 },
    ]);
    let listed = with(
        &with(&market(), "versions", Some(versions)),
        "listedTime",
        Some(json!(1_699_000_000_000_u64)),
    );
    let m = Market::read(&listed).unwrap();
    assert_eq!(m.listed_time, Some(1_699_000_000_000));
    assert_eq!(
        m.versions.unwrap()[1],
        MarketVersion {
            version: VersionNo(2),
            fee_ppm: 2500,
            maker_bps: 5000,
            time: 1_699_500_000_000
        }
    );
    let null = with(
        &with(&market(), "versions", Some(json!(null))),
        "listedTime",
        Some(json!(null)),
    );
    let m = Market::read(&null).unwrap();
    assert_eq!((m.versions, m.listed_time), (None, None));
    let short = with(
        &market(),
        "versions",
        Some(json!([{ "version": 1, "feePpm": 3000, "makerBps": 5000 }])),
    );
    assert_eq!(Market::read(&short).unwrap_err().field, "time");
}

/// Spec: BACKEND_API 1.3 (`exchangeInfo`'s `listing`, `{ fee, feeFloorPpm, makerBps, pairs }`: the listing fee in native
/// wei, the global fee floor and default maker share, and the pairs with their own, `[{ token0, token1, feeFloorPpm,
/// makerBps }]`, each value null where the pair sets none), 1.1 (none where a backend leaves it out)
#[test]
fn exchange_info_reads_its_listing_settings_where_given() {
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
    for absent in [Some(json!(null)), None] {
        let older = with(&body, "listing", absent);
        assert_eq!(ExchangeInfo::read(&older).unwrap().listing, None);
    }
    let mut no_pairs = body.clone();
    no_pairs["listing"].as_object_mut().unwrap().remove("pairs");
    assert_eq!(ExchangeInfo::read(&no_pairs).unwrap_err().field, "pairs");
}

/// Spec: BACKEND_API 2 (`depth`'s `jitBids` and `jitAsks`, levels as `bids`', the JIT orders of the market's Flip to
/// Make pairs; `@depth`'s messages carry them too, 6), 1.1 (none where a backend that predates them leaves them out)
#[test]
fn depth_reads_its_jit_levels_apart() {
    let level = json!(["2500.100000000000000000", 26_250_010, "300"]);
    let body = json!({ "bids": [], "asks": [], "jitBids": [], "jitAsks": [level] });
    let depth = Depth::read(&body).unwrap();
    assert_eq!((depth.bids.len(), depth.asks.len()), (0, 0));
    assert_eq!(depth.jit_bids, Some(vec![]));
    assert_eq!(
        depth.jit_asks.unwrap(),
        [Level {
            price: Some("2500.100000000000000000".into()),
            tick: Tick(26_250_010),
            base: U256::from(300u16)
        }]
    );
    for absent in [Some(json!(null)), None] {
        let older = with(&with(&body, "jitBids", absent.clone()), "jitAsks", absent);
        let depth = Depth::read(&older).unwrap();
        assert_eq!((depth.jit_bids, depth.jit_asks), (None, None));
    }
    let wrong = with(&body, "jitAsks", Some(json!([["2500.1", 26_250_010]])));
    assert_eq!(Depth::read(&wrong).unwrap_err().field, "level");
}

/// Spec: BACKEND_API 2 (`trades`: `{ asOfBlock, trades, next }`, the indexing service's cursor, as `openOrders`'; each
/// fill's `taker`, the take's owner, and `version`, the market's version it took), 1.1 (none where a backend that
/// predates them leaves them out)
#[test]
fn trades_read_their_page_and_each_takers_version() {
    let fill = json!({
        "id": "586.3.1", "price": null, "tick": 26_250_010, "base": "1", "quote": "2", "time": 1_700_000_000_000_u64,
        "isBuyerMaker": false, "tx": format!("0x{:064x}", 7), "taker": format!("0x{:040x}", 0xcc), "version": 2,
    });
    let body = json!({ "asOfBlock": 587, "trades": [fill.clone()], "next": "586.3.1" });
    let page = Trades::read(&body).unwrap();
    assert_eq!(page.next.as_deref(), Some("586.3.1"));
    let t = &page.trades[0];
    assert_eq!(
        (t.taker, t.version),
        (
            Some(address!("00000000000000000000000000000000000000cc")),
            Some(VersionNo(2))
        )
    );
    for absent in [Some(json!(null)), None] {
        let older = with(
            &with(&fill, "taker", absent.clone()),
            "version",
            absent.clone(),
        );
        let t = Trade::read(&older).unwrap();
        assert_eq!((t.taker, t.version), (None, None));
        assert_eq!(
            Trades::read(&with(&body, "next", absent)).unwrap().next,
            None
        );
    }
    let bad = with(&fill, "taker", Some(json!("0xcc")));
    assert_eq!(Trade::read(&bad).unwrap_err().field, "taker");
}

/// Spec: BACKEND_API 2 (`ticker/24hr`'s `quoteFee`, the takes' fees in quote wei, and `baseUsdPrice` and
/// `quoteUsdPrice`, the tokens' USD prices per whole token floored to 18 places, null without one), 1.1 (none where a
/// backend that predates them leaves them out)
#[test]
fn a_24_hour_ticker_reads_its_fees_and_usd_prices() {
    let ticker = json!({
        "symbol": "WETH-USDC", "marketId": 1, "lastPrice": null, "bestBid": null, "bestBidTick": null, "bestAsk": null,
        "bestAskTick": null, "mid": null, "priceChangePercent": null, "count": 2, "quoteVolume": "5000",
        "quoteVolumeUsd": "0.00", "quoteFee": "15", "baseUsdPrice": "2500.100000000000000000",
        "quoteUsdPrice": null,
    });
    let read = Ticker24h::read(&ticker).unwrap();
    assert_eq!(
        (
            read.quote_fee,
            read.base_usd_price.as_deref(),
            read.quote_usd_price
        ),
        (
            Some(U256::from(15u8)),
            Some("2500.100000000000000000"),
            None
        )
    );
    let older = ["quoteFee", "baseUsdPrice", "quoteUsdPrice"]
        .iter()
        .fold(ticker.clone(), |t, field| with(&t, field, None));
    let read = Ticker24h::read(&older).unwrap();
    assert_eq!(
        (read.quote_fee, read.base_usd_price, read.quote_usd_price),
        (None, None, None)
    );
    let bad = with(&ticker, "quoteFee", Some(json!(15)));
    assert_eq!(Ticker24h::read(&bad).unwrap_err().field, "quoteFee");
}
