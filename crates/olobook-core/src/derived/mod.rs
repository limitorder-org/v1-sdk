//! The derived layer (v1-indexing-service docs/ARCHITECTURE.md, "The Rust workspace in v1-sdk"; ALGORITHMS.md
//! 0, 1): every derived number, from the state and, for the indexing service's numbers, from its history rows given as
//! the core's typed rows. It reuses `state::formulas` and never re-implements them. Pure computation, as the whole core
//! is (CONTRIBUTING.md R2); "now" is the state's cursor time, never a clock (ALGORITHMS.md 1.2).
//!
//! | ALGORITHMS.md | Module |
//! | --- | --- |
//! | 1.1, 1.4 | [`rational`] |
//! | 1.5 | [`coverage`] |
//! | 2 | [`prices`] |
//! | 3 | [`day`] |
//! | 4 | [`usd`] |
//! | 5 | [`lines`] |
//! | 6 | [`rebates`] |
//! | 7 | [`balances`], [`owed`] |
//! | 8.3 | [`svt`] |
//! | 9 | [`apr`] |
//! | 10 | [`history`] |
//! | 11 | [`hosting`] |

pub mod apr;
pub mod balances;
pub mod coverage;
pub mod day;
pub mod error;
pub mod history;
pub mod hosting;
pub mod lines;
pub mod owed;
pub mod prices;
pub mod rational;
pub mod rebates;
pub mod svt;
pub mod usd;
mod window;

#[cfg(test)]
pub(crate) mod fixtures;

pub use error::DerivedError;
pub use rational::Rational;
