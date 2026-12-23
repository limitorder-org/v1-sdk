//! A quote and a build's answer read from bodies written by hand from BACKEND_API 3.3, 3.4 and 3.6, the take in both
//! the example of 3.7, whose `estimated` is the same object (3.3).

use alloy_primitives::{U256, address, hex};
use olobook_core::engine::EstimatedTake;
use olobook_core::protocol::ids::{MarketId, Pos, Tick, VersionNo};
use olobook_core::protocol::intent::OrderRef;
use olobook_core::protocol::verify::{TxKind, UnsignedTx};
use serde_json::{Value, json};

use super::super::take::estimated_take;
use super::super::*;
use super::{grown, refused_without, view};

/// The take of BACKEND_API 3.7's example: 1,110,000 base wei sold in one order at tick 34,334,467, no flip.
fn take() -> Value {
    json!({
        "fills": [{ "tick": 34_334_467, "base": "1110000", "quote": "2602583" }], "flips": [],
        "amountIn": "1110000", "amountOut": "2602452", "averagePrice": "2.344669369369369369", "fee": "131",
        "gas": 78_800,
    })
}

/// A flip that the take carries: pair 7 of clone 0xc1, run through its FlipStrategy 0xc2.
fn flip() -> Value {
    json!({ "orderListId": format!("0x{:040x}:7", 0xc1), "strategy": format!("0x{:040x}", 0xc2), "tick": 34_334_470,
            "quantity": "500000" })
}

/// Spec: BACKEND_API 3.3 ("The take in an answer": `fills`, each `{ tick, base, quote }`; `flips`, each `{ orderListId,
/// strategy, tick, quantity }`, `[]` when it carries none; `amountIn`, `amountOut`, `averagePrice`, null when nothing
/// fills, `fee`, and `gas`, null for a take on the book itself), 4.3 (`orderListId` `"<clone>:<pairId>"`)
#[test]
fn a_take_reads_every_field() {
    let read = estimated_take(&take()).unwrap();
    let [fill] = read.fills.as_slice() else {
        panic!("{read:?}")
    };
    assert_eq!(
        (fill.tick, fill.base, fill.quote),
        (
            Tick(34_334_467),
            U256::from(1_110_000u32),
            U256::from(2_602_583u32)
        )
    );
    assert!(read.flips.is_empty());
    assert_eq!(
        (read.amount_in, read.amount_out, read.fee),
        (
            U256::from(1_110_000u32),
            U256::from(2_602_452u32),
            U256::from(131u8)
        )
    );
    assert_eq!(
        (read.average_price.as_deref(), read.gas),
        (Some("2.344669369369369369"), Some(78_800))
    );
    let mut flipped = take();
    flipped["flips"] = json!([flip()]);
    assert_eq!(
        estimated_take(&grown(&flipped, &["fills", "flips"])).unwrap(),
        estimated_take(&flipped).unwrap()
    );
    let read = estimated_take(&flipped).unwrap().flips.remove(0);
    assert_eq!(
        (read.clone, read.pair_id, read.strategy),
        (
            address!("00000000000000000000000000000000000000c1"),
            7,
            address!("00000000000000000000000000000000000000c2")
        )
    );
    assert_eq!(
        (read.tick, read.quantity),
        (Tick(34_334_470), U256::from(500_000u32))
    );
    // A take of the book's that fills nothing.
    let empty = json!({ "fills": [], "flips": [], "amountIn": "0", "amountOut": "0", "averagePrice": null, "fee": "0",
                        "gas": null });
    assert_eq!(estimated_take(&empty).unwrap(), EstimatedTake::default());
    for field in take().as_object().unwrap().keys() {
        refused_without(&take(), field, estimated_take);
    }
    let one = |list: &str, row: Value| {
        let mut wrong = take();
        wrong[list] = json!([row]);
        estimated_take(&wrong).unwrap_err().field
    };
    // A fill in the book's units, the form before this one, is none.
    let units = json!({ "tick": 34_334_467, "q": 4, "units": 111 });
    assert_eq!(one("fills", units), "base");
    for pair in ["7", "0xc1:7", "0x00000000000000000000000000000000000000c1"] {
        let mut wrong = flip();
        wrong["orderListId"] = json!(pair);
        assert_eq!(one("flips", wrong), "orderListId", "{pair}");
    }
}

/// A wallet's exact-out buy of 300 base (BACKEND_API 3.2, 3.4): two fills, the router's bounds and the rounding an
/// exact output needs, `maxExtraOut`, alone.
fn quote() -> Value {
    json!({
        "view": view(), "marketId": 4, "version": 2,
        "estimated": {
            "fills": [{ "tick": 4_190, "base": "100", "quote": "41" }, { "tick": 4_210, "base": "200", "quote": "84" }],
            "flips": [], "amountIn": "126", "amountOut": "300", "averagePrice": "0.416666666666666666", "fee": "1",
            "gas": 85_000,
        },
        "suggestedBounds": { "limitTick": 4_230, "maxIn": "128", "minOut": "300", "maxExtraOut": "0" },
    })
}

/// Spec: BACKEND_API 3.4 (`quote`: `view`, `marketId`, `version`, `estimated`, the take, and `suggestedBounds`:
/// `limitTick`, null when nothing fills, the router's `maxIn` and `minOut`, null for the book's own funding, and the
/// one rounding bound the request needs)
#[test]
fn a_quote_reads_its_take_and_suggested_bounds() {
    let read = BackendQuote::read(&quote()).unwrap();
    assert_eq!(
        (read.view.block, read.market_id, read.version),
        (587, MarketId(4), VersionNo(2))
    );
    assert_eq!(
        read.estimated,
        estimated_take(&quote()["estimated"]).unwrap()
    );
    assert_eq!(
        (read.estimated.fills.len(), read.estimated.amount_in),
        (2, U256::from(126u8))
    );
    assert_eq!(
        read.suggested_bounds,
        SuggestedBounds {
            limit_tick: Some(Tick(4_230)),
            max_in: Some(U256::from(128u8)),
            min_out: Some(U256::from(300u16)),
            max_extra_out: Some(U256::ZERO),
            max_unspent: None,
            max_unsold: None,
        }
    );
    assert_eq!(BackendQuote::read(&grown(&quote(), &[])).unwrap(), read);
    // The book's own funding: no router bounds; nothing fills: no limit.
    let mut book = quote();
    book["suggestedBounds"] =
        json!({ "limitTick": null, "maxIn": null, "minOut": null, "maxUnsold": "3" });
    let bounds = BackendQuote::read(&book).unwrap().suggested_bounds;
    assert_eq!(
        (bounds.limit_tick, bounds.max_in, bounds.max_unsold),
        (None, None, Some(U256::from(3u8)))
    );
    for field in [
        "view",
        "marketId",
        "version",
        "estimated",
        "suggestedBounds",
    ] {
        refused_without(&quote(), field, BackendQuote::read);
    }
}

/// A build's answer in BACKEND_API 3.6's shape, with the transactions, the batch, the bounds, the take and the
/// simulation of 3.7's example, its elided addresses, calldata and hash written whole.
fn build() -> Value {
    let (from, token) = (
        "0x".to_owned() + &"11".repeat(20),
        "0x".to_owned() + &"22".repeat(20),
    );
    let router = "0x".to_owned() + &"44".repeat(20);
    json!({
        "view": view(),
        "transactions": [
            { "kind": "approve", "chainId": 8453, "from": from, "to": token, "value": "0", "data": "0x095ea7b3" },
            { "kind": "main", "chainId": 8453, "from": from, "to": router, "value": "0", "data": "0x08f82c1a" },
        ],
        "batch": {
            "version": "2.0.0", "chainId": "0x2105", "from": from, "atomicRequired": false,
            "calls": [
                { "to": token, "value": "0x0", "data": "0x095ea7b3" },
                { "to": router, "value": "0x0", "data": "0x08f82c1a" },
            ],
        },
        "enforced": { "limitTick": 34_333_295, "maxIn": "1111000", "minOut": "2589440", "deadline": null },
        "estimated": take(), "crosses": null, "expectedOrder": null,
        "simulation": {
            "ok": true, "block": 587, "failed": null, "revertReason": null, "gasUsed": 78_775,
            "insufficientBalance": [],
        },
    })
}

/// Spec: BACKEND_API 3.6 (each build answers `view`, `transactions`, each `{ kind, chainId, from, to, value, data }`,
/// `batch`, `enforced` `{ limitTick, maxIn, minOut, deadline }`, each null where the entry has none, `estimated`,
/// `crosses`, `expectedOrder` and `simulation` `{ ok, block, failed, revertReason, gasUsed, insufficientBalance }`),
/// 1.1 (a field this version does not know is accepted)
#[test]
fn a_builds_answer_reads_every_field() {
    let read = BuildResponse::read(&build()).unwrap();
    assert_eq!(read.view.block, 587);
    let tx = |kind, to, data: &[u8]| UnsignedTx {
        kind,
        chain_id: 8453,
        from: address!("1111111111111111111111111111111111111111"),
        to,
        value: U256::ZERO,
        data: data.to_vec(),
    };
    assert_eq!(
        read.transactions,
        [
            tx(
                TxKind::Approve,
                address!("2222222222222222222222222222222222222222"),
                &hex!("095ea7b3")
            ),
            tx(
                TxKind::Main,
                address!("4444444444444444444444444444444444444444"),
                &hex!("08f82c1a")
            ),
        ]
    );
    assert_eq!(read.batch, build()["batch"]);
    assert_eq!(
        read.enforced,
        Enforced {
            limit_tick: Some(Tick(34_333_295)),
            max_in: Some(U256::from(1_111_000u32)),
            min_out: Some(U256::from(2_589_440u32)),
            deadline: None,
        }
    );
    assert_eq!(read.estimated, Some(estimated_take(&take()).unwrap()));
    assert_eq!((read.crosses, read.expected_order.clone()), (None, None));
    assert_eq!(
        read.simulation,
        Simulation {
            ok: true,
            block: 587,
            failed: None,
            revert_reason: None,
            gas_used: Some(78_775),
            insufficient_balance: vec![],
        }
    );
    assert_eq!(
        BuildResponse::read(&grown(&build(), &["transactions"])).unwrap(),
        read
    );
    for field in build().as_object().unwrap().keys() {
        refused_without(&build(), field, BuildResponse::read);
    }
    for field in build()["enforced"].as_object().unwrap().keys() {
        refused_without(&build()["enforced"], field, Enforced::read);
    }
    // A preview, the answer before this one to a build without a bound, is no build: there is nothing to sign.
    let mut preview = build();
    preview["transactions"] = json!(null);
    assert_eq!(
        BuildResponse::read(&preview).unwrap_err().field,
        "transactions"
    );
    // A kind of transaction this version does not know is refused, never signed as another.
    let mut permit = build();
    permit["transactions"][0]["kind"] = json!("permit");
    assert_eq!(BuildResponse::read(&permit).unwrap_err().field, "kind");
}

/// Spec: BACKEND_API 3.6 (`crosses`: whether a `LIMIT GTC` or a `LIMIT_MAKER` crosses at the view; `expectedOrder`: for
/// a `place`, the name, 1.2, of the order it would make; `estimated` null for a build that takes nothing)
#[test]
fn a_places_answer_names_the_order_it_would_make() {
    let mut place = build();
    place["estimated"] = json!(null);
    place["crosses"] = json!(false);
    place["expectedOrder"] =
        json!({ "kind": "pool", "version": 2, "pos": 17, "slot": null, "index": null });
    let read = BuildResponse::read(&place).unwrap();
    assert_eq!((read.estimated, read.crosses), (None, Some(false)));
    assert_eq!(
        read.expected_order.unwrap().order(),
        Some(OrderRef::Pool {
            version: VersionNo(2),
            pos: Pos(17)
        })
    );
}

/// Spec: BACKEND_API 3.6 (`expectedPair`: for an amend of a Flip to Make leg, its pair as `main` would leave it at the
/// view, `{ orderListId, bidTick, bidPrice, bidQty, askTick, askPrice, askQty }`, null for every other build), 1.2 (an
/// `orderListId` is `"<clone>:<pairId>"`), 1.1 (a field that a service from before it does not write)
#[test]
fn a_legs_amend_shows_its_pair() {
    let clone = format!("0x{}", "cc".repeat(20));
    let pair = json!({
        "orderListId": format!("{clone}:12"), "bidTick": 34_299_000, "bidPrice": "1.99", "bidQty": "1420000",
        "askTick": 34_315_000, "askPrice": null, "askQty": "0",
    });
    let read = |value: Option<&Value>| {
        let mut amend = build();
        if let Some(value) = value {
            amend["expectedPair"] = value.clone();
        }
        BuildResponse::read(&amend).map(|read| read.expected_pair)
    };
    let expected = ExpectedPair {
        order_list_id: format!("{clone}:12"),
        bid_tick: Tick(34_299_000),
        bid_price: Some("1.99".into()),
        bid_qty: U256::from(1_420_000u32),
        ask_tick: Tick(34_315_000),
        ask_price: None,
        ask_qty: U256::ZERO,
    };
    assert_eq!(read(Some(&pair)), Ok(Some(expected.clone())));
    assert_eq!(
        read(Some(&grown(&pair, &[]))).map(|p| p.unwrap()),
        Ok(expected)
    );
    assert_eq!(read(Some(&json!(null))), Ok(None));
    assert_eq!(read(None), Ok(None));
    for field in pair.as_object().unwrap().keys() {
        refused_without(&pair, field, |pair| read(Some(pair)));
    }
}

/// Spec: BACKEND_API 3.6 (`simulation`: `failed`, the index of the first transaction that did not succeed, null when
/// none was run; `revertReason`; `gasUsed` null unless `ok`; `insufficientBalance`, when not `ok`, each token of which
/// `from` holds less than `main` can pull, `[{ token, balance, required }]`, native ETH by its address, 1.2)
#[test]
fn a_failed_simulation_says_what_failed_and_what_is_short() {
    let native = format!("0x{}", "ee".repeat(20));
    let failed = json!({
        "ok": false, "block": 587, "failed": 1, "revertReason": "SlotBusy", "gasUsed": null,
        "insufficientBalance": [{ "token": native, "balance": "5", "required": "70" }],
    });
    let read = Simulation::read(&failed).unwrap();
    assert_eq!(
        read,
        Simulation {
            ok: false,
            block: 587,
            failed: Some(1),
            revert_reason: Some("SlotBusy".into()),
            gas_used: None,
            insufficient_balance: vec![InsufficientBalance {
                token: address!("eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee"),
                balance: U256::from(5u8),
                required: U256::from(70u8),
            }],
        }
    );
    let wider = grown(&failed, &["insufficientBalance"]);
    assert_eq!(Simulation::read(&wider).unwrap(), read);
    for field in failed.as_object().unwrap().keys() {
        refused_without(&failed, field, Simulation::read);
    }
}
