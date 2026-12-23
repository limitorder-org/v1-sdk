//! How long a quote takes (TRANSACTIONS 3, "The work"), measured by hand:
//!
//! ```text
//! cargo test --release -p olobook-core --lib -- --ignored --nocapture speed
//! ```

use alloy_primitives::U256;

use super::u;
use crate::engine::fixtures::*;
use crate::engine::gas::GasPrice;
use crate::engine::overlay::Overlay;
use crate::engine::quote::{TakeRequest, quote, quote_by_price, suggested_bounds};
use crate::protocol::ids::{MarketId, VersionNo};
use crate::protocol::intent::Fixed;
use crate::state::test_support::logs::{Chain, alice, bob};

/// Asks of mixed sizes, one tick apart, each worth 5 to 2,000 whole quote tokens, and 64 pairs with a flip pending
/// among them.
fn deep(orders: u32) -> Chain {
    let mut chain = hosting(500);
    for i in 0..orders {
        // A spread of sizes from a fixed multiplier: 5 to 2,000 quote tokens at a price near 2.35.
        let usd = 5 + u64::from(i) * 7_919 % 1_995;
        rest(
            &mut chain,
            alice(),
            ASK + i,
            false,
            u(usd * 1_000_000 * 100 / 235 + u64::from(i)),
            10_000 + i,
        );
    }
    for id in 1..=64 {
        let added = u(u64::from(id) * 37_000_001);
        pending_ask(&mut chain, id, (ASK + id * 15, added, U256::ZERO), id * 2);
    }
    chain
}

/// The live side with the most on offer in testdata/engine/app-takes.txt, what a sale of WETH on Ethereum meets: 8 bids
/// and 26 flips that would add to one, each from an ask leg Bob filled.
fn live() -> Chain {
    let text = include_str!("../../../../../../testdata/engine/app-takes.txt");
    let from_the_book = text
        .lines()
        .skip_while(|line| !line.starts_with("book 1/1/v2 sell"));
    let orders = from_the_book
        .skip(1)
        .take_while(|line| line.starts_with("order "));
    let mut chain = hosting(500);
    for (i, line) in (1u32..).zip(orders) {
        let words: Vec<&str> = line.split(' ').collect();
        let word = |at: usize| words[at].parse::<u64>().unwrap();
        let tick = u32::try_from(word(2)).unwrap();
        let amount = u(word(4)) * U256::from(10u8).pow(u(word(3)));
        if words[1] == "flip" {
            // An ask leg near the bid's own price: its proceeds buy about what it held.
            host(
                &mut chain,
                i,
                1,
                (tick, U256::ZERO, 2 * i),
                (tick + 20_000, amount, 2 * i + 1),
            );
            fill(&mut chain, 2 * i + 1, 1, amount);
        } else {
            rest(&mut chain, bob(), tick, true, amount, 10_000 + i);
        }
    }
    chain
}

#[expect(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "a measurement reads a clock; the core it measures does not"
)]
fn timed<T>(name: &str, run: impl Fn() -> T) -> T {
    let mut best = std::time::Duration::MAX;
    for _ in 0..20 {
        let start = std::time::Instant::now();
        run();
        best = best.min(start.elapsed());
    }
    println!("{name}: {best:?}");
    run()
}

/// Spec: TRANSACTIONS 3 ("The work")
#[test]
#[ignore = "a measurement, for a release build run by hand"]
fn speed_on_a_live_book() {
    let chain = live();
    let view = Overlay::new(&chain.state);
    // 1 and 2 ETH: the resting bids hold about 0.5.
    for amount in [1u64, 2] {
        let mut req = TakeRequest::new(MarketId(1), Fixed::BaseIn(u(amount * 10u64.pow(18))), None);
        req.gas = GasPrice::new(u(23), u(100));
        req.max_flips = 64;
        let q = timed(&format!("live book, {amount} ETH"), || {
            quote(&view, &req).unwrap()
        });
        println!(
            "  {} orders, {} flips",
            q.outcome.fills.len(),
            q.flips.len()
        );
    }
}

/// Spec: TRANSACTIONS 3 ("The work")
#[test]
#[ignore = "a measurement, for a release build run by hand"]
fn speed() {
    let chain = deep(1_000);
    let view = Overlay::new(&chain.state);
    // 0.156 gwei with ETH at 1,500 USD, a wei of a 6-decimal stablecoin for 4.3 gas; and a hundred times that.
    for (gas, price) in [
        ("live gas", (23, 100)),
        ("100 times", (23, 1)),
        ("none", (0, 1)),
    ] {
        for (kind, fixed) in [
            ("buy base", Fixed::BaseOut(u(200_000_000_000))),
            ("buy base, all of it", Fixed::BaseOut(u(420_000_000_000))),
            ("buy for quote", Fixed::QuoteIn(u(470_000_000_000))),
        ] {
            let mut req = TakeRequest::new(MarketId(1), fixed, None);
            req.gas = GasPrice::new(u(price.0), u(price.1));
            req.max_flips = 64;
            let q = timed(&format!("{gas}, {kind}"), || quote(&view, &req).unwrap());
            println!(
                "  {} orders, {} flips, gas {}",
                q.outcome.fills.len(),
                q.flips.len(),
                q.gas
            );
            timed("  by price", || {
                quote_by_price(&view, &req, VersionNo(1)).unwrap()
            });
            timed("  bounds", || {
                suggested_bounds(&view, &req, &q, 50, true).unwrap()
            });
        }
    }
}

/// A thousand orders on the asks, and `pairs` that wait beside them: each with a place of its own, `apart` from the
/// next, but for the first `shared`, which wait for one that `busy` of its 8 positions leave free.
fn beside_waiting_pairs(pairs: u32, (shared, busy): (u32, usize), apart: u32) -> Chain {
    let mut chain = hosting(500);
    for i in 0..1_000 {
        let pos = 1_000_000 + i;
        rest(&mut chain, bob(), ASK + i, false, u(500_000_000), pos);
    }
    for id in 1..=pairs {
        let bid = (
            BID - 1_000,
            u(1_000_000_000 + u64::from(id)),
            2_000_000 + 20 * id,
        );
        let place = if id <= shared { 5 } else { 100 + apart * id };
        host(
            &mut chain,
            id,
            1,
            bid,
            (ASK + id % 1_000, U256::ZERO, place),
        );
        fill(&mut chain, bid.2, 1, bid.1);
    }
    // Bids under every ask hold the positions past it, then its own.
    for pos in (5..=12).rev().take(busy) {
        rest(&mut chain, alice(), BID - 5_000, true, u(1_000_000), pos);
    }
    chain
}

/// Spec: TRANSACTIONS 3 ("The work", "Flips"): a thousand pairs waiting on one side, and twenty thousand, each with a
/// place of its own, but for two of them, or all for one place, which one or none finds free
#[test]
#[ignore = "a measurement, run by hand in release"]
fn speed_with_many_waiting_pairs() {
    for pairs in [1_000, 20_000] {
        for (name, shared, apart) in [
            ("each its place", (0, 0), 20),
            ("two for one place", (2, 7), 20),
            ("two for one place, the others side by side", (2, 7), 1),
            ("all for one place", (pairs, 7), 20),
            ("none a place", (pairs, 8), 20),
        ] {
            let chain = beside_waiting_pairs(pairs, shared, apart);
            let view = Overlay::new(&chain.state);
            for (gas, price) in [("live gas", (23, 100)), ("none", (0, 1))] {
                let name = format!("{pairs} pairs, {name}, {gas}");
                let fixed = Fixed::BaseOut(u(200_000_000_000));
                let mut req = TakeRequest::new(MarketId(1), fixed, None);
                req.gas = GasPrice::new(u(price.0), u(price.1));
                let without = timed(&format!("{name}, no flip"), || quote(&view, &req).unwrap());
                req.max_flips = 64;
                let q = timed(&format!("{name}, 64 flips"), || quote(&view, &req).unwrap());
                let (orders, flips) = (q.outcome.fills.len(), q.flips.len());
                println!("  {orders} orders, {flips} flips");
                assert!(without.flips.is_empty());
            }
        }
    }
}
