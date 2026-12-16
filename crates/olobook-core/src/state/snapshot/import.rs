//! Reading a snapshot file (STATE.md 8.3 step 4, 8.4): its header checked against the deployment, its sections decoded
//! strictly (8.1: keys and lists strictly ascending; no entry that stands for nothing: a fee pot or an hourly value of
//! 0, a pair default with neither part set or `token0 ≥ token1`, a `pending_owner` of the zero address; each value's
//! own key fields its key's: a strategy's `strategy`, a flip pair's `strategy` and `pair_id`), then put into a state as
//! a load does (7), which must keep STATE.md 2's invariants.

use alloy_primitives::{Address, B256, U256};
use std::collections::BTreeSet;

use super::{Carries, FORMAT, MAGIC};
use crate::REDUCER_VERSION;
use crate::protocol::ids::{MarketId, Pos, Slot, TokenId, VersionNo};
use crate::state::config::DeploymentConfig;
use crate::state::deployment::{
    Accounts, Bindings, Brokers, Delegates, DeploymentState, FeePots, FlipPairs, Hosting, Hourly,
    HourlyKey, Markets, Pairs, PositionKey, Positions, Settings, SlotKey, Slots, Strategies,
    Tokens, Versions, WarmRanges,
};
use crate::state::encoding::{Decode, Reader, read_count};
use crate::state::error::{CanonicalError, SnapshotError};
use crate::state::types::{
    Account, BatchSlot, BindingKey, BookSettings, Broker, Cursor, Delegate, FlipPair, FlipPairKey,
    FlipStrategy, HostingTotal, Market, PairDefaults, PoolOrder, TakeWindow, Token, Version,
    WarmRange,
};

/// A value the encoding cannot stand for, at `at` (STATE.md 8.1).
fn nothing(at: usize, what: &'static str) -> SnapshotError {
    SnapshotError::Encoding(CanonicalError::NotCanonical { at, what })
}

/// Reads a map's or a list's next key, refusing one that does not strictly ascend from `last` (STATE.md 8.1, 8.4).
fn key<K: Decode + Ord + Copy>(
    input: &mut Reader<'_>,
    last: &mut Option<K>,
) -> Result<K, CanonicalError> {
    let at = input.position();
    let key = K::decode_from(input)?;
    if last.is_some_and(|last| last >= key) {
        return Err(CanonicalError::KeysNotAscending { at });
    }
    *last = Some(key);
    Ok(key)
}

/// The sections, decoded, before they are put into a state.
#[derive(Default)]
struct Sections {
    pairs: Vec<((Address, Address), PairDefaults)>,
    tokens: Vec<(TokenId, Token)>,
    markets: Vec<(MarketId, Market)>,
    versions: Vec<((MarketId, VersionNo), Version)>,
    warm_ranges: Vec<((MarketId, VersionNo), Vec<WarmRange>)>,
    positions: Vec<(PositionKey, PoolOrder)>,
    slots: Vec<(SlotKey, BatchSlot)>,
    windows: Vec<(MarketId, TakeWindow)>,
    pots: Vec<(TokenId, U256)>,
    brokers: Vec<(Address, Broker)>,
    delegates: Vec<((Address, Address), Delegate)>,
    hosting: Vec<((Address, TokenId), HostingTotal)>,
    strategies: Vec<(Address, FlipStrategy)>,
    flip_pairs: Vec<(FlipPairKey, FlipPair)>,
    bindings: Vec<(BindingKey, u32)>,
    hourly: Vec<(HourlyKey, U256)>,
    accounts: Vec<((Address, TokenId), u64)>,
}

/// The header (STATE.md 8.4): its block, hash and time.
fn header(
    input: &mut Reader<'_>,
    config: &DeploymentConfig,
) -> Result<(u64, B256, u64), SnapshotError> {
    if input.array::<4>()? != MAGIC {
        return Err(SnapshotError::Magic);
    }
    let format = u16::decode_from(input)?;
    if format != FORMAT {
        return Err(SnapshotError::Format { found: format });
    }
    let reducer = u32::decode_from(input)?;
    if reducer != REDUCER_VERSION {
        return Err(SnapshotError::Reducer { found: reducer });
    }
    chain_and_book(input, config)?;
    Ok(<(u64, B256, u64)>::decode_from(input)?)
}

/// A chain id and a book, which must be the deployment's (STATE.md 8.3).
fn chain_and_book(input: &mut Reader<'_>, config: &DeploymentConfig) -> Result<(), SnapshotError> {
    let chain_id = u64::decode_from(input)?;
    if chain_id != config.chain_id {
        return Err(SnapshotError::ChainId { found: chain_id });
    }
    let book = Address::decode_from(input)?;
    if book != config.book {
        return Err(SnapshotError::Book { found: book });
    }
    Ok(())
}

impl Sections {
    fn pairs(&mut self, input: &mut Reader<'_>) -> Result<(), SnapshotError> {
        let mut last = None;
        for _ in 0..read_count(input)? {
            let at = input.position();
            let pair: (Address, Address) = key(input, &mut last)?;
            let value = PairDefaults::decode_from(input)?;
            if pair.0 >= pair.1 {
                return Err(nothing(at, "a pair default with token0 ≥ token1"));
            }
            if !(value.floor_set || value.share_set) {
                return Err(nothing(at, "a pair default with neither part set"));
            }
            self.pairs.push((pair, value));
        }
        Ok(())
    }

    fn tokens(&mut self, input: &mut Reader<'_>) -> Result<(), SnapshotError> {
        let (mut last, mut addresses) = (None, BTreeSet::new());
        for _ in 0..read_count(input)? {
            let at = input.position();
            let id: TokenId = key(input, &mut last)?;
            let token = Token::decode_from(input)?;
            if !addresses.insert(token.address) {
                return Err(nothing(at, "two tokens of one address"));
            }
            self.tokens.push((id, token));
        }
        Ok(())
    }

    fn markets(&mut self, input: &mut Reader<'_>) -> Result<(), SnapshotError> {
        let mut last = None;
        for _ in 0..read_count(input)? {
            let at = input.position();
            let id: MarketId = key(input, &mut last)?;
            let market = Market::decode_from(input)?;
            if market.market_id != id {
                return Err(nothing(at, "a market under another market's id"));
            }
            self.markets.push((id, market));
            let mut last_version = None;
            for _ in 0..read_count(input)? {
                let at = input.position();
                let version: VersionNo = key(input, &mut last_version)?;
                let value = Version::decode_from(input)?;
                if value.version != version {
                    return Err(nothing(at, "a version under another version's number"));
                }
                self.versions.push(((id, version), value));
                self.version_parts(input, (id, version))?;
            }
            let window = TakeWindow::decode_from(input)?;
            let mut last_take = None;
            for take in &window.takes {
                if last_take.is_some_and(|last| last >= take.ordinal) {
                    return Err(CanonicalError::KeysNotAscending { at }.into());
                }
                last_take = Some(take.ordinal);
            }
            if !window.takes.is_empty() || window.before.is_some() {
                self.windows.push((id, window));
            }
        }
        Ok(())
    }

    /// A version's warm ranges (by `(made, from)`), positions and slots.
    fn version_parts(
        &mut self,
        input: &mut Reader<'_>,
        version: (MarketId, VersionNo),
    ) -> Result<(), SnapshotError> {
        let at = input.position();
        let ranges = Vec::<WarmRange>::decode_from(input)?;
        let ascending = ranges
            .windows(2)
            .all(|pair| matches!(pair, [a, b] if (a.made, a.from) < (b.made, b.from)));
        if !ascending {
            return Err(CanonicalError::KeysNotAscending { at }.into());
        }
        if !ranges.is_empty() {
            self.warm_ranges.push((version, ranges));
        }
        let mut last = None;
        for _ in 0..read_count(input)? {
            let at = input.position();
            let pos: Pos = key(input, &mut last)?;
            let order = PoolOrder::decode_from(input)?;
            if order.pos != pos {
                return Err(nothing(at, "a record under another position"));
            }
            self.positions.push(((version.0, version.1, pos), order));
        }
        let mut last = None;
        for _ in 0..read_count(input)? {
            let at = input.position();
            let (maker, slot): (Address, Slot) = key(input, &mut last)?;
            let value = BatchSlot::decode_from(input)?;
            let indices = value
                .orders
                .iter()
                .zip(0u8..)
                .all(|(order, i)| order.as_ref().is_none_or(|order| order.idx == i));
            if value.maker != maker || value.slot != slot || !indices {
                return Err(nothing(at, "a slot or record under another key"));
            }
            self.slots
                .push(((version.0, version.1, maker, slot), value));
        }
        Ok(())
    }

    fn pots(&mut self, input: &mut Reader<'_>) -> Result<(), SnapshotError> {
        let mut last = None;
        for _ in 0..read_count(input)? {
            let at = input.position();
            let id: TokenId = key(input, &mut last)?;
            let amount = U256::decode_from(input)?;
            if amount.is_zero() {
                return Err(nothing(at, "a fee pot of 0"));
            }
            self.pots.push((id, amount));
        }
        Ok(())
    }

    fn brokers(&mut self, input: &mut Reader<'_>) -> Result<(), SnapshotError> {
        let mut last = None;
        for _ in 0..read_count(input)? {
            let at = input.position();
            let clone: Address = key(input, &mut last)?;
            let broker = Broker::decode_from(input)?;
            if broker.clone != clone {
                return Err(nothing(at, "a broker under another clone"));
            }
            self.brokers.push((clone, broker));
            let mut last = None;
            for _ in 0..read_count(input)? {
                let who: Address = key(input, &mut last)?;
                self.delegates
                    .push(((clone, who), Delegate::decode_from(input)?));
            }
            let mut last = None;
            for _ in 0..read_count(input)? {
                let token: TokenId = key(input, &mut last)?;
                self.hosting
                    .push(((clone, token), HostingTotal::decode_from(input)?));
            }
        }
        Ok(())
    }

    fn strategies(&mut self, input: &mut Reader<'_>) -> Result<(), SnapshotError> {
        let mut last = None;
        for _ in 0..read_count(input)? {
            let at = input.position();
            let address: Address = key(input, &mut last)?;
            let strategy = FlipStrategy::decode_from(input)?;
            if strategy.strategy != address {
                return Err(nothing(at, "a strategy under another address"));
            }
            self.strategies.push((address, strategy));
        }
        let mut last = None;
        for _ in 0..read_count(input)? {
            let at = input.position();
            let pair_key: FlipPairKey = key(input, &mut last)?;
            let pair = FlipPair::decode_from(input)?;
            if (pair.strategy, pair.pair_id) != pair_key {
                return Err(nothing(at, "a flip pair under another key"));
            }
            self.flip_pairs.push((pair_key, pair));
        }
        let mut last = None;
        for _ in 0..read_count(input)? {
            let binding: BindingKey = key(input, &mut last)?;
            self.bindings.push((binding, u32::decode_from(input)?));
        }
        Ok(())
    }

    /// `walletHourly` and `accounts` (STATE.md 8.4).
    fn beside(&mut self, input: &mut Reader<'_>) -> Result<(), SnapshotError> {
        let mut last = None;
        for _ in 0..read_count(input)? {
            let at = input.position();
            let hour: HourlyKey = key(input, &mut last)?;
            let value = U256::decode_from(input)?;
            if value.is_zero() {
                return Err(nothing(at, "an hourly value of 0"));
            }
            self.hourly.push((hour, value));
        }
        let mut last = None;
        for _ in 0..read_count(input)? {
            let account: (Address, TokenId) = key(input, &mut last)?;
            self.accounts.push((account, u64::decode_from(input)?));
        }
        Ok(())
    }
}

/// `mismatchCarry` (STATE.md 8.4).
fn carries(input: &mut Reader<'_>) -> Result<Carries, SnapshotError> {
    let mut carries = Carries::default();
    let mut last = None;
    for _ in 0..read_count(input)? {
        carries.mismatches.insert(key(input, &mut last)?);
    }
    Ok(carries)
}

impl DeploymentState {
    /// The state and carries of a snapshot file (STATE.md 8.3 step 4, 8.4), uncompressed, for the deployment
    /// `config`: its format and reducer this build's, its chain and book the deployment's, its header the cursor's
    /// block, hash and time. Its journal is empty; its balances unread (8.3 step 5).
    pub fn import_snapshot(
        config: DeploymentConfig,
        bytes: &[u8],
    ) -> Result<(Self, Carries), SnapshotError> {
        let mut input = Reader::new(bytes);
        let head = header(&mut input, &config)?;
        chain_and_book(&mut input, &config)?;
        let at = input.position();
        let settings = BookSettings::decode_from(&mut input)?;
        if settings.pending_owner == Some(Address::ZERO) {
            return Err(nothing(at, "a pending owner of the zero address"));
        }
        let mut sections = Sections::default();
        sections.pairs(&mut input)?;
        sections.tokens(&mut input)?;
        sections.markets(&mut input)?;
        sections.pots(&mut input)?;
        sections.brokers(&mut input)?;
        sections.strategies(&mut input)?;
        let cursor = Cursor::decode_from(&mut input)?;
        if (cursor.block, cursor.hash, cursor.time) != head {
            return Err(SnapshotError::Header);
        }
        sections.beside(&mut input)?;
        let carries = carries(&mut input)?;
        if input.position() < bytes.len() {
            return Err(CanonicalError::TrailingBytes {
                at: input.position(),
            }
            .into());
        }
        let state = Self::from_sections(config, cursor, settings, sections)?;
        // STATE.md 2's invariants: the same check as a debug build's after every block, in every build.
        if let Some(what) = state.broken_invariant() {
            return Err(SnapshotError::Invariant { what });
        }
        Ok((state, carries))
    }

    /// The state the sections hold, put in as a load does (STATE.md 7).
    fn from_sections(
        config: DeploymentConfig,
        cursor: Cursor,
        settings: BookSettings,
        s: Sections,
    ) -> Result<Self, SnapshotError> {
        let mut state = Self::new(config, settings.owner, cursor);
        state.install::<Settings>((), settings)?;
        s.pairs
            .into_iter()
            .try_for_each(|(k, v)| state.install::<Pairs>(k, v))?;
        s.tokens
            .into_iter()
            .try_for_each(|(k, v)| state.install::<Tokens>(k, v))?;
        s.markets
            .into_iter()
            .try_for_each(|(k, v)| state.install::<Markets>(k, v))?;
        s.versions
            .into_iter()
            .try_for_each(|(k, v)| state.install::<Versions>(k, v))?;
        s.warm_ranges
            .into_iter()
            .try_for_each(|(k, v)| state.install::<WarmRanges>(k, v))?;
        s.positions
            .into_iter()
            .try_for_each(|(k, v)| state.install::<Positions>(k, v))?;
        s.slots
            .into_iter()
            .try_for_each(|(k, v)| state.install::<Slots>(k, v))?;
        for (key, touched_block) in s.accounts {
            let account = Account {
                balance: None,
                read_block: None,
                touched_block,
            };
            state.install::<Accounts>(key, account)?;
        }
        s.pots
            .into_iter()
            .try_for_each(|(k, v)| state.install::<FeePots>(k, v))?;
        s.brokers
            .into_iter()
            .try_for_each(|(k, v)| state.install::<Brokers>(k, v))?;
        s.delegates
            .into_iter()
            .try_for_each(|(k, v)| state.install::<Delegates>(k, v))?;
        s.strategies
            .into_iter()
            .try_for_each(|(k, v)| state.install::<Strategies>(k, v))?;
        s.flip_pairs
            .into_iter()
            .try_for_each(|(k, v)| state.install::<FlipPairs>(k, v))?;
        s.bindings
            .into_iter()
            .try_for_each(|(k, v)| state.install::<Bindings>(k, v))?;
        s.hourly
            .into_iter()
            .try_for_each(|(k, v)| state.install::<Hourly>(k, v))?;
        s.hosting
            .into_iter()
            .try_for_each(|(k, v)| state.install::<Hosting>(k, v))?;
        for (market, window) in s.windows {
            state.install_window(market, window);
        }
        Ok(state)
    }
}
