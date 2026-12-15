//! The reducer (EVENTS.md 4 to 8): applies a block's logs to the state, each event by one handler that checks
//! everything first and then writes through the journal (CONTRIBUTING.md R10, R11).

mod batch;
mod block;
mod clone;
mod context;
mod crossing;
mod epilogue;
mod flows;
mod market;
mod ops;
mod periphery;
mod pool;
mod prologue;
mod records;
mod rows;
mod settings;
mod strategy;
mod take;
mod terms;
#[cfg(test)]
mod tests;

pub use block::{BlockInput, BlockOutput, BookTransfer};
pub use flows::{Flow, Flows};
pub(crate) use terms::attr;
