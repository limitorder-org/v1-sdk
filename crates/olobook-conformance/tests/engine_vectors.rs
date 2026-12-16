//! The engine's takes held to the oracle's (testdata/engine/ts-a89514f.jsonl, testdata/README.md "Engine
//! vectors"): on devnet-full's last state, every market, version and side with resting orders, each kind of request at
//! sizes from one wei to past the side's depth, quoted by the oracle with the options the engine's defaults match. The
//! amount, FOK's maxLeft, the mode, the list, the amounts on the quoted book, the residual, completeness and the
//! refusal must be the oracle's. The one rule the documents set otherwise, BACKEND_API 3.4's version choice (the oracle
//! ranks by price), is not exercised: each case names its version.

#![cfg(test)]

use alloy_primitives::{U256, hex};
use olobook_conformance::{blocks, initial_state, meta, testdata};
use olobook_core::engine::EngineError;
use olobook_core::engine::TakeRefusal;
use olobook_core::engine::overlay::Overlay;
use olobook_core::engine::quote::{Fixed, TakeRequest, quote_version};
use olobook_core::protocol::ids::{MarketId, VersionNo};
use olobook_core::protocol::params::mode;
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
        EngineError::NothingExecutable => "NothingExecutable".into(),
        EngineError::Incomplete => "Incomplete".into(),
        EngineError::MaxLeftTooLarge => "MaxLeftTooLarge".into(),
        EngineError::Refused(TakeRefusal::SellBelowFee) => "SellBelowFee".into(),
        EngineError::Refused(TakeRefusal::FokNotFilled) => "FokNotFilled".into(),
        EngineError::Refused(TakeRefusal::AmountOverflow) => "AmountOverflow".into(),
        other => format!("{other:?}"),
    }
}

/// Spec: OLO_INDEXING 6 ("Building a take": E, B', the paid fixed point, A_w and s_min, absorbers, backups, FOK's
/// maxLeft); BACKEND_API 3.2 (each request's encoded amount, maxLeft and rounding); every case of
/// testdata/engine/ts-a89514f.jsonl, the oracle's own values
#[test]
fn every_take_is_the_oracles() {
    let state = devnet();
    let view = Overlay::new(&state);
    let text = std::fs::read_to_string(testdata().join("engine/ts-a89514f.jsonl")).unwrap();
    let mut compared = 0usize;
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
            assert_eq!(err.as_deref(), Some(refusal), "{line}");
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
            assert_eq!(
                hex::encode_prefixed(q.list.encode().unwrap()),
                v["list"].as_str().unwrap(),
                "{line}"
            );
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
}
