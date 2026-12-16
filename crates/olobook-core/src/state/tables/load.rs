//! The whole state as the rows of its tables, and a state loaded back from them (STATE.md 7): each position's row of
//! the highest incarnation, each slot index's likewise, each version's warm ranges in `(block_number, log_index,
//! from_pos)` order; the views rebuilt from the records.

use std::collections::BTreeMap;

use crate::protocol::error::UnitsError;
use crate::protocol::ids::{MarketId, Ordinal};
use crate::state::config::DeploymentConfig;
use crate::state::deployment::{
    Accounts, Bindings, Brokers, Delegates, DeploymentState, FeePots, FlipPairs, Hosting, Hourly,
    Markets, Pairs, Positions, Settings, Slots, Strategies, Tokens, Versions, WarmRanges,
};
use crate::state::encoding::decode;
use crate::state::error::CanonicalError;
use crate::state::tables::Table;
use crate::state::tables::images::{
    account_row, batch_record, batch_row, binding_row, delegate_row, hosting_row, market_row,
    pair_row, pool_record, pool_row, slot_row, token_row, version_row, warm_row,
};
use crate::state::tables::rows::{
    AccountRow, BatchOrderRow, BatchSlotRow, BindingRow, DelegateRow, FeePotRow, HostingRow,
    HourlyRow, MarketRow, PairDefaultRow, PoolOrderRow, TokenRow, VersionRow, WarmRangeRow,
};
use crate::state::types::{
    Account, BatchSlot, BookSettings, Broker, Cursor, Delegate, FlipPair, FlipStrategy,
    HostingTotal, Market, PairDefaults, TakeWindow, Token, Version, WarmRange,
};

/// Every row of the current-state tables of one deployment (SCHEMA.md 3; `wallet_hourly`, 4.5), `dep` left out.
/// `pool_orders` and `batch_orders` may hold older incarnations too: a load keeps the highest.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StateRows {
    /// `book_settings`.
    pub settings: Option<BookSettings>,
    /// `pair_defaults`.
    pub pair_defaults: Vec<PairDefaultRow>,
    /// `tokens`.
    pub tokens: Vec<TokenRow>,
    /// `markets`.
    pub markets: Vec<MarketRow>,
    /// `market_versions`.
    pub versions: Vec<VersionRow>,
    /// `warm_ranges`.
    pub warm_ranges: Vec<WarmRangeRow>,
    /// `pool_orders`.
    pub pool_orders: Vec<PoolOrderRow>,
    /// `batch_slots`.
    pub batch_slots: Vec<BatchSlotRow>,
    /// `batch_orders`.
    pub batch_orders: Vec<BatchOrderRow>,
    /// `book_accounts`.
    pub accounts: Vec<AccountRow>,
    /// `fee_pots`.
    pub fee_pots: Vec<FeePotRow>,
    /// `brokers`.
    pub brokers: Vec<Broker>,
    /// `broker_delegates`.
    pub delegates: Vec<DelegateRow>,
    /// `flip_strategies`.
    pub strategies: Vec<FlipStrategy>,
    /// `wallet_hourly`.
    pub hourly: Vec<HourlyRow>,
    /// `hosting_totals`.
    pub hosting: Vec<HostingRow>,
    /// `flip_pairs`.
    pub flip_pairs: Vec<FlipPair>,
    /// `flip_leg_bindings`.
    pub bindings: Vec<BindingRow>,
}

impl StateRows {
    /// Adds a row, encoded as an undo record's rows are (STATE.md 6.2), to its table's list; `book_settings` holds
    /// one row, which a second replaces.
    pub fn push_encoded(&mut self, table: Table, row: &[u8]) -> Result<(), CanonicalError> {
        match table {
            Table::BookSettings => self.settings = Some(decode(row)?),
            Table::PairDefaults => self.pair_defaults.push(decode(row)?),
            Table::Tokens => self.tokens.push(decode(row)?),
            Table::Markets => self.markets.push(decode(row)?),
            Table::MarketVersions => self.versions.push(decode(row)?),
            Table::WarmRanges => self.warm_ranges.push(decode(row)?),
            Table::PoolOrders => self.pool_orders.push(decode(row)?),
            Table::BatchSlots => self.batch_slots.push(decode(row)?),
            Table::BatchOrders => self.batch_orders.push(decode(row)?),
            Table::BookAccounts => self.accounts.push(decode(row)?),
            Table::FeePots => self.fee_pots.push(decode(row)?),
            Table::Brokers => self.brokers.push(decode(row)?),
            Table::BrokerDelegates => self.delegates.push(decode(row)?),
            Table::FlipStrategies => self.strategies.push(decode(row)?),
            Table::WalletHourly => self.hourly.push(decode(row)?),
            Table::HostingTotals => self.hosting.push(decode(row)?),
            Table::FlipPairs => self.flip_pairs.push(decode(row)?),
            Table::FlipLegBindings => self.bindings.push(decode(row)?),
        }
        Ok(())
    }
}

/// Why rows do not load into a state.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum LoadError {
    /// A row no state holds: `what` says why.
    #[error("table {table:?}: {what}")]
    Row {
        /// The table.
        table: Table,
        /// What is wrong.
        what: &'static str,
    },
    /// A record the state cannot hold.
    #[error("a record the state cannot hold: {source}")]
    Units {
        /// What it breaks.
        source: UnitsError,
    },
}

fn bad(table: Table, what: &'static str) -> LoadError {
    LoadError::Row { table, what }
}

impl From<UnitsError> for LoadError {
    fn from(source: UnitsError) -> Self {
        Self::Units { source }
    }
}

impl DeploymentState {
    /// The state as the rows of its tables (STATE.md 1): each position's and slot index's latest incarnation.
    pub fn to_rows(&self) -> StateRows {
        let book = self.book();
        let mut rows = StateRows {
            settings: book.settings().cloned(),
            ..StateRows::default()
        };
        rows.pair_defaults = book.pair_defaults().map(|(k, v)| pair_row(*k, v)).collect();
        rows.tokens = book.tokens().map(|(k, v)| token_row(*k, v)).collect();
        rows.markets = book.markets().map(|(_, m)| market_row(m)).collect();
        rows.versions = book.versions().map(|(k, v)| version_row(*k, v)).collect();
        for (key, _) in book.versions() {
            rows.warm_ranges
                .extend(book.warm_ranges(*key).iter().map(|r| warm_row(*key, r)));
        }
        rows.pool_orders = book.positions().map(|(k, r)| pool_row(*k, r)).collect();
        for (key, slot) in book.slots() {
            rows.batch_slots.push(slot_row(*key, slot));
            rows.batch_orders
                .extend(slot.orders.iter().flatten().map(|o| batch_row(*key, o)));
        }
        rows.accounts = self.accounts().map(|(k, a)| account_row(*k, a)).collect();
        rows.fee_pots = book
            .fee_pots()
            .map(|(id, amount)| FeePotRow {
                token_id: *id,
                amount: *amount,
            })
            .collect();
        rows.brokers = book.brokers().map(|(_, b)| b.clone()).collect();
        rows.delegates = book.delegates().map(|(k, d)| delegate_row(*k, d)).collect();
        rows.strategies = book.strategies().map(|(_, s)| s.clone()).collect();
        rows.hourly = self
            .hourly()
            .map(|((owner, market_id, hour), value)| HourlyRow {
                owner: *owner,
                market_id: *market_id,
                hour: *hour,
                value: *value,
            })
            .collect();
        rows.hosting = book.hosting().map(|(k, h)| hosting_row(*k, h)).collect();
        rows.flip_pairs = book.flip_pairs().map(|(_, p)| *p).collect();
        rows.bindings = book
            .bindings()
            .map(|(k, pair_id)| binding_row(*k, *pair_id))
            .collect();
        rows
    }

    /// The state the rows hold at `cursor` (STATE.md 7, steps 1 to 5), its take windows read apart (step 4). Its
    /// journal is empty: `load_journal` adds it (step 6).
    pub fn from_rows(
        config: DeploymentConfig,
        cursor: Cursor,
        rows: &StateRows,
        windows: BTreeMap<MarketId, TakeWindow>,
    ) -> Result<Self, LoadError> {
        let settings = rows
            .settings
            .clone()
            .ok_or(bad(Table::BookSettings, "no row"))?;
        let mut state = Self::new(config, settings.owner, cursor);
        state.install::<Settings>((), settings)?;
        for r in &rows.pair_defaults {
            let value = PairDefaults {
                floor_ppm: r.floor_ppm,
                floor_set: r.floor_set,
                maker_bps: r.maker_bps,
                share_set: r.share_set,
            };
            state.install::<Pairs>((r.token0, r.token1), value)?;
        }
        for r in &rows.tokens {
            let value = Token {
                address: r.address,
                symbol: r.symbol.clone(),
                name: r.name.clone(),
                decimals: r.decimals,
                registered_block: r.registered_block,
                metadata_block: r.metadata_block,
            };
            state.install::<Tokens>(r.token_id, value)?;
        }
        load_markets(&mut state, rows)?;
        load_orders(&mut state, rows)?;
        load_accounts(&mut state, rows)?;
        for (market, window) in windows {
            state.install_window(market, window);
        }
        Ok(state)
    }
}

fn at(block: u64, log_index: u32) -> Ordinal {
    Ordinal {
        block,
        log_index,
        sub_index: 0,
    }
}

fn load_markets(state: &mut DeploymentState, rows: &StateRows) -> Result<(), LoadError> {
    for r in &rows.markets {
        let value = Market {
            market_id: r.market_id,
            key: r.key,
            base_id: r.base_id,
            quote_id: r.quote_id,
            spacing: r.spacing,
            min_quote: r.min_quote,
            proprietary: r.proprietary,
            proprietary_lister: r.proprietary_lister,
            proprietary_policy: r.proprietary_policy,
            current_version: r.current_version,
            listing_fee_paid: r.listing_fee_paid,
            listed: at(r.listed_block, r.listed_log_index),
            listed_tx: r.listed_tx,
            listed_time: r.listed_time,
        };
        state.install::<Markets>(r.market_id, value)?;
    }
    for r in &rows.versions {
        let value = Version {
            version: r.version,
            fee_ppm: r.fee_ppm,
            maker_bps: r.maker_bps,
            cause: r.cause,
            made: at(r.block_number, r.log_index),
            made_tx: r.tx_hash,
            made_time: r.block_time,
        };
        state.install::<Versions>((r.market_id, r.version), value)?;
    }
    // Each version's list in `(block_number, log_index, from_pos)` order (STATE.md 7, step 1).
    let mut lists: BTreeMap<_, Vec<&WarmRangeRow>> = BTreeMap::new();
    for r in &rows.warm_ranges {
        lists.entry((r.market_id, r.version)).or_default().push(r);
    }
    for (key, mut list) in lists {
        list.sort_by_key(|r| (r.block_number, r.log_index, r.from_pos));
        let ranges = list
            .into_iter()
            .map(|r| WarmRange {
                from: r.from_pos,
                n: r.n,
                made: at(r.block_number, r.log_index),
            })
            .collect();
        state.install::<WarmRanges>(key, ranges)?;
    }
    Ok(())
}

fn load_orders(state: &mut DeploymentState, rows: &StateRows) -> Result<(), LoadError> {
    let mut latest = BTreeMap::new();
    for r in &rows.pool_orders {
        let (key, record) =
            pool_record(r).ok_or(bad(Table::PoolOrders, "half of a nullable column group"))?;
        let keep = latest
            .get(&key)
            .is_none_or(|kept: &crate::state::types::PoolOrder| {
                kept.incarnation < record.incarnation
            });
        if keep {
            latest.insert(key, record);
        }
    }
    for (key, record) in latest {
        state.install::<Positions>(key, record)?;
    }
    let mut slots: BTreeMap<_, BatchSlot> = BTreeMap::new();
    for r in &rows.batch_slots {
        let slot = BatchSlot {
            maker: r.maker,
            slot: r.slot,
            word: r.word,
            set: r.set,
            update_count: r.update_count,
            orders: Default::default(),
        };
        slots.insert((r.market_id, r.version, r.maker, r.slot), slot);
    }
    for r in &rows.batch_orders {
        let slot = slots
            .get_mut(&(r.market_id, r.version, r.maker, r.slot))
            .ok_or(bad(Table::BatchOrders, "a row without its slot"))?;
        let entry = slot
            .orders
            .get_mut(usize::from(r.idx))
            .ok_or(bad(Table::BatchOrders, "an index above 3"))?;
        if entry
            .as_ref()
            .is_none_or(|kept| kept.incarnation < r.incarnation)
        {
            *entry = Some(batch_record(r));
        }
    }
    for (key, slot) in slots {
        state.install::<Slots>(key, slot)?;
    }
    Ok(())
}

fn load_accounts(state: &mut DeploymentState, rows: &StateRows) -> Result<(), LoadError> {
    for r in &rows.accounts {
        let value = Account {
            balance: r.balance,
            read_block: r.read_block,
            touched_block: r.touched_block,
        };
        state.install::<Accounts>((r.owner, r.token_id), value)?;
    }
    for r in &rows.fee_pots {
        state.install::<FeePots>(r.token_id, r.amount)?;
    }
    for b in &rows.brokers {
        state.install::<Brokers>(b.clone, b.clone())?;
    }
    for r in &rows.delegates {
        let value = Delegate {
            generation: r.generation,
            expiry: r.expiry,
            actions: r.actions,
            all_markets: r.all_markets,
            retired: r.retired,
            market_permissions: r.market_permissions.clone(),
            inflow: r.inflow.clone(),
        };
        state.install::<Delegates>((r.clone, r.who), value)?;
    }
    for s in &rows.strategies {
        state.install::<Strategies>(s.strategy, s.clone())?;
    }
    for r in &rows.hourly {
        state.install::<Hourly>((r.owner, r.market_id, r.hour), r.value)?;
    }
    for r in &rows.hosting {
        let value = HostingTotal {
            deposited: r.deposited,
            withdrawn: r.withdrawn,
            deposited_value: r.deposited_value,
            withdrawn_value: r.withdrawn_value,
        };
        state.install::<Hosting>((r.clone, r.token_id), value)?;
    }
    for p in &rows.flip_pairs {
        state.install::<FlipPairs>((p.strategy, p.pair_id), *p)?;
    }
    for r in &rows.bindings {
        state.install::<Bindings>((r.strategy, r.market_id, r.version, r.pos), r.pair_id)?;
    }
    Ok(())
}
