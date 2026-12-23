//! The entity kinds of STATE.md 6.1 and 6.2, each with its key, its value, its table, its terms in the hashes
//! (STATE.md 9.1) and the views it keeps (STATE.md 3). A kind is named by a marker type: the journal writes
//! `state.set::<Positions>(key, value)`.

use alloy_primitives::{Address, U256};
use std::collections::BTreeMap;

use super::Tables;
use super::book_state::{Entry, PairKey, PositionKey, SlotKey, VersionKey};
use super::views::Views;
use crate::protocol::error::UnitsError;
use crate::protocol::ids::{MarketId, TokenId};
use crate::state::encoding::{Decode, Encode, decode, encode};
use crate::state::error::CanonicalError;
use crate::state::hash::{self, Terms};
use crate::state::tables::images::{self, PhysicalRow};
use crate::state::types::{
    Account, AccountKey, BatchSlot, BindingKey, BookSettings, Broker, Delegate, FlipPair,
    FlipPairKey, FlipStrategy, HostingTotal, Market, PairDefaults, PoolOrder, Token, Version,
    WarmRange,
};
use crate::state::undo::MemoryChange;

/// Why an undo record's memory entry does not read back.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum RecordError {
    /// A kind STATE.md 6.2 does not list.
    #[error("entity kind {kind} names nothing")]
    Kind {
        /// The kind.
        kind: u8,
    },
    /// Bytes that are no key or value of the kind.
    #[error("{0}")]
    Bytes(#[from] CanonicalError),
    /// A value the state cannot hold.
    #[error("{0}")]
    Units(#[from] UnitsError),
    /// A table code STATE.md 6.2 does not list.
    #[error("table code {table} names nothing")]
    Table {
        /// The code.
        table: u8,
    },
    /// Records out of order: not above the finalized block and the record before, past the cursor, or the last not
    /// the cursor's; or a record whose windows are not one per market in ascending order.
    #[error("the undo record of block {block} is out of order")]
    Order {
        /// The block.
        block: u64,
    },
    /// A record whose warm range list before the block is empty, is no beginning of the state's list, or is shorter than
    /// the one in an older record (STATE.md 7, step 6): a list only grows (EVENTS.md 4.5), an empty one does not exist
    /// (STATE.md 6.1), and `Absent` counts as the list of length 0.
    #[error(
        "a warm range list in the undo record of block {block} is empty, is no beginning of the state's, or is shorter \
         than an older record's"
    )]
    WarmRanges {
        /// The block.
        block: u64,
    },
    /// A journal loaded into a state that has one.
    #[error("the state's journal is not empty")]
    NotEmpty,
}

/// An hourly value's key: owner, market and hour (STATE.md 6.2, kind 14).
pub type HourlyKey = (Address, MarketId, u64);

/// An entity kind of STATE.md 6.2.
pub(crate) trait Entity {
    /// The entity's key.
    type Key: Copy + Ord + Encode + Decode;
    /// The entity's value.
    type Value: Clone + Encode + Decode;
    /// The kind's table.
    fn table(tables: &Tables) -> &BTreeMap<Self::Key, Entry<Self::Value>>;
    /// The kind's table, to write.
    fn table_mut(tables: &mut Tables) -> &mut BTreeMap<Self::Key, Entry<Self::Value>>;
    /// The entity's terms in the hashes (STATE.md 9.1); an error for a value the state cannot hold.
    fn terms(key: Self::Key, value: &Self::Value) -> Result<Terms, UnitsError>;
    /// The record of the entity's value before a change (`None`: it did not exist).
    fn change(key: Self::Key, previous: Option<Entry<Self::Value>>) -> Change;
    /// The entity's identity.
    fn entity(key: Self::Key) -> EntityKey;
    /// The rows the entity's value is in the current-state tables (STATE.md 6.1, 6.2).
    fn rows(key: Self::Key, value: &Self::Value) -> Vec<PhysicalRow>;
    /// Keeps the views as the entity's value goes from `old` to `new`.
    fn reindex(
        views: &mut Views,
        key: Self::Key,
        old: Option<&Self::Value>,
        new: Option<&Self::Value>,
    );
}

/// The kind of a version's warm range list (STATE.md 6.2).
const WARM_RANGES: u8 = 6;

/// No view follows the kind.
fn no_views<K, V>(_: &mut Views, _: K, _: Option<&V>, _: Option<&V>) {}

/// An infallible kind's terms.
fn ok(terms: Terms) -> Result<Terms, UnitsError> {
    Ok(terms)
}

macro_rules! entities {
    ($(
        $(#[$doc:meta])*
        $kind:literal $name:ident: $key:ty => $value:ty,
        |$tables:ident| $table:expr,
        |$k:ident, $v:ident| $terms:expr,
        $rows:expr,
        $reindex:expr;
    )+) => {
        $(
            $(#[$doc])*
            #[derive(Clone, Copy, Debug)]
            pub(crate) struct $name;

            impl Entity for $name {
                type Key = $key;
                type Value = $value;
                fn table($tables: &Tables) -> &BTreeMap<$key, Entry<$value>> {
                    &$table
                }
                fn table_mut($tables: &mut Tables) -> &mut BTreeMap<$key, Entry<$value>> {
                    &mut $table
                }
                fn terms($k: $key, $v: &$value) -> Result<Terms, UnitsError> {
                    $terms
                }
                fn change(key: $key, previous: Option<Entry<$value>>) -> Change {
                    Change::$name(key, previous.map(Box::new))
                }
                fn entity(key: $key) -> EntityKey {
                    EntityKey::$name(key)
                }
                fn rows(key: $key, value: &$value) -> Vec<PhysicalRow> {
                    $rows(key, value)
                }
                fn reindex(views: &mut Views, key: $key, old: Option<&$value>, new: Option<&$value>) {
                    $reindex(views, key, old, new)
                }
            }
        )+

        /// An entity's value before a change (STATE.md 6.1): `None` is `Absent`.
        #[derive(Clone, Debug, PartialEq, Eq)]
        pub(crate) enum Change {
            $(
                #[doc = concat!("Kind ", stringify!($kind), ".")]
                $name($key, Option<Box<Entry<$value>>>),
            )+
            /// Kind 6 as the journal holds it (STATE.md 6.2): the list grew, and its value before is its first ranges,
            /// this many, with their terms; none is `Absent`.
            WarmGrown(VersionKey, usize, Terms),
        }

        /// An entity's identity: its kind and key.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
        pub(crate) enum EntityKey {
            $(
                #[doc = concat!("Kind ", stringify!($kind), ".")]
                $name($key),
            )+
        }

        impl Change {
            /// The entity changed.
            pub(super) fn entity(&self) -> EntityKey {
                match self {
                    $(Self::$name(key, _) => EntityKey::$name(*key),)+
                    Self::WarmGrown(key, ..) => EntityKey::WarmRanges(*key),
                }
            }

            /// The kind's code (STATE.md 6.2, `entity_kind`).
            #[cfg(test)]
            pub(crate) fn kind(&self) -> u8 {
                match self {
                    $(Self::$name(..) => $kind,)+
                    Self::WarmGrown(..) => WARM_RANGES,
                }
            }

            /// Its form in an undo record (STATE.md 6.2): kind, key and value encodings. `tables` are the state's, whose
            /// warm range lists begin with what the journal holds the length of; a list shorter than that breaks an
            /// invariant, and no change is made.
            pub(crate) fn to_record(&self, tables: &Tables) -> Result<MemoryChange, &'static str> {
                match self {
                    $(Self::$name(key, previous) => Ok(MemoryChange {
                        kind: $kind,
                        key: encode(key),
                        previous: previous.as_ref().map(|entry| encode(&entry.value)),
                    }),)+
                    Self::WarmGrown(key, len, _) => {
                        let before = (tables.book.warm_ranges(*key).get(..*len))
                            .ok_or("a warm range list is shorter than the length its journal holds")?;
                        Ok(MemoryChange {
                            kind: WARM_RANGES,
                            key: encode(key),
                            previous: (!before.is_empty()).then(|| encode(before)),
                        })
                    }
                }
            }

            /// A change read back from an undo record, its terms recomputed.
            pub(crate) fn from_record(record: &MemoryChange) -> Result<Self, RecordError> {
                match record.kind {
                    $($kind => {
                        let key: $key = decode(&record.key)?;
                        let previous = match &record.previous {
                            Some(bytes) => {
                                let value: $value = decode(bytes)?;
                                let terms = $name::terms(key, &value)?;
                                Some(Box::new(Entry { value, terms }))
                            }
                            None => None,
                        };
                        Ok(Self::$name(key, previous))
                    })+
                    kind => Err(RecordError::Kind { kind }),
                }
            }

            /// Puts the previous value back.
            pub(super) fn restore(self, state: &mut super::DeploymentState) {
                match self {
                    $(Self::$name(key, previous) => state.put::<$name>(key, previous.map(|entry| *entry)),)+
                    Self::WarmGrown(key, len, terms) => state.shorten_warm(key, len, terms),
                }
            }
        }

        /// Every entity's rows (STATE.md 1: the state as its tables), kind by kind.
        pub(super) fn images(tables: &Tables) -> Vec<PhysicalRow> {
            let mut rows = Vec::new();
            $(
                for (key, entry) in $name::table(tables) {
                    rows.extend($name::rows(*key, &entry.value));
                }
            )+
            rows
        }

        /// Every kind's terms, recomputed from the values.
        pub(super) fn recompute(tables: &Tables, hashes: &mut crate::state::hash::StateHashes) -> Result<(), UnitsError> {
            $(
                for (key, entry) in $name::table(tables) {
                    hashes.replace(Terms::default(), $name::terms(*key, &entry.value)?);
                }
            )+
            Ok(())
        }
    };
}

entities! {
    /// Kind 1: the book's settings, one entity keyed by the unit.
    1 Settings: () => BookSettings, |t| t.book.settings, |_k, v| ok(hash::settings_terms(v)), |_, v| images::settings_rows(v), no_views;
    /// Kind 2: a pair's own floor and share.
    2 Pairs: PairKey => PairDefaults, |t| t.book.pair_defaults, |k, v| ok(hash::pair_terms(k, v)), images::pair_rows, no_views;
    /// Kind 3: a registered token.
    3 Tokens: TokenId => Token, |t| t.book.tokens, |k, v| ok(hash::token_terms(k, v)), images::token_rows, Views::reindex_token;
    /// Kind 4: a market, without its versions and window.
    4 Markets: MarketId => Market, |t| t.book.markets, |_k, v| ok(hash::market_terms(v)), images::market_rows, no_views;
    /// Kind 5: a version, without its warm ranges, positions and slots.
    5 Versions: VersionKey => Version, |t| t.book.versions, |k, v| ok(hash::version_terms(k, v)), images::version_rows, no_views;
    /// Kind 6: a version's warm range list; an empty one does not exist. A block grows it through `append_warm`, never
    /// `set`, and the journal holds it as `Change::WarmGrown`.
    6 WarmRanges: VersionKey => Vec<WarmRange>, |t| t.book.warm_ranges, |k, v| ok(hash::warm_terms(k, v)), |k, v: &Vec<WarmRange>| images::warm_rows(k, v), no_views;
    /// Kind 7: a position's latest record.
    7 Positions: PositionKey => PoolOrder, |t| t.book.positions, |k, v| hash::position_terms(k, v), images::position_rows, Views::reindex_position;
    /// Kind 8: a batch slot, with its records.
    8 Slots: SlotKey => BatchSlot, |t| t.book.slots, |k, v| ok(hash::slot_terms(k, v)), images::slot_rows, Views::reindex_slot;
    /// Kind 9: a fee pot; a pot of 0 does not exist.
    9 FeePots: TokenId => U256, |t| t.book.fee_pots, |k, v| ok(hash::pot_terms(k, v)), images::pot_rows, no_views;
    /// Kind 10: a Broker clone, without its delegates and Hosting totals.
    10 Brokers: Address => Broker, |t| t.book.brokers, |k, v| ok(hash::broker_terms(k, v)), images::broker_rows, no_views;
    /// Kind 11: a clone's delegate.
    11 Delegates: (Address, Address) => Delegate, |t| t.book.delegates, |k, v| ok(hash::delegate_terms(k, v)), images::delegate_rows, no_views;
    /// Kind 12: a flip strategy.
    12 Strategies: Address => FlipStrategy, |t| t.book.strategies, |k, v| ok(hash::strategy_terms(k, v)), images::strategy_rows, no_views;
    /// Kind 13: a wallet's account.
    13 Accounts: AccountKey => Account, |t| t.accounts, |k, v| ok(hash::account_terms(k, v)), images::account_rows, no_views;
    /// Kind 14: an hourly value; a value of 0 does not exist.
    14 Hourly: HourlyKey => U256, |t| t.hourly, |k, v| ok(hash::hourly_terms(k, v)), images::hourly_rows, no_views;
    /// Kind 15: a clone's Hosting total.
    15 Hosting: (Address, TokenId) => HostingTotal, |t| t.book.hosting, |k, v| ok(hash::hosting_terms(k, v)), images::hosting_rows, no_views;
    /// Kind 16: a strategy's live pair.
    16 FlipPairs: FlipPairKey => FlipPair, |t| t.book.flip_pairs, |k, v| ok(hash::flip_pair_terms(k, v)), images::flip_pair_rows, no_views;
    /// Kind 17: a leg binding, the pair id.
    17 Bindings: BindingKey => u32, |t| t.book.bindings, |k, v| ok(hash::binding_terms(k, v)), images::binding_rows, no_views;
}
