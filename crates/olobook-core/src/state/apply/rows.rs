//! Building `order_events` rows (SCHEMA.md 4.3; EVENTS.md 4.12, 4.13): the order, its side, tick and open before
//! and after, and what the call settled, refunded and escrowed. A field no setter names is 0 or none.

use alloy_primitives::{Address, U256};

use crate::protocol::ids::Tick;
use crate::state::apply::context::LogAt;
use crate::state::apply::pool::Terms;
use crate::state::deployment::PositionKey;
use crate::state::formulas::settle::Settle;
use crate::state::rows::{OrderEventKind, OrderEventRow, RowOrder};
use crate::state::types::{BatchOrder, PoolOrder};

/// An order's side, tick and open at one moment.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RowSide {
    pub(crate) is_bid: bool,
    pub(crate) tick: Tick,
    pub(crate) open: U256,
}

impl RowSide {
    /// A pool record's.
    pub(crate) fn of(record: &PoolOrder) -> Self {
        Self {
            is_bid: record.is_bid,
            tick: record.tick,
            open: record.open,
        }
    }

    /// A batch record's.
    pub(crate) fn of_batch(record: &BatchOrder) -> Self {
        Self {
            is_bid: record.is_bid,
            tick: record.tick,
            open: record.open,
        }
    }
}

/// A row being built.
#[derive(Clone, Debug)]
pub(crate) struct RowBuilder {
    row: OrderEventRow,
}

/// A row of a pool record.
pub(crate) fn order_event(
    at: &LogAt,
    terms: &Terms,
    key: PositionKey,
    record: &PoolOrder,
    kind: OrderEventKind,
) -> RowBuilder {
    row(
        at,
        terms,
        RowOrder::Pool { pos: key.2 },
        record.incarnation,
        (record.maker, record.owner),
        kind,
    )
}

/// A row of any record.
pub(crate) fn row(
    at: &LogAt,
    terms: &Terms,
    order: RowOrder,
    incarnation: u32,
    (maker, owner): (Address, Address),
    kind: OrderEventKind,
) -> RowBuilder {
    RowBuilder {
        row: OrderEventRow {
            block_number: at.ordinal.block,
            log_index: at.ordinal.log_index,
            sub_index: at.ordinal.sub_index,
            seq: 0,
            block_time: at.time,
            tx_hash: at.tx,
            call_log_index: at.ordinal.log_index,
            kind,
            market_id: terms.market_id,
            version: terms.version,
            order,
            incarnation,
            maker,
            owner,
            is_bid_before: None,
            is_bid_after: None,
            tick_before: None,
            tick_after: None,
            open_before: U256::ZERO,
            open_after: U256::ZERO,
            filled_paid: U256::ZERO,
            proceeds: U256::ZERO,
            fee: U256::ZERO,
            maker_part: U256::ZERO,
            refund: U256::ZERO,
            escrow: U256::ZERO,
            give_back: U256::ZERO,
        },
    }
}

impl RowBuilder {
    /// Its `seq` and `call_log_index`.
    pub(crate) fn seq(mut self, seq: u8, call_log_index: u32) -> Self {
        self.row.seq = seq;
        self.row.call_log_index = call_log_index;
        self
    }

    /// The order before.
    pub(crate) fn before(mut self, side: RowSide) -> Self {
        self.row.is_bid_before = Some(side.is_bid);
        self.row.tick_before = Some(side.tick);
        self.row.open_before = side.open;
        self
    }

    /// The order after (`None`: ended) and its open.
    pub(crate) fn after(mut self, side: Option<RowSide>, open: U256) -> Self {
        self.row.is_bid_after = side.map(|side| side.is_bid);
        self.row.tick_after = side.map(|side| side.tick);
        self.row.open_after = open;
        self
    }

    /// What a settle paid.
    pub(crate) fn settled(mut self, paid: &Settle) -> Self {
        self.row.filled_paid = paid.filled;
        self.row.proceeds = paid.proceeds;
        self.row.fee = paid.fee;
        self.row.maker_part = paid.part;
        self
    }

    /// The open escrow returned.
    pub(crate) fn refund(mut self, refund: U256) -> Self {
        self.row.refund = refund;
        self
    }

    /// The escrow taken.
    pub(crate) fn escrow(mut self, escrow: U256) -> Self {
        self.row.escrow = escrow;
        self
    }

    /// A kept batch bid's give-back.
    pub(crate) fn give_back(mut self, give_back: U256) -> Self {
        self.row.give_back = give_back;
        self
    }

    /// The row.
    pub(crate) fn build(self) -> OrderEventRow {
        self.row
    }
}
