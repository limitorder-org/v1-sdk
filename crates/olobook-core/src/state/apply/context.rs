//! What a handler works with besides the state: where its log sits (EVENTS.md 1.2), what its transaction did so far
//! (EVENTS.md 1.3: the previous book log; 4.2, 7.6: the markets it listed), and what the event produces (the orders
//! it changed for the crossing classes, STATE.md 5.2; the touched pairs, EVENTS.md 1.6; the history rows).

use alloy_primitives::{Address, B256, U256};
use std::collections::{BTreeMap, BTreeSet};

use crate::protocol::error::{ArithmeticError, UnitsError};
use crate::protocol::events::Transfer;
use crate::protocol::ids::{MarketId, Ordinal, Pos, Tick, TokenId, VersionNo};
use crate::state::apply::block::BookTransfer;
use crate::state::apply::flows::Flows;
use crate::state::deployment::{OrderKey, PositionKey};
use crate::state::error::{ApplyError, Check, LogRef};
use crate::state::rows::HistoryRows;

/// Where a log, or a part of it, sits: its position, transaction and block time.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LogAt {
    pub(crate) ordinal: Ordinal,
    pub(crate) tx: B256,
    pub(crate) time: u64,
}

impl LogAt {
    pub(crate) fn log_ref(&self) -> LogRef {
        LogRef {
            ordinal: self.ordinal,
            tx: self.tx,
        }
    }

    /// The same log's part `sub_index` (EVENTS.md 1.2).
    pub(crate) fn part(&self, sub_index: u32) -> Self {
        Self {
            ordinal: Ordinal {
                sub_index,
                ..self.ordinal
            },
            ..*self
        }
    }

    /// An inconsistent log (EVENTS.md 1.5).
    pub(crate) fn check(&self, check: Check) -> ApplyError {
        ApplyError::Inconsistent {
            at: self.log_ref(),
            check: Box::new(check),
        }
    }

    /// Amounts that leave their bounds.
    pub(crate) fn arithmetic(&self, source: ArithmeticError) -> ApplyError {
        ApplyError::Arithmetic {
            at: self.log_ref(),
            source,
        }
    }

    /// A record the state cannot hold.
    pub(crate) fn invariant(&self, source: UnitsError) -> ApplyError {
        ApplyError::Invariant {
            at: self.log_ref(),
            source,
        }
    }

    /// A state that breaks an invariant of STATE.md 2.
    pub(crate) fn state(&self, what: &'static str) -> ApplyError {
        ApplyError::State {
            at: self.log_ref(),
            what,
        }
    }
}

/// The book log before the current one in its transaction (EVENTS.md 1.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PreviousBookLog {
    /// Its log index.
    pub(crate) log_index: u32,
    /// When it was a `Claimed`: the order it settled.
    pub(crate) claimed: Option<PositionKey>,
}

/// What the transaction being applied did so far.
#[derive(Clone, Debug, Default)]
pub(crate) struct TxState {
    /// The transaction.
    pub(crate) hash: B256,
    /// The book log before the current one.
    pub(crate) previous: Option<PreviousBookLog>,
    /// The markets it listed with C's bit 170, and whether their `ProprietaryMarketListed` came (EVENTS.md 4.2, 7.6).
    pub(crate) proprietary: BTreeMap<MarketId, bool>,
    /// The markets it listed.
    pub(crate) listed: BTreeSet<MarketId>,
    /// Its book calls and token Transfers, in position order: the epilogue's inputs (EVENTS.md 7.3, 7.4).
    pub(crate) entries: Vec<TxEntry>,
    /// Its history rows, completed by the epilogue (EVENTS.md 7.2 to 7.4).
    pub(crate) rows: HistoryRows,
    /// The pool records a `Placed` or an Ops PLACE created in it that no pair log has bound since, by position: their
    /// maker and incarnation (EVENTS.md 5.6). Not state: dropped with the transaction.
    pub(crate) unbound: BTreeMap<PositionKey, (Address, u32)>,
    /// The pool records a `Placed` or a `Modified` of it made or changed, by position and incarnation, each with the
    /// `open` the last `Modified` of it replaced, 0 when only a `Placed` made it (EVENTS.md 4.9's `o`, 5.6).
    pub(crate) logged: BTreeMap<(PositionKey, u32), U256>,
    /// The pool records a `Cancelled` of it ended, by position (EVENTS.md 5.6, a move's `grown_by`).
    pub(crate) cancelled: BTreeMap<PositionKey, CancelledRecord>,
    /// The pool records any cancel ended, a `Cancelled` or an Ops CANCEL, by position, each with its `open` just
    /// before (EVENTS.md 5.6's second list, a `PairCancelled`'s amounts). It keeps every maker's, where that list keeps
    /// those of clones with a strategy: a row reads only its strategy's clone's. Not state: dropped with the
    /// transaction.
    pub(crate) ended: BTreeMap<PositionKey, CancelledRecord>,
    /// The clones whose home market it set (EVENTS.md 7.5).
    pub(crate) homes: BTreeSet<Address>,
}

/// A pool record a `Cancelled` ended: its maker, side and tick, and its `open` just before (EVENTS.md 5.6).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CancelledRecord {
    pub(crate) maker: Address,
    pub(crate) is_bid: bool,
    pub(crate) tick: Tick,
    pub(crate) open: U256,
}

/// A book call or a token Transfer of the transaction, as the epilogue reads them (EVENTS.md 7.3, 7.4).
#[derive(Clone, Debug)]
pub(crate) enum TxEntry {
    /// A book log.
    Book(BookCall),
    /// A token `Transfer` into or out of the book (F8, F9).
    Transfer {
        /// Its log index.
        log_index: u32,
        /// The Transfer.
        transfer: Transfer,
    },
}

/// When a book call moves its tokens relative to its log (EVENTS.md 7.3, "Pre- and post-settle logs").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Settle {
    /// Its tokens move, then it logs.
    Pre,
    /// It logs, then its tokens move.
    Post,
    /// It moves no token.
    None,
}

/// What a book call can move (EVENTS.md 7.4, "Can move").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Moves {
    /// Nothing.
    Nothing,
    /// The market's base or quote, into the book, out of it, or either.
    Market {
        base: Address,
        quote: Address,
        into: bool,
        out: bool,
    },
    /// A take: its input token in, its output token out (value `got`).
    Take {
        input: Address,
        output: Address,
        paid: U256,
        got: U256,
    },
    /// A deposit of `token` from `user`.
    Deposit {
        token: Address,
        user: Address,
        amount: U256,
    },
    /// A withdrawal, or a fee collection, of `token` to `to`.
    Out {
        token: Address,
        to: Address,
        amount: U256,
    },
    /// Any token, either way (Ops).
    Any,
}

/// A book log as the epilogue reads it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct BookCall {
    /// Its log index.
    pub(crate) log_index: u32,
    /// When it moves its tokens.
    pub(crate) settle: Settle,
    /// A `Take` or `Placed`: a multicall TAKE op's moves its tokens after it, with the stream's (EVENTS.md 7.3, "A
    /// multicall TAKE op"), so it is a post-settle candidate too.
    pub(crate) deferrable: bool,
    /// The address its log names as acting (EVENTS.md 7.4, "caller"); none for FeesCollected.
    pub(crate) caller: Option<Address>,
    /// What it can move.
    pub(crate) moves: Moves,
}

impl TxState {
    /// A new transaction.
    pub(crate) fn new(hash: B256) -> Self {
        Self {
            hash,
            ..Self::default()
        }
    }
}

/// What one event produced besides its state changes.
#[derive(Clone, Debug, Default)]
pub(crate) struct EventOut {
    /// The markets whose orders it changed, each with the orders it placed or gave a new queue ordinal (STATE.md 5.2).
    pub(crate) markets: BTreeMap<MarketId, BTreeSet<OrderKey>>,
    /// The pairs whose balance it may have changed (EVENTS.md 1.6).
    pub(crate) touched: BTreeSet<(Address, TokenId)>,
    /// Its history rows.
    pub(crate) rows: HistoryRows,
    /// The pool records it created, a `Placed`'s or an Ops PLACE's: position, maker and incarnation (EVENTS.md 5.6).
    pub(crate) placed: Vec<(PositionKey, Address, u32)>,
    /// The pool record a `Placed` or a `Modified` made or changed: position, incarnation and the `open` a `Modified`
    /// replaced, 0 for a `Placed` (EVENTS.md 4.9, 5.6).
    pub(crate) logged: Option<((PositionKey, u32), U256)>,
    /// The pool record a `Cancelled` ended (EVENTS.md 5.6).
    pub(crate) cancelled: Option<(PositionKey, CancelledRecord)>,
    /// The pool records its cancels ended, a `Cancelled`'s or an Ops log's CANCELs, in order (EVENTS.md 5.6).
    pub(crate) ended: Vec<(PositionKey, CancelledRecord)>,
    /// The clones whose home market it set (EVENTS.md 7.5).
    pub(crate) homes: BTreeSet<Address>,
    /// Its flows of checked accounts (SYNC.md 5.4) that no row carries: escrows, the router's withdrawals, flashes.
    pub(crate) flows: Flows,
    /// A token log's Transfer to or from the book (EVENTS.md 3.6).
    pub(crate) transfers: Vec<BookTransfer>,
}

impl EventOut {
    /// The event changed market `market`'s orders.
    pub(crate) fn changed(&mut self, market: MarketId) {
        self.markets.entry(market).or_default();
    }

    /// The event placed `order`, or gave it a new queue ordinal.
    pub(crate) fn arrived(&mut self, order: OrderKey) {
        self.markets
            .entry(order.market())
            .or_default()
            .insert(order);
    }

    /// The event touched `(address, token)`.
    pub(crate) fn touch(&mut self, address: Address, token: TokenId) {
        self.touched.insert((address, token));
    }
}

/// An order to rest: from a `Placed` word or an Ops PLACE.
#[derive(Clone, Copy, Debug)]
pub(crate) struct NewOrder {
    pub(crate) market_id: MarketId,
    pub(crate) version: VersionNo,
    pub(crate) pos: Pos,
    pub(crate) maker: Address,
    pub(crate) is_bid: bool,
    pub(crate) tick: Tick,
    pub(crate) q: u8,
    pub(crate) stored: U256,
}
