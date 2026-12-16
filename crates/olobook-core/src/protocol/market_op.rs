//! One book operation on one market, as the book's own entries take it and as a Broker's bulk carries it
//! (OLO_INDEXING 3: `place`, `modify`, `cancel`, `claim`, `take`, `takeThenRest`, `manageBatchSubs`; IBROKER `OpKind`:
//! Place, Modify, Cancel, Claim, Take, TakeAndRest, Batch): the market word `k` and the entry's typed params.

use alloy_primitives::U256;

use crate::protocol::params::{
    BatchParams, ModifyParams, ParamsError, PlaceParams, RestParams, SettleParams, TakeParams,
    amount_words,
};
use crate::protocol::take_list::TakeList;

/// A book operation and its market word.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MarketOp {
    /// `place(K, p)`.
    Place {
        /// The market word.
        k: U256,
        /// The params.
        p: PlaceParams,
    },
    /// `modify(K, p)` (a Broker's `amend`).
    Modify {
        /// The market word.
        k: U256,
        /// The params.
        p: ModifyParams,
    },
    /// `cancel(K, p)`.
    Cancel {
        /// The market word.
        k: U256,
        /// The params.
        p: SettleParams,
    },
    /// `claim(K, p)`.
    Claim {
        /// The market word.
        k: U256,
        /// The params.
        p: SettleParams,
    },
    /// `take(K, list, p)`.
    Take {
        /// The market word.
        k: U256,
        /// The list.
        list: TakeList,
        /// The params.
        p: TakeParams,
    },
    /// `takeThenRest(K, list, p)` (a Broker's TakeAndRest).
    TakeThenRest {
        /// The market word.
        k: U256,
        /// The list.
        list: TakeList,
        /// The params.
        p: RestParams,
    },
    /// `manageBatchSubs(K, p, amountWords)` (a Broker's `manageBatch`, Batch).
    Batch {
        /// The market word.
        k: U256,
        /// The params.
        p: BatchParams,
        /// The four orders' amounts.
        amounts: [U256; 4],
    },
}

impl MarketOp {
    /// The market word.
    pub fn k(&self) -> U256 {
        match self {
            Self::Place { k, .. }
            | Self::Modify { k, .. }
            | Self::Cancel { k, .. }
            | Self::Claim { k, .. }
            | Self::Take { k, .. }
            | Self::TakeThenRest { k, .. }
            | Self::Batch { k, .. } => *k,
        }
    }

    /// The params word.
    pub fn params(&self) -> Result<U256, ParamsError> {
        match self {
            Self::Place { p, .. } => p.encode(),
            Self::Modify { p, .. } => p.encode(),
            Self::Cancel { p, .. } | Self::Claim { p, .. } => p.encode(),
            Self::Take { p, .. } => p.encode(),
            Self::TakeThenRest { p, .. } => p.encode(),
            Self::Batch { p, .. } => p.encode(),
        }
    }

    /// A batch operation's two amount words.
    pub fn amount_words(&self) -> Result<Option<[U256; 2]>, ParamsError> {
        match self {
            Self::Batch { amounts, .. } => amount_words(*amounts).map(Some),
            Self::Place { .. }
            | Self::Modify { .. }
            | Self::Cancel { .. }
            | Self::Claim { .. }
            | Self::Take { .. }
            | Self::TakeThenRest { .. } => Ok(None),
        }
    }

    /// A take's list.
    pub fn list(&self) -> Option<&TakeList> {
        match self {
            Self::Take { list, .. } | Self::TakeThenRest { list, .. } => Some(list),
            Self::Place { .. }
            | Self::Modify { .. }
            | Self::Cancel { .. }
            | Self::Claim { .. }
            | Self::Batch { .. } => None,
        }
    }
}
