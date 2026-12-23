//! The engine's takes held to the oracle's (testdata/engine/ts-a89514f.jsonl, testdata/README.md "Engine vectors"): on
//! devnet-full's last state, every market, version and side with resting orders, each kind of request at sizes from one
//! wei to past the side's depth, quoted by the oracle with the options the engine's defaults match. The amount, FOK's
//! maxLeft, the mode, the orders listed with their ticks, the amounts on the quoted book, the residual, completeness
//! and the refusal must be the oracle's. The documents set three rules otherwise. BACKEND_API 3.4's version choice (the
//! oracle ranks by price) is not exercised: each case names its version. TRANSACTIONS 3 names the orders picked best
//! price first, where the oracle lists pool orders before batch groups: only what the list names is compared. And for
//! an amount less than one unit of the best bid the engine goes on to a finer one (BACKEND_API 3.4), where the oracle
//! ends there: the one such case, of one wei, is refused as below the fee.

#![cfg(test)]

use alloy_primitives::{Address, U256, hex};
use olobook_conformance::{blocks, initial_state, meta, testdata};
use olobook_core::engine::EngineError;
use olobook_core::engine::TakeRefusal;
use olobook_core::engine::overlay::Overlay;
use olobook_core::engine::quote::{TakeRequest, quote_version};
use olobook_core::protocol::ids::{MarketId, VersionNo};
use olobook_core::protocol::intent::Fixed;
use olobook_core::protocol::params::mode;
use olobook_core::protocol::take_list::{ListItem, TakeList};
use olobook_core::state::{BlockInput, DeploymentState};
use serde_json::Value;

/// devnet-full replayed to its last block.
fn devnet() -> DeploymentState {
    let meta = meta("devnet-full").unwrap();
    let mut state = initial_state(&meta);
    for block in blocks("devnet-full", "blocks.jsonl").unwrap() {
        let input = BlockInput {
            number: block.number,
            hash: block.hash,
            time: block.time,
            logs: &block.logs,
            senders: &block.senders,
        };
        state.apply_block(&input).unwrap();
    }
    state
}

fn n(v: &Value, field: &str) -> U256 {
    U256::from_str_radix(v[field].as_str().unwrap(), 10).unwrap()
}

/// The oracle's refusal reason of an engine error.
fn reason(e: &EngineError) -> String {
    match e {
        // The oracle has one name for an empty side and for less than a unit of what is on offer (BACKEND_API 1.5).
        EngineError::NothingExecutable | EngineError::BelowUnit => "NothingExecutable".into(),
        EngineError::Incomplete => "Incomplete".into(),
        EngineError::MaxLeftTooLarge => "MaxLeftTooLarge".into(),
        EngineError::Refused(TakeRefusal::SellBelowFee) => "SellBelowFee".into(),
        EngineError::Refused(TakeRefusal::FokNotFilled) => "FokNotFilled".into(),
        EngineError::Refused(TakeRefusal::AmountOverflow) => "AmountOverflow".into(),
        other => format!("{other:?}"),
    }
}

/// An order a list names: a pool position, or a slot's maker, number and index; and its tick.
type Named = (Option<u32>, Option<(Address, u16, u8)>, u32);

/// The orders a list names, whatever their order in it.
fn orders(list: &TakeList) -> Vec<Named> {
    let mut out = Vec::new();
    for item in list.items() {
        match item {
            ListItem::Pool(entry) => out.push((Some(entry.pos.0), None, entry.tick)),
            ListItem::Batch(group) => {
                let named = (0u8..4).filter(|index| group.mask >> index & 1 == 1);
                for (index, tick) in named.zip(group.ticks) {
                    out.push((None, Some((group.maker, group.slot.0, index)), tick));
                }
            }
        }
    }
    out.sort_unstable();
    out
}

/// Spec: OLO_INDEXING 6 ("Building a take": E, B', the paid fixed point, A_w and s_min, absorbers, backups, FOK's
/// maxLeft); BACKEND_API 3.2 (each request's encoded amount, maxLeft and rounding); every case of
/// testdata/engine/ts-a89514f.jsonl, the oracle's own values
#[test]
fn every_take_is_the_oracles() {
    let state = devnet();
    let view = Overlay::new(&state);
    let text = std::fs::read_to_string(testdata().join("engine/ts-a89514f.jsonl")).unwrap();
    let (mut compared, mut went_on) = (0usize, 0usize);
    for line in text.lines() {
        let v: Value = serde_json::from_str(line).unwrap();
        let amount = n(&v, "amount");
        let fixed = match v["kind"].as_str().unwrap() {
            "baseIn" => Fixed::BaseIn(amount),
            "baseOut" => Fixed::BaseOut(amount),
            "quoteIn" => Fixed::QuoteIn(amount),
            _ => Fixed::QuoteOut(amount),
        };
        let market = MarketId(u32::try_from(v["marketId"].as_u64().unwrap()).unwrap());
        let version = VersionNo(u16::try_from(v["version"].as_u64().unwrap()).unwrap());
        let mut req = TakeRequest::new(market, fixed, None);
        req.fok = true;
        req.version = Some(version);
        let got = quote_version(&view, &req, version);
        if let Some(refusal) = v["refusal"].as_str() {
            let err = got.as_ref().err().map(reason);
            // Less than a unit of the best bid: the oracle ends there, the engine goes on to a finer one (BACKEND_API
            // 3.4), whose quote for one wei does not cover the fee.
            if err.as_deref() == Some("SellBelowFee") && refusal == "NothingExecutable" {
                assert_eq!(amount, U256::from(1u8), "{line}");
                went_on += 1;
            } else {
                assert_eq!(err.as_deref(), Some(refusal), "{line}");
            }
        } else {
            let q = got.unwrap_or_else(|e| panic!("{e:?}: {line}"));
            let expected_mode = if v["mode"] == "quote" {
                mode::QUOTE | mode::FOK
            } else {
                mode::FOK
            };
            assert_eq!(
                (q.params.amount, q.params.max_left, q.params.mode),
                (n(&v, "takeAmount"), n(&v, "maxLeft"), expected_mode),
                "{line}"
            );
            let theirs = hex::decode(v["list"].as_str().unwrap()).unwrap();
            let theirs = orders(&TakeList::decode(&theirs).unwrap());
            let ours = orders(&q.list);
            assert_eq!(ours, theirs, "{line}");
            assert_eq!(
                (q.outcome.base, q.outcome.quote_amount),
                (n(&v, "baseAmount"), n(&v, "quoteAmount")),
                "{line}"
            );
            assert_eq!(
                (q.residual, q.complete),
                (n(&v, "residual"), v["complete"].as_bool().unwrap()),
                "{line}"
            );
        }
        compared += 1;
    }
    assert!(compared > 300, "{compared} cases");
    assert_eq!(went_on, 1);
}
