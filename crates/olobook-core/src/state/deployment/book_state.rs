//! The book's state (STATE.md 2, `BookState`). Its entities are kept as STATE.md 6.2 keys them, one table per kind,
//! so each write and each undo is one map entry; the encoding nests them as STATE.md 2 declares (STATE.md 8.1).

use alloy_primitives::{Address, U256};
use std::collections::BTreeMap;

use crate::protocol::ids::{MarketId, Pos, Slot, TokenId, VersionNo};
use crate::state::hash::Terms;
use crate::state::types::{
    BatchSlot, BindingKey, BookSettings, Broker, Cursor, Delegate, FlipPair, FlipPairKey,
    FlipStrategy, HostingTotal, Market, PairDefaults, PoolOrder, TakeWindow, Token, Version,
    WarmRange,
};

/// A version's key: its market and number (STATE.md 6.2, kind 5).
pub type VersionKey = (MarketId, VersionNo);
/// A position's key: its market, version and position (STATE.md 6.2, kind 7).
pub type PositionKey = (MarketId, VersionNo, Pos);
/// A batch slot's key: its market, version, maker and slot (STATE.md 6.2, kind 8).
pub type SlotKey = (MarketId, VersionNo, Address, Slot);
/// A pair default's key: its two addresses, `token0 < token1` (STATE.md 6.2, kind 2).
pub type PairKey = (Address, Address);

/// An entity with its terms in the hashes (STATE.md 9.1), computed once, when it was written: a write that cannot
/// be hashed fails before it changes anything, and an undo restores the terms with the value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Entry<V> {
    pub(super) value: V,
    pub(super) terms: Terms,
}

/// The state of one book (STATE.md 2). Fields are written only through the journal (STATE.md 6).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BookState {
    pub(super) chain_id: u64,
    pub(super) book: Address,
    /// Kind 1: one entry, keyed by the unit.
    pub(super) settings: BTreeMap<(), Entry<BookSettings>>,
    pub(super) pair_defaults: BTreeMap<PairKey, Entry<PairDefaults>>,
    pub(super) tokens: BTreeMap<TokenId, Entry<Token>>,
    pub(super) markets: BTreeMap<MarketId, Entry<Market>>,
    pub(super) versions: BTreeMap<VersionKey, Entry<Version>>,
    pub(super) warm_ranges: BTreeMap<VersionKey, Entry<Vec<WarmRange>>>,
    pub(super) positions: BTreeMap<PositionKey, Entry<PoolOrder>>,
    pub(super) slots: BTreeMap<SlotKey, Entry<BatchSlot>>,
    pub(super) fee_pots: BTreeMap<TokenId, Entry<U256>>,
    pub(super) brokers: BTreeMap<Address, Entry<Broker>>,
    pub(super) delegates: BTreeMap<(Address, Address), Entry<Delegate>>,
    pub(super) hosting: BTreeMap<(Address, TokenId), Entry<HostingTotal>>,
    pub(super) strategies: BTreeMap<Address, Entry<FlipStrategy>>,
    /// Kind 16: the strategies' live pairs.
    pub(super) flip_pairs: BTreeMap<FlipPairKey, Entry<FlipPair>>,
    /// Kind 17: the leg bindings, never removed.
    pub(super) bindings: BTreeMap<BindingKey, Entry<u32>>,
    pub(super) windows: BTreeMap<MarketId, TakeWindow>,
    pub(super) cursor: Cursor,
}

/// The values of a table, without their terms.
fn values<K, V>(table: &BTreeMap<K, Entry<V>>) -> impl DoubleEndedIterator<Item = (&K, &V)> {
    table.iter().map(|(key, entry)| (key, &entry.value))
}

impl BookState {
    pub(super) fn new(chain_id: u64, book: Address, cursor: Cursor) -> Self {
        Self {
            chain_id,
            book,
            settings: BTreeMap::new(),
            pair_defaults: BTreeMap::new(),
            tokens: BTreeMap::new(),
            markets: BTreeMap::new(),
            versions: BTreeMap::new(),
            warm_ranges: BTreeMap::new(),
            positions: BTreeMap::new(),
            slots: BTreeMap::new(),
            fee_pots: BTreeMap::new(),
            brokers: BTreeMap::new(),
            delegates: BTreeMap::new(),
            hosting: BTreeMap::new(),
            strategies: BTreeMap::new(),
            flip_pairs: BTreeMap::new(),
            bindings: BTreeMap::new(),
            windows: BTreeMap::new(),
            cursor,
        }
    }

    /// The chain's id.
    pub fn chain_id(&self) -> u64 {
        self.chain_id
    }

    /// The book's address.
    pub fn book(&self) -> Address {
        self.book
    }

    /// The book's settings. A state always has them: `DeploymentState::new` writes the constructor's.
    pub fn settings(&self) -> Option<&BookSettings> {
        self.settings.get(&()).map(|entry| &entry.value)
    }

    /// The pairs' own floors and shares, by `(token0, token1)`.
    pub fn pair_defaults(&self) -> impl Iterator<Item = (&PairKey, &PairDefaults)> {
        values(&self.pair_defaults)
    }

    /// A pair's own floor and share: none when neither is set.
    pub fn pair_default(&self, pair: PairKey) -> Option<&PairDefaults> {
        self.pair_defaults.get(&pair).map(|entry| &entry.value)
    }

    /// The registered tokens, by id.
    pub fn tokens(&self) -> impl DoubleEndedIterator<Item = (&TokenId, &Token)> {
        values(&self.tokens)
    }

    /// A registered token.
    pub fn token(&self, id: TokenId) -> Option<&Token> {
        self.tokens.get(&id).map(|entry| &entry.value)
    }

    /// The listed markets, by id.
    pub fn markets(&self) -> impl DoubleEndedIterator<Item = (&MarketId, &Market)> {
        values(&self.markets)
    }

    /// A listed market.
    pub fn market(&self, market_id: MarketId) -> Option<&Market> {
        self.markets.get(&market_id).map(|entry| &entry.value)
    }

    /// A market's current C, as the book's registry holds it (`configOf`, OLO_INDEXING 2): K with the current
    /// version's share, fee and number in its tag.
    pub fn config_word(&self, market_id: MarketId) -> Option<U256> {
        let market = self.market(market_id)?;
        let version = self.version((market_id, market.current_version))?;
        // Each field was read from a config word of the same widths (14, 20 and 16 bits at 174, 188 and 208): no
        // shift carries a bit past 255 or into another field.
        Some(
            market.key
                | U256::from(version.maker_bps).wrapping_shl(174)
                | U256::from(version.fee_ppm).wrapping_shl(188)
                | U256::from(version.version.0).wrapping_shl(208),
        )
    }

    /// Every market's versions, by market and version.
    pub fn versions(&self) -> impl Iterator<Item = (&VersionKey, &Version)> {
        values(&self.versions)
    }

    /// A market's version.
    pub fn version(&self, key: VersionKey) -> Option<&Version> {
        self.versions.get(&key).map(|entry| &entry.value)
    }

    /// A version's warm ranges, by `(made, from)` ascending; empty when none.
    pub fn warm_ranges(&self, key: VersionKey) -> &[WarmRange] {
        self.warm_ranges
            .get(&key)
            .map_or(&[], |entry| entry.value.as_slice())
    }

    /// The latest record at each written position, by market, version and position.
    pub fn positions(&self) -> impl Iterator<Item = (&PositionKey, &PoolOrder)> {
        values(&self.positions)
    }

    /// The latest record at a position.
    pub fn position(&self, key: PositionKey) -> Option<&PoolOrder> {
        self.positions.get(&key).map(|entry| &entry.value)
    }

    /// Every batch slot, by market, version, maker and slot.
    pub fn slots(&self) -> impl Iterator<Item = (&SlotKey, &BatchSlot)> {
        values(&self.slots)
    }

    /// A batch slot.
    pub fn slot(&self, key: SlotKey) -> Option<&BatchSlot> {
        self.slots.get(&key).map(|entry| &entry.value)
    }

    /// The fee pots, by quote token id; a pot of 0 has no entry (STATE.md 8.1).
    pub fn fee_pots(&self) -> impl Iterator<Item = (&TokenId, &U256)> {
        values(&self.fee_pots)
    }

    /// A token's fee pot: 0 when it has none.
    pub fn fee_pot(&self, id: TokenId) -> U256 {
        self.fee_pots
            .get(&id)
            .map_or(U256::ZERO, |entry| entry.value)
    }

    /// The registered Broker clones.
    pub fn brokers(&self) -> impl Iterator<Item = (&Address, &Broker)> {
        values(&self.brokers)
    }

    /// A registered clone.
    pub fn broker(&self, clone: Address) -> Option<&Broker> {
        self.brokers.get(&clone).map(|entry| &entry.value)
    }

    /// A clone's delegate.
    pub fn delegate(&self, key: (Address, Address)) -> Option<&Delegate> {
        self.delegates.get(&key).map(|entry| &entry.value)
    }

    /// A clone's Hosting total in a token.
    pub fn hosting_total(&self, key: (Address, TokenId)) -> Option<&HostingTotal> {
        self.hosting.get(&key).map(|entry| &entry.value)
    }

    /// A flip strategy.
    pub fn strategy(&self, strategy: Address) -> Option<&FlipStrategy> {
        self.strategies.get(&strategy).map(|entry| &entry.value)
    }

    /// The clones' delegates, by `(clone, who)`.
    pub fn delegates(&self) -> impl Iterator<Item = (&(Address, Address), &Delegate)> {
        values(&self.delegates)
    }

    /// The clones' Hosting totals, by `(clone, token id)`.
    pub fn hosting(&self) -> impl Iterator<Item = (&(Address, TokenId), &HostingTotal)> {
        values(&self.hosting)
    }

    /// The flip strategies.
    pub fn strategies(&self) -> impl Iterator<Item = (&Address, &FlipStrategy)> {
        values(&self.strategies)
    }

    /// The strategies' live pairs, by `(strategy, pair id)` (EVENTS.md 5.6).
    pub fn flip_pairs(&self) -> impl DoubleEndedIterator<Item = (&FlipPairKey, &FlipPair)> {
        values(&self.flip_pairs)
    }

    /// A strategy's live pair.
    pub fn flip_pair(&self, key: FlipPairKey) -> Option<&FlipPair> {
        self.flip_pairs.get(&key).map(|entry| &entry.value)
    }

    /// A strategy's live pairs, by id.
    pub fn strategy_pairs(&self, strategy: Address) -> impl Iterator<Item = &FlipPair> {
        self.flip_pairs
            .range((strategy, 0)..=(strategy, u32::MAX))
            .map(|(_, entry)| &entry.value)
    }

    /// The leg bindings: the pair whose leg each strategy last rested in a position (`legPairOf`, EVENTS.md 5.6).
    pub fn bindings(&self) -> impl DoubleEndedIterator<Item = (&BindingKey, &u32)> {
        values(&self.bindings)
    }

    /// The pair a strategy last rested a leg of at a position, if any.
    pub fn binding(&self, key: BindingKey) -> Option<u32> {
        self.bindings.get(&key).map(|entry| entry.value)
    }

    /// A market's take window, once it has had a take.
    pub fn window(&self, market_id: MarketId) -> Option<&TakeWindow> {
        self.windows.get(&market_id)
    }

    /// A market's versions, ascending.
    pub(crate) fn market_versions(
        &self,
        id: MarketId,
    ) -> impl Iterator<Item = (&VersionKey, &Version)> {
        let range = (id, VersionNo(0))..=(id, VersionNo(u16::MAX));
        self.versions.range(range).map(|(k, e)| (k, &e.value))
    }

    /// A version's positions, ascending.
    pub(crate) fn version_positions(
        &self,
        (market, version): VersionKey,
    ) -> impl Iterator<Item = (&PositionKey, &PoolOrder)> {
        let range = (market, version, Pos(0))..=(market, version, Pos(u32::MAX));
        self.positions.range(range).map(|(k, e)| (k, &e.value))
    }

    /// A version's batch slots, by maker and slot.
    pub(crate) fn version_slots(
        &self,
        (market, version): VersionKey,
    ) -> impl Iterator<Item = (&SlotKey, &BatchSlot)> {
        let low = (market, version, Address::ZERO, Slot(0));
        let high = (market, version, Address::repeat_byte(0xff), Slot(u16::MAX));
        self.slots.range(low..=high).map(|(k, e)| (k, &e.value))
    }

    /// A clone's delegates, by address.
    pub(crate) fn clone_delegates(
        &self,
        clone: Address,
    ) -> impl Iterator<Item = (&(Address, Address), &Delegate)> {
        let range = (clone, Address::ZERO)..=(clone, Address::repeat_byte(0xff));
        self.delegates.range(range).map(|(k, e)| (k, &e.value))
    }

    /// A clone's Hosting totals, by token.
    pub(crate) fn clone_hosting(
        &self,
        clone: Address,
    ) -> impl Iterator<Item = (&(Address, TokenId), &HostingTotal)> {
        let range = (clone, TokenId(0))..=(clone, TokenId(u32::MAX));
        self.hosting.range(range).map(|(k, e)| (k, &e.value))
    }

    /// The take windows, by market.
    pub fn windows(&self) -> impl Iterator<Item = (&MarketId, &TakeWindow)> {
        self.windows.iter()
    }

    /// The markets with a take window.
    pub(crate) fn window_markets(&self) -> impl Iterator<Item = MarketId> + '_ {
        self.windows.keys().copied()
    }

    /// The cursor.
    pub fn cursor(&self) -> &Cursor {
        &self.cursor
    }
}
