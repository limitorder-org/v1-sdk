//! The backend's answers read from bodies written by hand from their sections (BACKEND_API 1.1-1.4, 2; a wallet's in
//! `tests/wallet.rs`, its history and Flip to Make pairs in `tests/history.rs` and its rebates in `tests/rebates.rs`, a
//! quote's and a build's in `tests/build.rs`): every field read, a field this version does not know ignored, and a
//! missing one named.

use alloy_primitives::{U256, address, b256};
use olobook_core::protocol::ids::{MarketId, Tick, TokenId, VersionNo};
use serde_json::{Value, json};

use super::*;

mod build;
mod history;
mod market;
mod rebates;
mod wallet;

/// A body with one more field, at the top and in each object of `lists`: `v1` only grows (BACKEND_API 1.1).
fn grown(body: &Value, lists: &[&str]) -> Value {
    let mut body = body.clone();
    body["addedLater"] = json!({ "any": "value" });
    for list in lists {
        for row in body[*list].as_array_mut().into_iter().flatten() {
            if let Some(object) = row.as_object_mut() {
                object.insert("addedLater".into(), json!(1));
            }
        }
    }
    body
}

/// `body` without `field`, which `read` refuses by its name.
fn refused_without<T: std::fmt::Debug>(
    body: &Value,
    field: &str,
    read: impl Fn(&Value) -> Result<T, WireError>,
) {
    let mut body = body.clone();
    body.as_object_mut().unwrap().remove(field);
    assert_eq!(read(&body).unwrap_err().field, field);
}

fn view() -> Value {
    json!({ "generation": 3, "block": 587, "hash": format!("0x{:064x}", 0x24b), "time": 1_700_000_012_000_u64 })
}

/// Spec: BACKEND_API 1.4 (every response carries `view: { generation, block, hash, time }`), 1.2 (times in unix
/// milliseconds, hashes lowercase hex)
#[test]
fn a_view_reads_its_four_fields() {
    let read = BackendView::read(&view()).unwrap();
    assert_eq!(
        read,
        BackendView {
            generation: 3,
            block: 587,
            hash: b256!("000000000000000000000000000000000000000000000000000000000000024b"),
            time: 1_700_000_012_000,
        }
    );
    assert_eq!(BackendView::read(&grown(&view(), &[])).unwrap(), read);
    refused_without(&view(), "time", BackendView::read);
}

/// Spec: BACKEND_API 1.1 (each chain of `/v1/info` lists `router`, `brokerFactory` and `weth` `{ address, tokenId }`,
/// each null until the chain's state is loaded or where the deployment has none; `v1` grows, so a backend that predates
/// them leaves them out): the contracts are read where listed, and none where null or left out
#[test]
fn info_reads_each_chains_contracts_where_it_lists_them() {
    let chain = |extra: Value| {
        let mut c = json!({ "chainId": 1, "book": format!("0x{:040x}", 0xb1), "path": "1", "generation": 3,
                            "reducerVersion": 4 });
        if let (Some(c), Some(extra)) = (c.as_object_mut(), extra.as_object()) {
            c.extend(extra.clone());
        }
        let info = BackendInfo::read(&json!({ "version": "0.4.0", "chains": [c] })).unwrap();
        let c = &info.chains[0];
        (c.router, c.broker_factory, c.weth)
    };
    let listed = chain(json!({
        "router": format!("0x{:040x}", 0xa1), "brokerFactory": format!("0x{:040x}", 0xa2),
        "weth": { "address": format!("0x{:040x}", 0xa3), "tokenId": 3 },
    }));
    assert_eq!(
        listed,
        (
            Some(address!("00000000000000000000000000000000000000a1")),
            Some(address!("00000000000000000000000000000000000000a2")),
            Some(BackendWeth {
                address: address!("00000000000000000000000000000000000000a3"),
                token_id: TokenId(3),
            }),
        )
    );
    let null = chain(json!({ "router": null, "brokerFactory": null, "weth": null }));
    assert_eq!(null, (None, None, None));
    assert_eq!(chain(json!({})), (None, None, None));
    let bad = json!({ "version": "0.4.0", "chains": [{ "chainId": 1, "book": format!("0x{:040x}", 0xb1),
        "path": "1", "generation": 3, "reducerVersion": 4, "router": "not an address" }] });
    assert!(BackendInfo::read(&bad).is_err());
}

/// Spec: BACKEND_API 1.1 (`GET /v1/info`: the backend's version, the chains, each chain's indexing service
/// `generation`, null until its state is loaded, and `reducerVersion`; a chain's path, its id or `{chainId}:{book}`)
#[test]
fn info_reads_the_version_and_the_chains() {
    let body = json!({ "version": "0.4.0", "chains": [
        { "chainId": 1, "book": format!("0x{:040x}", 0xb1), "path": "1", "generation": 3, "reducerVersion": 4 },
        { "chainId": 8453, "book": format!("0x{:040x}", 0xb2), "path": format!("8453:0x{:040x}", 0xb2),
          "generation": null, "reducerVersion": 4 },
    ] });
    let info = BackendInfo::read(&body).unwrap();
    assert_eq!(info.version, "0.4.0");
    assert_eq!(
        info.chains,
        [
            BackendChain {
                chain_id: 1,
                book: address!("00000000000000000000000000000000000000b1"),
                path: "1".into(),
                generation: Some(3),
                reducer_version: 4,
                router: None,
                broker_factory: None,
                weth: None,
            },
            BackendChain {
                chain_id: 8453,
                book: address!("00000000000000000000000000000000000000b2"),
                path: "8453:0x00000000000000000000000000000000000000b2".into(),
                generation: None,
                reducer_version: 4,
                router: None,
                broker_factory: None,
                weth: None,
            },
        ]
    );
    assert_eq!(BackendInfo::read(&grown(&body, &["chains"])).unwrap(), info);
    refused_without(&body, "version", BackendInfo::read);
}

/// Market 2, WETH (18 decimals) for a token whose symbol and decimals are unknown (IS SYNC 5.3), so written by its
/// whole address (BACKEND_API 1.3).
fn market() -> Value {
    json!({
        "marketId": 2, "version": 3, "symbol": "WETH-0x00000000000000000000000000000000000000bb", "default": false,
        "base": { "address": format!("0x{:040x}", 0xaa), "symbol": "WETH", "decimals": 18 },
        "quote": { "address": format!("0x{:040x}", 0xbb), "symbol": null, "decimals": null },
        "feePpm": 3000, "makerBps": 5000, "sigFigs": 5, "minQuote": "1000000", "tickSpacing": 10, "proprietary": true,
    })
}

/// Spec: BACKEND_API 1.3 (`exchangeInfo`: `{ view, markets }`; each market's `marketId`, current `version`, `base` and
/// `quote` (address, symbol, decimals), `feePpm`, `makerBps`, `sigFigs`, `minQuote`, `tickSpacing`, `proprietary`,
/// `symbol` and `default`; a token's unknown symbol and decimals are null), 1.2 (amounts as decimal strings), 1.1 (`v1`
/// grows: the fields it added later, which a backend that predates them leaves out, are none)
#[test]
fn exchange_info_reads_every_market_field() {
    let body = json!({ "view": view(), "markets": [market()] });
    let read = Viewed::read(&body, Market::read_all).unwrap();
    assert_eq!(read.view.block, 587);
    assert_eq!(
        read.value,
        [Market {
            market_id: MarketId(2),
            version: VersionNo(3),
            base: Token {
                address: address!("00000000000000000000000000000000000000aa"),
                token_id: None,
                symbol: Some("WETH".into()),
                name: None,
                decimals: Some(18),
            },
            quote: Token {
                address: address!("00000000000000000000000000000000000000bb"),
                token_id: None,
                symbol: None,
                name: None,
                decimals: None,
            },
            fee_ppm: 3000,
            maker_bps: 5000,
            sig_figs: 5,
            min_quote: U256::from(1_000_000u64),
            tick_spacing: 10,
            proprietary: true,
            symbol: "WETH-0x00000000000000000000000000000000000000bb".into(),
            default: false,
            versions: None,
            listed_time: None,
        }]
    );
    let wider = grown(&body, &["markets"]);
    assert_eq!(Viewed::read(&wider, Market::read_all).unwrap(), read);
    refused_without(&body, "view", |v| Viewed::read(v, Market::read_all));
    refused_without(&market(), "minQuote", Market::read);
    // A version past the 16 bits a version has (OLO_INDEXING 1.1).
    let mut wide = market();
    wide["version"] = json!(65_536);
    assert_eq!(Market::read(&wide).unwrap_err().problem, "out of range");
}

/// Spec: BACKEND_API 2 (`depth`: `{ view, bids: [[price, tick, baseAmount]], asks }`, levels best first; a level's
/// fourth place its orders, with `orders=true` alone), 1.2 (a price is null when a token's decimals are unknown), 1.1 (a
/// later place is ignored)
#[test]
fn depth_reads_its_levels() {
    let body = json!({
        "view": view(),
        "bids": [["2499.900000000000000000", 26_249_990, "1500000000000000000"], [null, 26_249_980, "7"]],
        "asks": [["2500.100000000000000000", 26_250_010, "2000000000000000000", null, "a later place"]],
    });
    let read = Viewed::read(&body, Depth::read).unwrap();
    assert_eq!(
        read.value,
        Depth {
            bids: vec![
                Level {
                    price: Some("2499.900000000000000000".into()),
                    tick: Tick(26_249_990),
                    base: U256::from(1_500_000_000_000_000_000u64),
                    orders: None,
                },
                Level {
                    price: None,
                    tick: Tick(26_249_980),
                    base: U256::from(7u8),
                    orders: None,
                },
            ],
            asks: vec![Level {
                price: Some("2500.100000000000000000".into()),
                tick: Tick(26_250_010),
                base: U256::from(2_000_000_000_000_000_000u64),
                orders: None,
            }],
            jit_bids: None,
            jit_asks: None,
        }
    );
    let short = json!(["2500.100000000000000000", 26_250_010]);
    assert_eq!(Level::read(&short).unwrap_err().field, "level");
    let negative = json!(["2500.100000000000000000", 26_250_010, "-1"]);
    assert_eq!(Level::read(&negative).unwrap_err().field, "baseAmount");
}

/// Spec: BACKEND_API 2 (`trades`: `{ asOfBlock, trades }`, each `{ id: "<block>.<logIndex>.<subIndex>", price, tick,
/// base, quote, time, isBuyerMaker, tx }`), 1.2 (times in unix milliseconds)
#[test]
fn trades_read_every_fill_field() {
    let body = json!({ "asOfBlock": 587, "trades": [{
        "id": "586.3.1", "price": "2500.100000000000000000", "tick": 26_250_010, "base": "100000000000000000",
        "quote": "250010000", "time": 1_700_000_000_000_u64, "isBuyerMaker": true, "tx": format!("0x{:064x}", 7),
    }] });
    let read = Trades::read(&body).unwrap();
    assert_eq!(
        read,
        Trades {
            as_of_block: 587,
            trades: vec![Trade {
                id: "586.3.1".into(),
                market_id: None,
                price: Some("2500.100000000000000000".into()),
                tick: Tick(26_250_010),
                base: U256::from(100_000_000_000_000_000u64),
                quote: U256::from(250_010_000u64),
                time: 1_700_000_000_000,
                is_buyer_maker: true,
                tx: b256!("0000000000000000000000000000000000000000000000000000000000000007"),
                taker: None,
                maker: None,
                maker_owner: None,
                rebate: None,
                version: None,
            }],
            next: None,
        }
    );
    assert_eq!(Trades::read(&grown(&body, &["trades"])).unwrap(), read);
    refused_without(&body["trades"][0], "isBuyerMaker", Trade::read);
}

/// Spec: BACKEND_API 2 (`klines`: `{ asOfBlock, klines }`, each Binance's array `[openTime, open, high, low, close,
/// baseVolume, closeTime, quoteVolume, trades]`, `closeTime = openTime + interval − 1` ms; `asOfBlock` null before the
/// fills job started; the intervals `1m`, `5m`, `15m`, `1h`, `4h`, `1d`)
#[test]
fn klines_read_binances_array_form() {
    let body = json!({ "asOfBlock": null, "klines": [[
        1_700_002_800_000_u64, "2500.100000000000000000", "2501.000000000000000000", "2499.900000000000000000",
        "2500.000000000000000000", "300000000000000000", 1_700_006_399_999_u64, "750030000", 3,
    ]] });
    let read = Klines::read(&body).unwrap();
    assert_eq!(
        read,
        Klines {
            as_of_block: None,
            klines: vec![Kline {
                open_time: 1_700_002_800_000,
                open: Some("2500.100000000000000000".into()),
                high: Some("2501.000000000000000000".into()),
                low: Some("2499.900000000000000000".into()),
                close: Some("2500.000000000000000000".into()),
                base_volume: U256::from(300_000_000_000_000_000u64),
                close_time: 1_700_006_399_999,
                quote_volume: U256::from(750_030_000u64),
                trades: 3,
            }],
        }
    );
    let mut wrong = body.clone();
    wrong["klines"][0][8] = json!("3");
    assert_eq!(Klines::read(&wrong).unwrap_err().field, "trades");
    let names = ["1m", "5m", "15m", "1h", "4h", "1d"];
    for name in names {
        assert_eq!(name.parse::<Interval>().unwrap().as_str(), name);
    }
    assert!("2h".parse::<Interval>().is_err());
}

/// Spec: BACKEND_API 2 (`ticker/24hr` of a market: `{ view, symbol, marketId, lastPrice, bestBid, bestBidTick, bestAsk,
/// bestAskTick, mid, priceChangePercent, count, quoteVolume, quoteVolumeUsd }`, `quoteVolumeUsd` null without a USD
/// price; of every market `{ view, tickers }`)
#[test]
fn a_24_hour_ticker_reads_every_field() {
    let ticker = json!({
        "symbol": "WETH-USDC", "marketId": 1, "lastPrice": "2500.100000000000000000",
        "bestBid": "2499.900000000000000000", "bestBidTick": 26_249_990, "bestAsk": null, "bestAskTick": null,
        "mid": null, "priceChangePercent": "-0.01000000", "count": 12, "quoteVolume": "3000120000",
        "quoteVolumeUsd": null,
    });
    let mut one = ticker.clone();
    one["view"] = view();
    let read = Viewed::read(&one, Ticker24h::read).unwrap();
    let expected = Ticker24h {
        symbol: "WETH-USDC".into(),
        market_id: MarketId(1),
        last_price: Some("2500.100000000000000000".into()),
        best_bid: Some("2499.900000000000000000".into()),
        best_bid_tick: Some(Tick(26_249_990)),
        best_ask: None,
        best_ask_tick: None,
        mid: None,
        price_change_percent: Some("-0.01000000".into()),
        count: 12,
        quote_volume: U256::from(3_000_120_000u64),
        quote_volume_usd: None,
        quote_fee: None,
        base_usd_price: None,
        quote_usd_price: None,
    };
    assert_eq!(read.value, expected);
    let all = json!({ "view": view(), "tickers": [ticker.clone()] });
    let read = Viewed::read(&grown(&all, &["tickers"]), Ticker24h::read_all).unwrap();
    assert_eq!(read.value, [expected]);
    refused_without(&ticker, "quoteVolume", Ticker24h::read);
}

/// Spec: BACKEND_API 2 (`ticker/price`: `{ view, symbol, marketId, price }` of a market, or `{ view, tickers }` of
/// every market)
#[test]
fn a_price_ticker_reads_its_fields() {
    let price = json!({ "symbol": "WETH-USDC", "marketId": 1, "price": "2500.100000000000000000" });
    let expected = TickerPrice {
        symbol: "WETH-USDC".into(),
        market_id: MarketId(1),
        price: Some("2500.100000000000000000".into()),
    };
    let mut one = price.clone();
    one["view"] = view();
    assert_eq!(
        Viewed::read(&one, TickerPrice::read).unwrap().value,
        expected
    );
    let all = json!({ "view": view(), "tickers": [price.clone()] });
    let read = Viewed::read(&grown(&all, &["tickers"]), TickerPrice::read_all).unwrap();
    assert_eq!(read.value, [expected]);
    refused_without(&price, "marketId", TickerPrice::read);
}
