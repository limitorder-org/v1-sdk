//! A deployment's state (STATE.md 2, `DeploymentState`), its hashes (STATE.md 9.1), its derived views (STATE.md 3)
//! and its journal (STATE.md 6). The fields are private to this module: the reducer reads them through accessors and
//! writes them only through the journal's setters (STATE.md 2, 6; CONTRIBUTING.md R11).

mod book_state;
mod entities;
mod invariants;
mod journal;
mod records;
mod takeover;
mod views;

use alloy_primitives::{Address, U256};
use std::collections::BTreeMap;

pub use book_state::{BookState, PairKey, PositionKey, SlotKey, VersionKey};
pub(crate) use entities::{
    Accounts, Bindings, Brokers, Delegates, Entity, FeePots, FlipPairs, Hosting, Hourly, Markets,
    Pairs, Positions, Settings, Slots, Strategies, Tokens, Versions, WarmRanges,
};
pub use entities::{HourlyKey, RecordError};
pub use records::{BalanceRead, TokenMetadata};
pub use takeover::AdoptError;
pub use views::{Level, LevelKey, OrderKey, QueueKey};

use crate::protocol::error::UnitsError;
use crate::protocol::ids::{MarketId, Tick, TokenId};
use crate::protocol::position_word;
use crate::state::config::DeploymentConfig;
use crate::state::hash::{self, StateHashes, Terms};
use crate::state::types::{Account, AccountKey, BookSettings, Cursor, TakeWindow};
use book_state::Entry;
use journal::Journal;
use views::Views;

/// The tables of the entities: the book's (STATE.md 2, `BookState`) and the two beside it in `DeploymentState`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Tables {
    pub(super) book: BookState,
    pub(super) accounts: BTreeMap<AccountKey, Entry<Account>>,
    pub(super) hourly: BTreeMap<HourlyKey, Entry<U256>>,
}

/// A deployment's state: the book, the accounts and hourly values, their hashes and views, and the undo records of
/// the blocks above the finalized one.
#[derive(Clone, Debug)]
pub struct DeploymentState {
    config: DeploymentConfig,
    tables: Tables,
    views: Views,
    hashes: StateHashes,
    journal: Journal,
}

impl DeploymentState {
    /// The state of the deployment `config` names before its book's first log: its constructor's settings (EVENTS.md
    /// 4.16: `deployer` the owner, share 0, listing fee 0, no pair defaults; the fee recipient and the global floor
    /// as their first logs set them, 0 before). `cursor` is the block before the book's deployment block (SYNC.md
    /// 7.1), which is also final.
    pub fn new(config: DeploymentConfig, deployer: Address, cursor: Cursor) -> Self {
        let mut state = Self {
            config,
            tables: Tables {
                book: BookState::new(config.chain_id, config.book, cursor),
                accounts: BTreeMap::new(),
                hourly: BTreeMap::new(),
            },
            views: Views::default(),
            hashes: StateHashes::default(),
            journal: Journal {
                writes_from: cursor.block,
                ..Journal::default()
            },
        };
        let settings = BookSettings {
            owner: deployer,
            pending_owner: None,
            fee_recipient: Address::ZERO,
            listing_fee: U256::ZERO,
            global_fee_floor_ppm: 0,
            global_maker_bps: 0,
            native_fees: U256::ZERO,
        };
        let terms = hash::settings_terms(&settings);
        state.put::<Settings>(
            (),
            Some(Entry {
                value: settings,
                terms,
            }),
        );
        state
    }

    /// The deployment's sources.
    pub fn config(&self) -> &DeploymentConfig {
        &self.config
    }

    /// Puts an entity without recording it, as a load does (STATE.md 7): its terms into the hashes, its value into the
    /// views.
    pub(crate) fn install<E: Entity>(
        &mut self,
        key: E::Key,
        value: E::Value,
    ) -> Result<(), UnitsError> {
        let terms = E::terms(key, &value)?;
        self.put::<E>(key, Some(Entry { value, terms }));
        Ok(())
    }

    /// Puts a market's take window without recording it, as a load does (STATE.md 7, step 4).
    pub(crate) fn install_window(&mut self, market: MarketId, window: TakeWindow) {
        for take in &window.takes {
            self.hashes
                .replace(Terms::default(), hash::window_take_terms(market, take));
        }
        if let Some(before) = &window.before {
            self.hashes
                .replace(Terms::default(), hash::window_before_terms(market, before));
        }
        if !(window.takes.is_empty() && window.before.is_none()) {
            self.tables.book.windows.insert(market, window);
        }
    }

    /// The book's state.
    pub fn book(&self) -> &BookState {
        &self.tables.book
    }

    /// The wallets' accounts, by `(owner, token id)`.
    pub fn accounts(&self) -> impl Iterator<Item = (&AccountKey, &Account)> {
        self.tables
            .accounts
            .iter()
            .map(|(key, entry)| (key, &entry.value))
    }

    /// A wallet's account.
    pub fn account(&self, key: AccountKey) -> Option<&Account> {
        self.tables.accounts.get(&key).map(|entry| &entry.value)
    }

    /// The hourly values, by `(owner, market, hour)`.
    pub fn hourly(&self) -> impl Iterator<Item = (&HourlyKey, &U256)> {
        self.tables
            .hourly
            .iter()
            .map(|(key, entry)| (key, &entry.value))
    }

    /// The id of a registered token's address (STATE.md 2, `token_ids`).
    pub fn token_id(&self, address: Address) -> Option<TokenId> {
        self.views.token_ids.get(&address).copied()
    }

    /// A market's levels on one side, over every version, best first: bids by tick descending, asks ascending.
    pub fn levels(
        &self,
        market: MarketId,
        is_bid: bool,
    ) -> Box<dyn Iterator<Item = (&LevelKey, &Level)> + '_> {
        let range = self
            .views
            .levels
            .range((market, is_bid, Tick(0))..=(market, is_bid, Tick(u32::MAX)));
        if is_bid {
            Box::new(range.rev())
        } else {
            Box::new(range)
        }
    }

    /// Every owner's live records (STATE.md 3, the owner index).
    pub(crate) fn owners(
        &self,
    ) -> impl Iterator<Item = (&Address, &std::collections::BTreeSet<OrderKey>)> {
        self.views.owners.iter()
    }

    /// The live records of an owner (STATE.md 3, the owner index).
    pub fn owned(&self, owner: Address) -> impl Iterator<Item = &OrderKey> {
        self.views.owners.get(&owner).into_iter().flatten()
    }

    /// A position's word as the chain holds it (OLO_INDEXING 2, 5.1): its latest record's, `USED` alone when the
    /// position was only warmed, 0 when never written (STATE.md 9.1, tags 5 and 6).
    pub fn position_word(&self, key: PositionKey) -> Result<U256, UnitsError> {
        if let Some(record) = self.tables.book.position(key) {
            return hash::chain_word(record);
        }
        let pos = u64::from(key.2.0);
        let warmed = self
            .tables
            .book
            .warm_ranges((key.0, key.1))
            .iter()
            .any(|range| {
                pos.checked_sub(u64::from(range.from))
                    .is_some_and(|offset| offset < range.n)
            });
        Ok(if warmed {
            position_word::USED
        } else {
            U256::ZERO
        })
    }

    /// The state's hashes after its cursor's block, kept up to date by every write; the terms of a version's warm
    /// ranges, which cover the whole list, once a block that grew it is applied.
    pub fn hashes(&self) -> StateHashes {
        self.hashes
    }

    /// The state's hashes recomputed from every entity's value, for checking the incremental ones (STATE.md 9.1).
    pub fn recompute_hashes(&self) -> Result<StateHashes, UnitsError> {
        let mut hashes = StateHashes::default();
        entities::recompute(&self.tables, &mut hashes)?;
        for (market, window) in &self.tables.book.windows {
            for take in &window.takes {
                hashes.replace(Terms::default(), hash::window_take_terms(*market, take));
            }
            if let Some(before) = &window.before {
                hashes.replace(Terms::default(), hash::window_before_terms(*market, before));
            }
        }
        Ok(hashes)
    }
}
