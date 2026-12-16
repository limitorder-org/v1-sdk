//! A quote and a build's answer read from bodies written by hand from BACKEND_API 3.4 and 3.6.

use alloy_primitives::U256;
use olobook_core::protocol::ids::{MarketId, Pos, Tick, VersionNo};
use serde_json::{Value, json};

use super::super::*;
use super::{grown, refused_without, view};

/// A wallet's exact-out buy of 300 base (BACKEND_API 3.2, 3.4): two fills, the router's bounds and the rounding an
/// exact output needs, `maxExtraOut`, alone.
fn quote() -> Value {
    json!({
        "view": view(), "marketId": 4, "version": 2,
        "fills": [{ "tick": 4_190, "base": "100", "quote": "41" }, { "tick": 4_210, "base": "200", "quote": "84" }],
        "amountIn": "126", "amountOut": "300", "averagePrice": "0.416666666666666666", "fee": "1",
        "suggestedBounds": { "limitTick": 4_230, "maxIn": "128", "minOut": "300", "maxExtraOut": "0" },
    })
}

/// Spec: BACKEND_API 3.4 (`quote`: `view`, `marketId`, `version`, `fills` each `{ tick, base, quote }`, `amountIn`,
/// `amountOut`, `averagePrice`, `fee`, and `suggestedBounds`: `limitTick`, the router's `maxIn` and `minOut` (null for
/// the book's own funding), and the one rounding bound the request needs)
#[test]
fn a_quote_reads_its_fills_and_suggested_bounds() {
    let read = BackendQuote::read(&quote()).unwrap();
    assert_eq!(
        (read.view.block, read.market_id, read.version),
        (587, MarketId(4), VersionNo(2))
    );
    assert_eq!(
        read.fills,
        [
            QuoteFill {
                tick: Tick(4_190),
                base: U256::from(100u8),
                quote: U256::from(41u8),
            },
            QuoteFill {
                tick: Tick(4_210),
                base: U256::from(200u8),
                quote: U256::from(84u8),
            },
        ]
    );
    assert_eq!(
        (read.amount_in, read.amount_out, read.fee),
        (U256::from(126u8), U256::from(300u16), U256::from(1u8))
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
    assert_eq!(
        BackendQuote::read(&grown(&quote(), &["fills"])).unwrap(),
        read
    );
    // The book's own funding: no router bounds; nothing fills: no limit.
    let mut book = quote();
    book["suggestedBounds"] =
        json!({ "limitTick": null, "maxIn": null, "minOut": null, "maxUnsold": "3" });
    let bounds = BackendQuote::read(&book).unwrap().suggested_bounds;
    assert_eq!(
        (bounds.limit_tick, bounds.max_in, bounds.max_unsold),
        (None, None, Some(U256::from(3u8)))
    );
    refused_without(&quote(), "suggestedBounds", BackendQuote::read);
}

/// Spec: BACKEND_API 3.6 (`enforced` `{ limitTick, maxIn, minOut, deadline }`, each null where the entry has none;
/// `estimated` `{ fills, base, quote, fee, averagePrice, crosses, expectedVersion, expectedPosition }`, each fill
/// `{ tick, q, units }`; `simulation` `{ ok, block, revertReason }`)
#[test]
fn a_builds_enforced_estimated_and_simulation_read() {
    let enforced = json!({ "limitTick": 4_210, "maxIn": "128", "minOut": "300", "deadline": null });
    assert_eq!(
        Enforced::read(&enforced).unwrap(),
        Enforced {
            limit_tick: Some(Tick(4_210)),
            max_in: Some(U256::from(128u8)),
            min_out: Some(U256::from(300u16)),
            deadline: None,
        }
    );
    let take = json!({
        "fills": [{ "tick": 4_190, "q": 0, "units": 100 }], "base": "100", "quote": "41", "fee": "1",
        "averagePrice": "0.410000000000000000", "crosses": null, "expectedVersion": null, "expectedPosition": null,
    });
    let read = Estimated::read(&grown(&take, &["fills"])).unwrap();
    assert_eq!(
        read.fills,
        [EstimatedFill {
            tick: Tick(4_190),
            q: 0,
            units: 100,
        }]
    );
    assert_eq!((read.base, read.crosses), (Some(U256::from(100u8)), None));
    let place = json!({
        "fills": [], "base": null, "quote": null, "fee": null, "averagePrice": null, "crosses": false,
        "expectedVersion": 2, "expectedPosition": 17,
    });
    let read = Estimated::read(&place).unwrap();
    assert_eq!(
        (read.crosses, read.expected_version, read.expected_position),
        (Some(false), Some(VersionNo(2)), Some(Pos(17)))
    );
    let reverted = json!({ "ok": false, "block": 587, "revertReason": "SlotBusy" });
    assert_eq!(
        Simulation::read(&reverted).unwrap(),
        Simulation {
            ok: false,
            block: 587,
            revert_reason: Some("SlotBusy".into()),
        }
    );
    refused_without(&place, "crosses", Estimated::read);
    refused_without(&reverted, "ok", Simulation::read);
}
