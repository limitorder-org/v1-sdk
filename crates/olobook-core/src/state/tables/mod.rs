//! The current-state tables (SCHEMA.md 3, and `wallet_hourly`, 4.5) as the state's second form (STATE.md 1): the
//! rows each entity is (images), the whole state as rows (`to_rows`) and back (STATE.md 7, `from_rows`), and a single
//! order row as its record (`pool_record`, `batch_record`), for a reader of rows the state no longer holds.

pub(crate) mod images;
mod load;
pub mod rows;

pub use images::{batch_record, pool_record};
pub use load::{LoadError, StateRows};

/// A row the state's blocks wrote (SCHEMA.md 6, steps 3 to 5): its table, the encoding of its primary key and its
/// image after the last write, each as an undo record's rows encode them (STATE.md 6.2); none: the row was deleted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowWrite {
    /// The table.
    pub table: Table,
    /// The primary key's encoding.
    pub key: Vec<u8>,
    /// The row's encoding; none: deleted.
    pub row: Option<Vec<u8>>,
}

/// A table of STATE.md 6.2's list, by its code.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Table {
    /// 1.
    BookSettings,
    /// 2.
    PairDefaults,
    /// 3.
    Tokens,
    /// 4.
    Markets,
    /// 5.
    MarketVersions,
    /// 6.
    WarmRanges,
    /// 7.
    PoolOrders,
    /// 8.
    BatchSlots,
    /// 9.
    BatchOrders,
    /// 10.
    BookAccounts,
    /// 11.
    FeePots,
    /// 12.
    Brokers,
    /// 13.
    BrokerDelegates,
    /// 14.
    FlipStrategies,
    /// 15.
    WalletHourly,
    /// 16.
    HostingTotals,
    /// 17.
    FlipPairs,
    /// 18.
    FlipLegBindings,
}

impl Table {
    /// Its code in an undo record (STATE.md 6.2).
    pub fn code(self) -> u8 {
        match self {
            Self::BookSettings => 1,
            Self::PairDefaults => 2,
            Self::Tokens => 3,
            Self::Markets => 4,
            Self::MarketVersions => 5,
            Self::WarmRanges => 6,
            Self::PoolOrders => 7,
            Self::BatchSlots => 8,
            Self::BatchOrders => 9,
            Self::BookAccounts => 10,
            Self::FeePots => 11,
            Self::Brokers => 12,
            Self::BrokerDelegates => 13,
            Self::FlipStrategies => 14,
            Self::WalletHourly => 15,
            Self::HostingTotals => 16,
            Self::FlipPairs => 17,
            Self::FlipLegBindings => 18,
        }
    }

    /// The table a code names (STATE.md 6.2).
    pub fn from_code(code: u8) -> Option<Self> {
        let table = match code {
            1 => Self::BookSettings,
            2 => Self::PairDefaults,
            3 => Self::Tokens,
            4 => Self::Markets,
            5 => Self::MarketVersions,
            6 => Self::WarmRanges,
            7 => Self::PoolOrders,
            8 => Self::BatchSlots,
            9 => Self::BatchOrders,
            10 => Self::BookAccounts,
            11 => Self::FeePots,
            12 => Self::Brokers,
            13 => Self::BrokerDelegates,
            14 => Self::FlipStrategies,
            15 => Self::WalletHourly,
            16 => Self::HostingTotals,
            17 => Self::FlipPairs,
            18 => Self::FlipLegBindings,
            _ => return None,
        };
        Some(table)
    }

    /// Whether its rows are incarnations that stay when the memory entity moves to a newer one (STATE.md 6.1: a
    /// position holds its latest record, the table a row per incarnation).
    pub(crate) fn keeps_rows(self) -> bool {
        match self {
            Self::PoolOrders | Self::BatchOrders => true,
            Self::BookSettings
            | Self::PairDefaults
            | Self::Tokens
            | Self::Markets
            | Self::MarketVersions
            | Self::WarmRanges
            | Self::BatchSlots
            | Self::BookAccounts
            | Self::FeePots
            | Self::Brokers
            | Self::BrokerDelegates
            | Self::FlipStrategies
            | Self::WalletHourly
            | Self::HostingTotals
            | Self::FlipPairs
            | Self::FlipLegBindings => false,
        }
    }
}
