//! A follower's state made the writer's at a takeover (SYNC.md 7.3; STATE.md 1, 6.1, 7): a former follower whose
//! `BookState` is at exactly the durable cursor's block and hash keeps it, since it was checked block by block against
//! the writer's full hash, and loads the rest from the database: the journal (every `tail_blocks` row: its own starts
//! at its snapshot), the accounts' balances and read blocks (`book_accounts`: a follower knows the pairs, not the
//! balances or read blocks), and the hourly values (`wallet_hourly`), which a follower computes itself and so must
//! hold already. The result is the state a full load at that cursor gives (STATE.md 1, 7).

use alloy_primitives::{Address, B256};
use std::collections::{BTreeMap, BTreeSet};
use thiserror::Error;

use super::DeploymentState;
use super::book_state::Entry;
use super::entities::{Accounts, Entity, RecordError};
use super::records::chained;
use crate::protocol::error::UnitsError;
use crate::protocol::ids::{MarketId, TokenId};
use crate::state::HourlyKey;
use crate::state::tables::rows::{AccountRow, HourlyRow};
use crate::state::types::{Account, AccountKey, Cursor};
use crate::state::undo::UndoRecord;

/// Why a takeover's load from the database was refused. The state is then exactly as it was, and the caller loads
/// everything from the database instead (SYNC.md 7.3, "Any other process").
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum AdoptError {
    /// A block is being applied.
    #[error("a block is being applied")]
    Applying,
    /// The finalized block given is below the state's (it only moves forward, STATE.md 6.1), above the cursor's block,
    /// or the state's own finalized block with another hash.
    #[error("finalized block {given} given, {have} held")]
    Finalized {
        /// The state's finalized block.
        have: u64,
        /// The one given.
        given: u64,
    },
    /// The undo records do not make the journal at the cursor (`load_journal`'s rules).
    #[error("{0}")]
    Journal(#[from] RecordError),
    /// An account row that is not the state's: `what` says why.
    #[error("account ({owner}, {token_id:?}): {what}")]
    Account {
        /// The pair's owner.
        owner: Address,
        /// The pair's token.
        token_id: TokenId,
        /// Why: a pair the state does not hold, a pair without a row, two rows of one pair, or another touched block.
        what: &'static str,
    },
    /// An hourly value that is not the state's: one the state lacks, one it holds that has no row, another value, or two
    /// rows of one key.
    #[error("hourly value ({owner}, {market_id:?}, {hour}) differs")]
    Hourly {
        /// The owner.
        owner: Address,
        /// The market.
        market_id: MarketId,
        /// The hour, unix seconds.
        hour: u64,
    },
    /// A value the state cannot hold.
    #[error("{0}")]
    Units(#[from] UnitsError),
}

impl DeploymentState {
    /// SYNC.md 7.3: makes a former follower's state the writer's at the durable cursor. The book stays; the accounts'
    /// balances and read blocks and the journal are the database's, and its finalized block and hash
    /// (`chain_cursor.finalized_number`, `finalized_hash`) the cursor's. `accounts` are every `book_accounts` row,
    /// `hourly` every `wallet_hourly` row, `journal` every `tail_blocks` row, oldest first.
    ///
    /// The caller has compared the state's cursor block and hash with the durable cursor's: only a state at exactly
    /// them is adopted. Refused, changing nothing, while a block is applied, when `finalized` is below the state's
    /// finalized block, above its cursor block, or its finalized block with another hash, when the account rows are not
    /// exactly the state's pairs with its touched blocks, when the hourly rows are not exactly its hourly values (tags
    /// 33 and 32 of its full hash, STATE.md 9.1), or when the records do not chain from `finalized` to the cursor block
    /// (`load_journal`'s rules).
    pub fn adopt_for_writer(
        &mut self,
        finalized: (u64, B256),
        accounts: &[AccountRow],
        hourly: &[HourlyRow],
        journal: &[(u64, UndoRecord)],
    ) -> Result<(), AdoptError> {
        if self.journal.open.is_some() {
            return Err(AdoptError::Applying);
        }
        let own = self.tables.book.cursor;
        let (block, hash) = finalized;
        let same_block_other_hash = block == own.finalized_block && hash != own.finalized_hash;
        if block < own.finalized_block || block > own.block || same_block_other_hash {
            return Err(AdoptError::Finalized {
                have: own.finalized_block,
                given: block,
            });
        }
        let accounts = self.read_accounts(accounts)?;
        self.check_hourly(hourly)?;
        let cursor = Cursor {
            finalized_block: block,
            finalized_hash: hash,
            ..own
        };
        let tail = chained(&self.tables, &cursor, journal)?;
        // Every check passed: the writes below cannot fail. Balances and read blocks are in no hash (STATE.md 9.1).
        for (key, entry) in accounts {
            self.put::<Accounts>(key, Some(entry));
        }
        self.tables.book.cursor.finalized_block = block;
        self.tables.book.cursor.finalized_hash = hash;
        self.journal.tail = tail;
        self.journal.writes_from = own.block;
        Ok(())
    }

    /// The accounts the rows give: exactly the state's pairs, each with its touched block, and the rows' balances and
    /// read blocks.
    fn read_accounts(
        &self,
        rows: &[AccountRow],
    ) -> Result<BTreeMap<AccountKey, Entry<Account>>, AdoptError> {
        let mut out = BTreeMap::new();
        for row in rows {
            let fault = |what| AdoptError::Account {
                owner: row.owner,
                token_id: row.token_id,
                what,
            };
            let key = (row.owner, row.token_id);
            let held = self
                .tables
                .accounts
                .get(&key)
                .ok_or(fault("a pair the state does not hold"))?;
            if held.value.touched_block != row.touched_block {
                return Err(fault("another touched block"));
            }
            let value = Account {
                balance: row.balance,
                read_block: row.read_block,
                touched_block: row.touched_block,
            };
            let terms = Accounts::terms(key, &value)?;
            if out.insert(key, Entry { value, terms }).is_some() {
                return Err(fault("two rows of one pair"));
            }
        }
        if let Some((owner, token_id)) = self
            .tables
            .accounts
            .keys()
            .find(|key| !out.contains_key(*key))
        {
            return Err(AdoptError::Account {
                owner: *owner,
                token_id: *token_id,
                what: "a pair without a row",
            });
        }
        Ok(out)
    }

    /// Checks that the rows are exactly the state's hourly values: the state computed them itself (EVENTS.md 8), so
    /// they are compared, never replaced.
    fn check_hourly(&self, rows: &[HourlyRow]) -> Result<(), AdoptError> {
        let mut seen: BTreeSet<HourlyKey> = BTreeSet::new();
        for row in rows {
            let key = (row.owner, row.market_id, row.hour);
            let held = self.tables.hourly.get(&key).map(|entry| entry.value);
            if held != Some(row.value) || !seen.insert(key) {
                return Err(hourly_fault(key));
            }
        }
        match self.tables.hourly.keys().find(|key| !seen.contains(*key)) {
            Some(key) => Err(hourly_fault(*key)),
            None => Ok(()),
        }
    }
}

fn hourly_fault((owner, market_id, hour): HourlyKey) -> AdoptError {
    AdoptError::Hourly {
        owner,
        market_id,
        hour,
    }
}

#[cfg(test)]
mod tests;
