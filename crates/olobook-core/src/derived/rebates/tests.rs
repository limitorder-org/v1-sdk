//! Rebates (ALGORITHMS.md 6), worked out by hand on market 1: 300 ppm, a 5,000 bps share; P1 is P = 1, P2 is P = 2.

use alloy_primitives::U256;
use std::collections::BTreeSet;

use super::*;
use crate::derived::coverage::Coverage;
use crate::derived::fixtures::*;
use crate::protocol::ids::{MarketId, Pos, Slot, Tick, VersionNo};
use crate::state::test_support::logs::*;

fn u(v: u64) -> U256 {
    U256::from(v)
}

/// Every fill row the chain's blocks wrote, in block order.
fn fills(chain: &Chain) -> Vec<FillRow> {
    chain
        .outputs
        .values()
        .flat_map(|out| out.rows.fills.clone())
        .collect()
}

/// Spec: API 3.3 (a fill's `base` is `units × 10^q`, its `quote` `quoteDown(base, tick)`); BACKEND_API 3.4 (a quote's
/// fills, `{ tick, base, quote }`); OI 1.2 (worked: 1.23456789e18 is stored as 123,456,789 × 10^10, and at tick
/// 26,234,567, P 2.34567e-9, its quoteDown is 2,895,888,862); OI notation (d ≥ 43: P an integer)
#[test]
fn a_fills_amounts_are_its_stored_base_and_that_bases_quote_rounded_down() {
    assert_eq!(
        fill_amounts(Tick(26_234_567), 10, 123_456_789),
        Ok((U256::from(1_234_567_890_000_000_000u64), u(2_895_888_862)))
    );
    // Tick 39,600,123: d = 44, P = 100,123 × 10 = 1,001,230; 3 base wei are 3,003,690 quote wei.
    assert_eq!(
        fill_amounts(Tick(39_600_123), 0, 3),
        Ok((u(3), u(3_003_690)))
    );
    // A fills row's base and quote are the same numbers: 500,000 (q 0) at P = 2 is 1,000,000.
    let mut chain = listed();
    place(&mut chain, bob(), P2, false, 1_000_000, 2);
    take(&mut chain, alice(), true, 2, 500_000, 1_000_000, 300);
    let fill = fills(&chain).remove(0);
    assert_eq!(
        (fill_base(&fill), fill_quote(&fill)),
        (Ok(u(500_000)), Ok(u(1_000_000)))
    );
}

/// Spec: ALGORITHMS 6 (per fill `floor(feeDown(f, t, feePpm) × makerBps / 10^4)`, the settle's formula over the fill
/// alone, an estimate when a settle pays several fills: the chain floors once over their sum, so it pays at least the
/// sum of their per-fill rebates; unclaimed, pool order: `floor(feeDown(unclaimed, tick, feePpm) × makerBps / 10^4)`,
/// what a claim now pays); 1.1 (`feeDown`); EVENTS 1.8
#[test]
fn per_fill_rebates_and_the_unclaimed_part_of_a_pool_order() {
    let mut chain = listed();
    place(&mut chain, bob(), P2, false, 1_000_000, 2);
    // 500,000 at P = 2: quote 1,000,000, fee 300.
    take(&mut chain, alice(), true, 2, 500_000, 1_000_000, 300);
    let rows = fills(&chain);
    // feeDown(500,000, P2, 300) = 300; floor(300 × 5,000 / 10^4) = 150.
    assert_eq!(fill_rebate(&chain.state, &rows[0]).unwrap(), u(150));
    let position = OrderKey::Pool((MarketId(1), VersionNo(1), Pos(2)));
    // A claim now settles the same 500,000: 150.
    assert_eq!(unclaimed_rebate(&chain.state, position).unwrap(), u(150));
    // On a fresh order, two fills of 3,333: each feeDown(3,333, P2, 300) = floor(6,666 × 300 / 10^6) = floor(1.9998)
    // = 1 and floor(1 × 0.5) = 0 per fill, while a claim of both floors once, on their 6,666 base together.
    let mut chain = listed();
    place(&mut chain, bob(), P2, false, 1_000_000, 2);
    take(&mut chain, alice(), true, 2, 3_333, 6_666, 2);
    take(&mut chain, alice(), true, 2, 3_333, 6_666, 2);
    let rows = fills(&chain);
    assert_eq!(fill_rebate(&chain.state, &rows[0]).unwrap(), U256::ZERO);
    assert_eq!(fill_rebate(&chain.state, &rows[1]).unwrap(), U256::ZERO);
    // feeDown(6,666, P2, 300) = floor(13,332 × 300 / 10^6) = 3; the part floor(3 × 0.5) = 1.
    assert_eq!(unclaimed_rebate(&chain.state, position).unwrap(), u(1));
}

/// Spec: ALGORITHMS 6 (per fill `floor(feeDown(f, t, feePpm) × makerBps / 10^4)`: the fee floors on the fill's exact
/// value, not on its quote rounded down first); 1.1 (`P(t) = (100,000 + j) × 10^(d − 43)`, `feeDown`)
#[test]
fn a_fills_rebate_floors_the_fee_on_its_exact_value() {
    // Tick 34,200,011: d = 38, j = 11, P = 100,011 × 10^−5 = 1.00011.
    let tick = 34_200_011;
    let mut chain = listed();
    place(&mut chain, bob(), tick, false, 1_000_000, 2);
    // A buy of 6,666: Q = 6,666.73326, the quote ceil(Q) = 6,667, the fee ceil(Q × 300 / 10^6) = ceil(2.00002) = 3.
    take(&mut chain, alice(), true, 2, 6_666, 6_667, 3);
    let fill = fills(&chain).remove(0);
    // feeDown(6,666, t, 300) = floor(2.00002) = 2, floor(2 × 5,000 / 10^4) = 1, what the settle of this fill pays.
    // Flooring the fill's quote first, quoteDown(6,666, t) = 6,666, would give floor(6,666 × 300 × 5,000 / 10^10) = 0.
    assert_eq!(fill_quote(&fill), Ok(u(6_666)));
    assert_eq!(fill_rebate(&chain.state, &fill), Ok(u(1)));
    let position = OrderKey::Pool((MarketId(1), VersionNo(1), Pos(2)));
    assert_eq!(unclaimed_rebate(&chain.state, position), Ok(u(1)));
}

/// Spec: ALGORITHMS 6 (unclaimed, batch sub-order: `fee_i = feeDown(fills_i, tick_i, feePpm)`, `part = floor(Σ fee_i
/// × makerBps / 10^4)`, sub-order i's `split(part, fee)_i`); 6.1 (the remainder to the largest fee)
#[test]
fn a_batch_sub_orders_unclaimed_part_is_its_split_share() {
    let mut chain = listed();
    let word = main_word(&[(0, P1, 0, 1_000_000, false), (1, P1, 0, 1_000_000, false)]);
    let set = settlement_word(&[(0, 1_000_000), (1, 1_000_000)]);
    chain.ok(&[vec![batch_updated(
        alice(),
        batch_packed(0, 0b0011, 3, 1, 1),
        word,
        set,
    )]]);
    // 10,000 and 16,667 bought at P = 1: quote 26,667, fee ceil(26,667 × 300 / 10^6) = ceil(8.0001) = 9.
    let bought = TakeEv {
        key: market_key(1, 1),
        taker: bob(),
        buy: true,
        count: 2,
        base: 26_667,
        quote: 26_667,
        fee: 9,
        fills: batch_fills(alice(), 3, &[(0, 0, 10_000), (1, 0, 16_667)]),
    };
    chain.ok(&[vec![bought.ev()]]);
    // fee_0 = floor(3.0) = 3, fee_1 = floor(5.0001) = 5; part = floor(8 × 0.5) = 4; floors 1 (1.5) and 2 (2.5), the
    // remainder 1 to the larger fee: 1 and 3 (settle(r) alone would give 1 and 2).
    let slot = (MarketId(1), VersionNo(1), alice(), Slot(3));
    assert_eq!(
        unclaimed_rebate(&chain.state, OrderKey::Batch(slot, 0)).unwrap(),
        u(1)
    );
    assert_eq!(
        unclaimed_rebate(&chain.state, OrderKey::Batch(slot, 1)).unwrap(),
        u(3)
    );
}

/// Spec: ALGORITHMS 6 (24h rebate: Σ per fill over the owner's fills with block_time in the last 24 hours; the 15-minute
/// cells of the hover card's 96 segments, with the fill count and Σ quoteDown(f, t)); 1.5 (null unless covered); 5
#[test]
fn the_24h_rebate_and_its_cells() {
    let mut chain = listed();
    place(&mut chain, bob(), P2, false, 2_000_000, 2);
    take(&mut chain, alice(), true, 2, 100_000, 200_000, 60);
    wait(&mut chain, 86_400);
    // 500,000 then, 1,000 seconds later, 100,000 at P = 2: rebates 150 and floor(feeDown(100,000, P2, 300) × 0.5) =
    // floor(60 × 0.5) = 30.
    take(&mut chain, alice(), true, 2, 500_000, 1_000_000, 300);
    wait(&mut chain, 1_000 - 12);
    take(&mut chain, alice(), true, 2, 100_000, 200_000, 60);
    let start = chain.state.book().cursor().time - 86_400;
    let scope = Scope {
        owner: bob(),
        markets: BTreeSet::from([MarketId(1)]),
    };
    let complete = Coverage {
        history_from_block: 100,
        history_from_time: 0,
        start_block: 100,
    };
    let rows = fills(&chain);
    // The first fill is more than a day old.
    assert_eq!(
        rebate_24h(&chain.state, &scope, &rows, &complete).unwrap(),
        Some(u(180))
    );
    let cells = cells_15m(&chain.state, &scope, &rows, &complete)
        .unwrap()
        .unwrap();
    assert_eq!(cells.len(), 96);
    // The last fill is at now, the end of cell 96; the one before is 1,000 s earlier: 85,400 s after start, in cell
    // ceil(85,400 / 900) = 95.
    assert_eq!(
        cells[95],
        Cell {
            rebate: u(30),
            fills: 1,
            volume: u(200_000)
        }
    );
    assert_eq!(
        cells[94],
        Cell {
            rebate: u(150),
            fills: 1,
            volume: u(1_000_000)
        }
    );
    assert_eq!(cells.iter().map(|c| c.fills).sum::<u32>(), 2);
    // A history imported after the window's start does not cover it: null, never a partial sum.
    let imported = Coverage {
        history_from_block: 104,
        history_from_time: start + 1,
        start_block: 100,
    };
    assert_eq!(
        rebate_24h(&chain.state, &scope, &rows, &imported).unwrap(),
        None
    );
    assert_eq!(
        cells_15m(&chain.state, &scope, &rows, &imported).unwrap(),
        None
    );
    // Alice made none of these fills.
    let hers = Scope {
        owner: alice(),
        ..scope
    };
    assert_eq!(
        rebate_24h(&chain.state, &hers, &rows, &complete).unwrap(),
        Some(U256::ZERO)
    );
}

/// Spec: ALGORITHMS 6 (the 24h rebate over the owner's fills as maker), 1.3 (an owner's orders and fills are its own
/// and its Broker clones'); EVENTS 1.4 (attribution)
#[test]
fn a_clones_fills_are_its_owners() {
    let mut chain = listed();
    with_clone(&mut chain);
    place(&mut chain, clone(), P2, false, 1_000_000, 2);
    take(&mut chain, alice(), true, 2, 500_000, 1_000_000, 300);
    let scope = Scope {
        owner: owner(),
        markets: BTreeSet::from([MarketId(1)]),
    };
    let complete = Coverage {
        history_from_block: 100,
        history_from_time: 0,
        start_block: 100,
    };
    // The clone's fill of 500,000 at P = 2 is the owner's: 150 (ALGORITHMS 6, per fill).
    assert_eq!(
        rebate_24h(&chain.state, &scope, &fills(&chain), &complete).unwrap(),
        Some(u(150))
    );
}

/// Spec: ALGORITHMS 6 (the 24h sums take the fills with block_time in `(now − 86,400, now]`), 1.2 (the window), 5 (the
/// cells' segments `(start + (k − 1) × 900, start + k × 900]`)
#[test]
fn a_fill_a_day_old_is_outside_the_24h_rebate() {
    let mut chain = listed();
    place(&mut chain, bob(), P2, false, 1_000_000, 2);
    take(&mut chain, alice(), true, 2, 500_000, 1_000_000, 300);
    // A block exactly a day after the fill: start = now − 86,400 is the fill's time.
    wait(&mut chain, 86_400 - 12);
    chain.ok(&[]);
    let scope = Scope {
        owner: bob(),
        markets: BTreeSet::from([MarketId(1)]),
    };
    let complete = Coverage {
        history_from_block: 100,
        history_from_time: 0,
        start_block: 100,
    };
    let rows = fills(&chain);
    assert_eq!(
        rows[0].block_time,
        chain.state.book().cursor().time - 86_400
    );
    assert_eq!(
        rebate_24h(&chain.state, &scope, &rows, &complete).unwrap(),
        Some(U256::ZERO)
    );
}

/// Spec: ALGORITHMS 6 (a cell's two sums and the 24h rebate are held at 2^256 − 1: a fill of 7 × 10^40 at tick
/// 66,599,999, P = 999,999 × 10^30, is a quote of 6,999,993 × 10^70 and a rebate of half its 300 ppm, 1,049,998,950 ×
/// 10^64; two fills pass 256 bits in quote, 11,028 in rebate, one cell's and so the day's; what fits is exact)
#[test]
fn the_24h_sums_are_held() {
    let e = |n: u64, exp: u32| u(n) * U256::from(10u8).pow(U256::from(exp));
    let mut chain = listed();
    place(&mut chain, bob(), P2, false, 2_000_000, 2);
    take(&mut chain, alice(), true, 2, 100_000, 200_000, 60);
    wait(&mut chain, 1_000);
    chain.ok(&[]);
    let small = fills(&chain).remove(0);
    let now = chain.state.book().cursor().time;
    let large = FillRow {
        tick: Tick(66_599_999),
        units: 700_000_000,
        q: 32,
        block_time: now,
        ..small.clone()
    };
    assert_eq!(fill_quote(&large), Ok(e(6_999_993, 70)));
    let part = e(1_049_998_950, 64);
    let scope = Scope {
        owner: bob(),
        markets: BTreeSet::from([MarketId(1)]),
    };
    let complete = Coverage {
        history_from_block: 100,
        history_from_time: 0,
        start_block: 100,
    };
    // The small fill, 1,000 seconds before, is in the cell before: 30.
    for (count, rebate, day) in [
        (2, part + part, part + part + u(30)),
        (11_028, U256::MAX, U256::MAX),
    ] {
        let mut rows = vec![large.clone(); count];
        rows.push(small.clone());
        let cells = cells_15m(&chain.state, &scope, &rows, &complete)
            .unwrap()
            .unwrap();
        assert_eq!((cells[95].rebate, cells[95].volume), (rebate, U256::MAX));
        assert_eq!((cells[94].rebate, cells[94].volume), (u(30), u(200_000)));
        assert_eq!(
            rebate_24h(&chain.state, &scope, &rows, &complete),
            Ok(Some(day))
        );
    }
}
