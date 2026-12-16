//! The derived layer's errors (CONTRIBUTING.md R16, R17): what a number could not be computed from, with the entity
//! it was asked of (ALGORITHMS.md 1).

use thiserror::Error;

use crate::protocol::error::ArithmeticError;
use crate::protocol::ids::{MarketId, TokenId, VersionNo};
use crate::state::formulas::flip::FlipPendingError;

/// Why a derived number could not be computed. A number the documents define as unknown (null) is not an error: it
/// is a `None` of the function's result.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum DerivedError {
    /// An exact computation failed: a division by 0, or an amount past 256 bits where one must fit.
    #[error("arithmetic: {0}")]
    Arithmetic(#[from] ArithmeticError),
    /// The state has no market of this id.
    #[error("no market {0:?}")]
    UnknownMarket(MarketId),
    /// The market has no such version.
    #[error("market {market:?} has no version {version:?}")]
    UnknownVersion {
        /// The market.
        market: MarketId,
        /// The version asked for.
        version: VersionNo,
    },
    /// The state has no token of this id.
    #[error("no token {0:?}")]
    UnknownToken(TokenId),
    /// A fill given with the record of another order or incarnation than the one it filled.
    #[error("a fill given with another order's record")]
    RecordMismatch,
    /// A take of no base, which no logged Take is (EVENTS.md 7.3: both amounts are above 0).
    #[error("a take of no base has no price")]
    TakeOfNoBase,
    /// A window that starts before unix time 0.
    #[error("a window of {range} seconds before {now}")]
    BeforeEpoch {
        /// The window's end.
        now: u64,
        /// Its length.
        range: u64,
    },
}

impl From<FlipPendingError> for DerivedError {
    fn from(error: FlipPendingError) -> Self {
        match error {
            FlipPendingError::Arithmetic(e) => Self::Arithmetic(e),
            FlipPendingError::UnknownMarket(market) => Self::UnknownMarket(market),
        }
    }
}
