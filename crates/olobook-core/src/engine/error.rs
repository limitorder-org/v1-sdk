//! The engine's errors (OLO_INDEXING 3, the refusals in order): what the book would refuse a take with, and what the
//! engine cannot build.

use alloy_primitives::U256;
use thiserror::Error;

use crate::protocol::error::ArithmeticError;
use crate::protocol::ids::{MarketId, VersionNo};

/// What the book refuses a take or a takeThenRest with (OLO_INDEXING 3, "Refusals, in order").
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum TakeRefusal {
    /// A mode bit the entry does not take.
    #[error("BadFlags")]
    BadFlags,
    /// An amount of 0.
    #[error("ZeroSize")]
    ZeroSize,
    /// The exact sum at its lowest decade reaching 2^235, or a quote budget past 2^126.
    #[error("AmountOverflow")]
    AmountOverflow,
    /// Fill or kill with more left than maxLeft.
    #[error("FokNotFilled")]
    FokNotFilled,
    /// A sell whose fee is at least its quote.
    #[error("SellBelowFee")]
    SellBelowFee,
    /// An order to rest at a tick that is no maker tick: a takeThenRest's with something left, a place's, an amend's or
    /// one of a ladder's.
    #[error("TickOutOfRange")]
    TickOutOfRange,
    /// A takeThenRest whose rest rests and whose key is not its market's K exactly.
    #[error("UnknownMarket")]
    UnknownMarket,
    /// A rest whose position and every probe are busy.
    #[error("SlotBusy")]
    SlotBusy,
    /// Arithmetic the book's bounds rule out.
    #[error(transparent)]
    Arithmetic(#[from] ArithmeticError),
}

/// What the engine cannot build or compute. New ones may come in a minor version: a caller's match keeps an arm for
/// others.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum EngineError {
    /// A market the state does not hold.
    #[error("unknown market {0}")]
    UnknownMarket(MarketId),
    /// A version the state does not hold.
    #[error("unknown version {1} of market {0}")]
    UnknownVersion(MarketId, VersionNo),
    /// The book would refuse the call built.
    #[error("the book would refuse the call: {0}")]
    Refused(#[from] TakeRefusal),
    /// No order on offer to the request (OLO_INDEXING 6: a request with nothing executable is refused).
    #[error("nothing executable")]
    NothingExecutable,
    /// Orders on offer, but the request is less than a unit of the best and of any near it (BACKEND_API 1.5).
    #[error("less than one unit of any order")]
    BelowUnit,
    /// No market of a swap's two tokens (BACKEND_API 3.7).
    #[error("no market of the two tokens")]
    NoMarket,
    /// The best take of a swap's input runs out of orders before that is spent (BACKEND_API 3.7).
    #[error("not enough orders for the input")]
    InsufficientDepth {
        /// What that take spends, or less, so that a swap of as much is not refused: 0 when no market has an order, so
        /// that nothing can be swapped, and none when the few amounts tried found no such amount.
        max_amount_in: Option<U256>,
    },
    /// The router's auto amount, 0, asked for an exact output, which is no amount of an input (BACKEND_API 3.7).
    #[error("the auto amount is of an exact input")]
    AutoExactOut,
    /// A quote that allows more flips than a take may carry, `quote::MAX_FLIPS` (BACKEND_API 1.5, 3.3, `maxFlips`).
    #[error("maxFlips {0} is more than a take may carry")]
    TooManyFlips(u8),
    /// An exact output the book cannot meet.
    #[error("the book cannot meet the exact output")]
    Incomplete,
    /// FOK's tolerance past 2^77 − 1 while the quoted book's left does not fit (OLO_INDEXING 6).
    #[error("FOK's tolerance passes 77 bits")]
    MaxLeftTooLarge,
    /// A buy whose exact quote reaches the AmountOverflow threshold (OLO_INDEXING 6: a quote refuses beyond it).
    #[error("the take's quote reaches the AmountOverflow threshold")]
    AmountOverflowRisk,
    /// A LIMIT_MAKER that would cross at the view (BACKEND_API 1.5, -2010).
    #[error("the order would cross")]
    WouldCross,
    /// An order whose stored amount is worth less than minQuote at its tick (OLO_INDEXING 1.2, SizeOutOfRange).
    #[error("below minQuote")]
    BelowMinQuote,
    /// An amend of an order of a version that is not the current one (OLO_INDEXING 3, modify: MarketFrozen).
    #[error("MarketFrozen")]
    MarketFrozen,
    /// No free position for a place.
    #[error("no free position")]
    NoFreePosition,
    /// Arithmetic past its bounds.
    #[error(transparent)]
    Arithmetic(#[from] ArithmeticError),
}
