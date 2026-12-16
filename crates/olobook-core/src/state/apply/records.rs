//! What every order record shares (EVENTS.md 1.7, 1.8; OLO_INDEXING 5.4): the per-token proceeds and refunds, the
//! status of a live record, a settle's amounts, and the fee pot it feeds (OLO_INDEXING 5.5). Amounts are checked:
//! a sum past 256 bits is an error, never a wrap (CONTRIBUTING.md R18).

use alloy_primitives::U256;

use crate::protocol::error::ArithmeticError;
use crate::protocol::ids::TokenId;
use crate::state::apply::context::LogAt;
use crate::state::deployment::{DeploymentState, FeePots};
use crate::state::error::ApplyError;
use crate::state::types::{BatchOrder, BatchStatus, PoolOrder, PoolStatus};

/// `a + b`.
pub(crate) fn add(a: U256, b: U256, op: &'static str) -> Result<U256, ArithmeticError> {
    a.checked_add(b).ok_or(ArithmeticError { op })
}

/// `a − b`, refusing a negative result.
pub(crate) fn sub(a: U256, b: U256, op: &'static str) -> Result<U256, ArithmeticError> {
    a.checked_sub(b).ok_or(ArithmeticError { op })
}

/// The per-token totals of a record (EVENTS.md 1.7), by its side at the moment.
pub(crate) trait Totals {
    /// add_proceeds(r, x): an ask's quote, a bid's base.
    fn add_proceeds(&mut self, x: U256) -> Result<(), ArithmeticError>;
    /// add_refund(r, x): an ask's base, a bid's quote.
    fn add_refund(&mut self, x: U256) -> Result<(), ArithmeticError>;
    /// A settle paid to the record: `unclaimed −= f`, `claimed_total += f`, its proceeds, `maker_part_total += part`.
    fn pay(&mut self, filled: U256, proceeds: U256, part: U256) -> Result<(), ArithmeticError>;
}

macro_rules! totals {
    ($($record:ty),*) => {$(
        impl Totals for $record {
            fn add_proceeds(&mut self, x: U256) -> Result<(), ArithmeticError> {
                if self.is_bid {
                    self.proceeds_base_total = add(self.proceeds_base_total, x, "proceeds")?;
                } else {
                    self.proceeds_quote_total = add(self.proceeds_quote_total, x, "proceeds")?;
                }
                Ok(())
            }

            fn add_refund(&mut self, x: U256) -> Result<(), ArithmeticError> {
                if self.is_bid {
                    self.refunded_quote_total = add(self.refunded_quote_total, x, "refunds")?;
                } else {
                    self.refunded_base_total = add(self.refunded_base_total, x, "refunds")?;
                }
                Ok(())
            }

            fn pay(&mut self, filled: U256, proceeds: U256, part: U256) -> Result<(), ArithmeticError> {
                self.unclaimed = sub(self.unclaimed, filled, "unclaimed")?;
                self.claimed_total = add(self.claimed_total, filled, "claimed")?;
                self.add_proceeds(proceeds)?;
                self.maker_part_total = add(self.maker_part_total, part, "maker parts")?;
                Ok(())
            }
        }
    )*};
}

totals!(PoolOrder, BatchOrder);

/// A live pool record's status from its amounts (EVENTS.md 1.7); `None` when nothing is open or unclaimed, which no
/// live record is.
pub(crate) fn pool_status(record: &PoolOrder) -> Option<PoolStatus> {
    if !record.open.is_zero() {
        Some(if record.filled_total.is_zero() {
            PoolStatus::Open
        } else {
            PoolStatus::PartiallyFilled
        })
    } else if !record.unclaimed.is_zero() {
        Some(PoolStatus::Filled)
    } else {
        None
    }
}

/// A live batch record's status from its amounts (EVENTS.md 1.7); `None` as for a pool record.
pub(crate) fn batch_status(record: &BatchOrder) -> Option<BatchStatus> {
    if !record.open.is_zero() {
        Some(if record.filled_total.is_zero() {
            BatchStatus::Open
        } else {
            BatchStatus::PartiallyFilled
        })
    } else if !record.unclaimed.is_zero() {
        Some(BatchStatus::Filled)
    } else {
        None
    }
}

/// `pot[quote] += amount` (EVENTS.md 1.8; OLO_INDEXING 5.5). Adding 0 to a pot that has none creates none (STATE.md
/// 8.1).
pub(crate) fn add_to_pot(
    state: &mut DeploymentState,
    at: &LogAt,
    quote: TokenId,
    amount: U256,
) -> Result<(), ApplyError> {
    if amount.is_zero() {
        return Ok(());
    }
    let pot = add(state.book().fee_pot(quote), amount, "fee pot").map_err(|e| at.arithmetic(e))?;
    state
        .set::<FeePots>(quote, Some(pot))
        .map_err(|e| at.invariant(e))
}
