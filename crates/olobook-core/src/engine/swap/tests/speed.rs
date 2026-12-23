//! How long a swap's plan takes over three markets (TRANSACTIONS 3, "Swaps"), measured by hand:
//!
//! ```text
//! cargo test --release -p olobook-core --lib -- --ignored --nocapture speed
//! ```

use super::*;

/// Spec: TRANSACTIONS 3 ("The work"; "Swaps", "The market")
#[test]
#[ignore = "a measurement, for a release build run by hand"]
#[expect(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "a measurement reads a clock; the core it measures does not"
)]
fn speed_of_a_swap() {
    // Three markets of the pair, 1,000 asks in each, and 64 pairs with a flip pending in the first.
    let mut chain = hosting(500);
    let size = |i: u32| u(2_000_000 + u64::from(i) * 7_919 % 997 * 850_000 + u64::from(i));
    for i in 0..1_000 {
        rest(&mut chain, bob(), ASK + i, false, size(i), 10_000 + i);
    }
    for id in 1..=64 {
        let added = u(u64::from(id) * 37_000_001);
        pending_ask(&mut chain, id, (ASK + id * 15, added, U256::ZERO), id * 2);
    }
    for market in [2, 3] {
        list(&mut chain, market, 500, false);
        for i in 0..1_000 {
            rest_in(&mut chain, market, (ASK + market + i, false), size(i), i);
        }
    }
    let view = Overlay::new(&chain.state);
    for (name, gas) in [("live gas", (23, 100)), ("100 times", (23, 1))] {
        let context = ctx(Some(gas));
        let req = swap(QUOTE, 700_000_000_000);
        let mut best = std::time::Duration::MAX;
        for _ in 0..20 {
            let start = std::time::Instant::now();
            plan(&view, &req, &context).unwrap();
            best = best.min(start.elapsed());
        }
        let plan = plan(&view, &req, &context).unwrap();
        let take = plan.build.estimated.unwrap();
        println!("{name}: {best:?}, {} orders", take.fills.len());
    }
}
