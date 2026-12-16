//! The formula fragments the reducer computes as it applies events (ALGORITHMS.md 0: numbers that need history are
//! computed when their event is applied, by `state::formulas`): exact prices and a market's mid (2), a placement's
//! Saved vs taking reference (8.2), the hourly values (9.2) with the flip-pending legs' JIT orders they count (7.3), the
//! value of a Hosting's transfers (11.2), and a settle's amounts with the split of a batch call's maker part (EVENTS.md
//! 1.8; 6.1). The derived layer reuses them.

pub(crate) mod flip;
pub(crate) mod hosting;
pub(crate) mod hourly;
pub(crate) mod price;
pub(crate) mod settle;
pub(crate) mod svt;
