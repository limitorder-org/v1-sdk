//! The walk (OLO_INDEXING 3) held to the core contracts' Solidity vectors (testdata/vectors/solidity-f223b4e.jsonl,
//! testdata/README.md "Vectors"): every `take` (four markets of 50, 0, 3,000 and 500,000 ppm: pool asks at positions
//! 100-103, bids at 200-203, slot 3 of four asks, as the core's Solidity vectors test at the labelled commit rests
//! them), every `rest` (market 1 at version 3, an ask of 5e12 q 4 at position 300) and every `quoteBudget`. Each state
//! is built through the reducer; each expected value is what the deployed book returned or logged.

use alloy_primitives::{Address, U256, hex, keccak256};
use std::collections::BTreeMap;

use super::*;
use crate::engine::fixtures::post;
use crate::protocol::config_word::ConfigWord;
use crate::protocol::fills::{FillRecord, parse_fills};
use crate::protocol::ids::{MarketId, Tick};
use crate::protocol::take_list::TakeList;
use crate::state::DeploymentConfig;
use crate::state::test_support::logs::*;

const VECTORS: &str = include_str!("../../../../../testdata/vectors/solidity-f223b4e.jsonl");

/// A vector line's fields: a flat object of string values.
fn fields(line: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let parts: Vec<&str> = line.split('"').collect();
    // `{"k":"v","k":"v"}` splits into "{", k, ":", v, ",", k, ":", v, "}".
    for pair in parts[1..].chunks(4) {
        if pair.len() >= 3 {
            out.insert(pair[0].to_string(), pair[2].to_string());
        }
    }
    out
}

fn vectors(kind: &str) -> Vec<BTreeMap<String, String>> {
    let all: Vec<_> = VECTORS
        .lines()
        .map(fields)
        .filter(|f| f["kind"] == kind)
        .collect();
    assert!(!all.is_empty());
    all
}

fn n(v: &BTreeMap<String, String>, field: &str) -> U256 {
    U256::from_str_radix(&v[field], 10).unwrap()
}

/// The selector of an error with no arguments.
fn selector(name: &str) -> String {
    format!(
        "0x{}",
        hex::encode(&keccak256(format!("{name}()").as_bytes())[..4])
    )
}

fn refusal_name(r: TakeRefusal) -> &'static str {
    match r {
        TakeRefusal::BadFlags => "BadFlags",
        TakeRefusal::ZeroSize => "ZeroSize",
        TakeRefusal::AmountOverflow => "AmountOverflow",
        TakeRefusal::FokNotFilled => "FokNotFilled",
        TakeRefusal::SellBelowFee => "SellBelowFee",
        TakeRefusal::TickOutOfRange => "TickOutOfRange",
        TakeRefusal::UnknownMarket => "UnknownMarket",
        TakeRefusal::SlotBusy => "SlotBusy",
        TakeRefusal::Arithmetic(_) => "Arithmetic",
    }
}

/// Market 1 listed as `c` says (tokens 1 and 2), at the floor 0 and `c`'s share.
fn listed(c: &ConfigWord, version: u16) -> Chain {
    let mut chain = Chain::with(DeploymentConfig {
        chain_id: 56,
        book: book(),
        router: None,
        broker_factory: None,
        flip_factory: None,
    });
    let config = |maker_bps, fee_ppm, version| Config {
        base_id: 1,
        quote_id: 2,
        spacing: c.spacing,
        min_quote: u64::try_from(c.min_quote).unwrap(),
        proprietary: false,
        maker_bps,
        fee_ppm,
        version,
        market_id: 1,
    };
    let mut logs = vec![
        global_fee_floor_set(0),
        global_maker_share_set(c.maker_bps),
        listing_fee_set(0),
    ];
    if version == 1 {
        logs.push(market_listed(
            1,
            base_token(),
            quote_token(),
            config(c.maker_bps, c.fee_ppm, 1).word(),
        ));
    } else {
        // Earlier versions at another fee, then the vector's version.
        logs.push(market_listed(
            1,
            base_token(),
            quote_token(),
            config(c.maker_bps, 600, 1).word(),
        ));
        for v in 2..version {
            logs.push(market_config_set(
                1,
                v,
                config(c.maker_bps, 600 + u32::from(v), v).word(),
            ));
        }
        logs.push(market_config_set(
            1,
            version,
            config(c.maker_bps, c.fee_ppm, version).word(),
        ));
    }
    chain.ok(&[logs]);
    chain
}

/// A slot's four orders: tick, side, amount.
type SlotOrders = [Option<(u32, bool, U256)>; 4];

/// The vector's orders, `p<pos>=<tick>:<amount>` (an ask below position 200, a bid from 200) and
/// `b<maker>:<slot>:<i>=<tick>:<amount>` (asks), rested in market 1 version 1.
fn rest_orders(chain: &mut Chain, orders: &str) {
    let mut slots: BTreeMap<(Address, u16), SlotOrders> = BTreeMap::new();
    for order in orders.split(';').filter(|o| !o.is_empty()) {
        let (who, at) = order.split_once('=').unwrap();
        let (tick, amount) = at.split_once(':').unwrap();
        let tick: u32 = tick.parse().unwrap();
        let amount = U256::from_str_radix(amount, 10).unwrap();
        if let Some(pos) = who.strip_prefix('p') {
            let pos: u32 = pos.parse().unwrap();
            crate::engine::fixtures::rest(chain, bob(), tick, pos >= 200, amount, pos);
        } else {
            let mut key = who[1..].split(':');
            let maker: Address = key.next().unwrap().parse().unwrap();
            let slot: u16 = key.next().unwrap().parse().unwrap();
            let idx: usize = key.next().unwrap().parse().unwrap();
            slots.entry((maker, slot)).or_default()[idx] = Some((tick, false, amount));
        }
    }
    for ((maker, slot), orders) in slots {
        post(chain, maker, slot, orders);
    }
}

fn records(fills: &[SimFill]) -> Vec<FillRecord> {
    fills
        .iter()
        .map(|f| match f.order {
            OrderKey::Pool((_, _, pos)) => FillRecord::Pool {
                pos,
                q: f.q,
                units: f.units,
            },
            OrderKey::Batch((_, _, maker, slot), index) => FillRecord::Batch {
                maker,
                slot,
                index,
                q: f.q,
                units: f.units,
            },
        })
        .collect()
}

/// Spec: OLO_INDEXING 3 (the walk: base and quote mode, the exact sum and its one rounding, FOK, SellBelowFee,
/// ZeroSize, a tag no version has), 3.1 (pool entries, batch groups, BadTakeList); EVENTS 3.1.4 (the Take event's
/// fills); every `take` vector
#[test]
fn every_take_vector() {
    for v in vectors("take") {
        let c = ConfigWord::decode(n(&v, "c"));
        let mut chain = listed(&c, 1);
        rest_orders(&mut chain, &v["orders"]);
        let k = chain.state.book().market(MarketId(1)).unwrap().key;
        let got = TakeParams::decode(n(&v, "params"))
            .map_err(|_| "params".to_string())
            .and_then(|p| {
                let list = TakeList::decode(&hex::decode(&v["list"]).unwrap())
                    .map_err(|_| selector("BadTakeList"))?;
                take(&mut Overlay::new(&chain.state), k, &p, &list)
                    .map_err(|r| selector(refusal_name(r)))
            });
        let note = &v["note"];
        match v.get("error") {
            Some(error) => assert_eq!(got.as_ref().err(), Some(error), "{note}: {v:?}"),
            None => {
                let outcome = got.unwrap_or_else(|e| panic!("{note}: {e} {v:?}"));
                assert_eq!(
                    (outcome.base, outcome.quote_amount),
                    (n(&v, "baseAmount"), n(&v, "quoteAmount")),
                    "{note}"
                );
                if v.contains_key("evQuote") {
                    assert_eq!(
                        (outcome.quote, outcome.fee),
                        (n(&v, "evQuote"), n(&v, "evFee")),
                        "{note}"
                    );
                    let count = n(&v, "packed") >> 8;
                    let logged = parse_fills(&hex::decode(&v["fills"]).unwrap(), count).unwrap();
                    assert_eq!(records(&outcome.fills), logged, "{note}");
                } else {
                    assert!(outcome.fills.is_empty(), "{note}: no Take event");
                }
            }
        }
    }
}

/// Spec: OLO_INDEXING 3 ("takeThenRest": a base-mode walk of the tagged version, then the remainder rests at limitTick
/// in the current version iff toUnits(r)'s stored amount is worth minQuote there; TickOutOfRange whenever r > 0 and the
/// limit is no maker tick; UnknownMarket when it rests and k is not K exactly; the rest lands at pos or a probe; the
/// returns are the fills' alone); every `rest` vector
#[test]
fn every_rest_vector() {
    for v in vectors("rest") {
        let c = ConfigWord::decode(n(&v, "c"));
        let mut chain = listed(&c, c.version.0);
        let ask = crate::engine::fixtures::maker_word(
            34_334_567,
            false,
            U256::from(5_000_000_000_000u64),
            300,
            3,
        );
        chain.ok(&[vec![placed(bob(), ask)]]);
        let p = RestParams::decode(n(&v, "params")).unwrap();
        let list = TakeList::decode(&hex::decode(&v["list"]).unwrap()).unwrap();
        let got = take_then_rest(
            &mut Overlay::new(&chain.state),
            alice(),
            n(&v, "k"),
            &p,
            &list,
        );
        let note = &v["note"];
        match v.get("error") {
            Some(error) => assert_eq!(
                got.map_err(|r| selector(refusal_name(r))).err().as_ref(),
                Some(error),
                "{note}"
            ),
            None => {
                let (outcome, rest) = got.unwrap_or_else(|e| panic!("{note}: {e}"));
                assert_eq!(
                    (outcome.base, outcome.quote_amount),
                    (n(&v, "baseAmount"), n(&v, "quoteAmount")),
                    "{note}"
                );
                assert_eq!(rest.stored, n(&v, "rested"), "{note}");
                let id = n(&v, "restOrderId");
                let landed = rest.landed.map_or(U256::ZERO, |pos| {
                    crate::protocol::params::order_id(pos, Tag::of_config(n(&v, "c"))).unwrap()
                });
                assert_eq!(landed, id, "{note}");
            }
        }
    }
}

/// Spec: OLO_INDEXING 3 (quote mode's budget Q* = N / Y: a sell's A × 10^6 over 10^6 − feePpm, a buy's A / 1 at fee 0,
/// else n1 / 1 or n2 / feePpm; the cap at decade e: floor(N / Y) / 10^(e − 43) from 43, else floor(N / Y) × 10^(43 −
/// e) + (N mod Y) × 10^(43 − e) / Y); every `quoteBudget` vector
#[test]
fn every_quote_budget_vector() {
    for v in vectors("quoteBudget") {
        let walk = Walk {
            remaining: U256::MAX,
            sum: U256::ZERO,
            low: 0,
            cap: U256::ZERO,
            quote_mode: true,
            buy: v["buy"] == "true",
            amount: n(&v, "amount"),
            max_left: U256::ZERO,
            fee_ppm: u32::try_from(n(&v, "ppm")).unwrap(),
            fok: false,
            fills: Vec::new(),
        };
        assert_eq!(walk.budget().unwrap(), (n(&v, "n"), n(&v, "y")), "{v:?}");
        let decade = u32::try_from(n(&v, "decade")).unwrap();
        assert_eq!(walk.cap_at(decade).unwrap(), n(&v, "cap"), "{v:?}");
    }
    let _ = Tick(0);
}
