//! Applying a block (SYNC.md 6.1; EVENTS.md 1.2 to 1.6, 2.1, 7, 8): the block prologue, then the logs in position order
//! (each transaction's prologue before its first log and epilogue after its last), each book log decoded by the book's
//! table and applied by its handler with its crossing classes settled after it (STATE.md 5.2), each periphery or token
//! log by its source; then the touched accounts (EVENTS.md 1.6) and the take windows (STATE.md 4.1). A book log that
//! does not decode or breaks a check stops the block, which leaves no trace (EVENTS.md 1.5); a periphery log that does
//! writes an anomaly and the block goes on. What the block produced is given out with its logs' Transfers to or from
//! the book, which change no state (EVENTS.md 3.6, 6; BACKEND_API 5.2).

use alloy_primitives::{Address, B256};
use std::collections::{BTreeMap, BTreeSet};

use crate::protocol::events::{BookEvent, RawLog, decode_book};
use crate::protocol::ids::{MarketId, Ordinal, TokenId};
use crate::state::apply::context::{EventOut, LogAt, PreviousBookLog, TxEntry, TxState};
use crate::state::apply::epilogue::{calls::book_call, epilogue};
use crate::state::apply::flows::{self, Flows};
use crate::state::apply::periphery::{self, Source};
use crate::state::apply::prologue::{self, References};
use crate::state::apply::{batch, crossing, market, ops, pool, settings, take};
use crate::state::deployment::{Accounts, DeploymentState};
use crate::state::error::{ApplyError, InputFault};
use crate::state::hash::StateHashes;
use crate::state::rows::HistoryRows;
use crate::state::types::Account;

/// A take window keeps the takes of the last 24 hours (STATE.md 4.1).
const WINDOW_SECS: u64 = 86_400;

/// A block to apply: its header's number, hash and time, its fetched logs in log index order, and the senders of
/// the transactions its epilogues need (EVENTS.md 7.1).
#[derive(Clone, Copy, Debug)]
pub struct BlockInput<'a> {
    /// The block number.
    pub number: u64,
    /// The block hash.
    pub hash: B256,
    /// The block time, unix seconds.
    pub time: u64,
    /// Its logs, in ascending log index.
    pub logs: &'a [RawLog],
    /// The `from` of each transaction with a router take (EVENTS.md 7.1).
    pub senders: &'a BTreeMap<B256, Address>,
}

/// An ERC-20 Transfer to or from the book that a block's logs carry (EVENTS.md 3.6, 6: fetched by F8 and F9, it changes
/// no state). A follower's caches of a wallet's balance and allowance of the token drop at once on it (BACKEND_API 5.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BookTransfer {
    /// The token, the log's emitter.
    pub token: Address,
    /// The sender.
    pub from: Address,
    /// The recipient.
    pub to: Address,
}

/// What applying a block produced besides the state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockOutput {
    /// The `(address, token id)` pairs whose book balance the block may have changed (EVENTS.md 1.6).
    pub touched: BTreeSet<(Address, TokenId)>,
    /// Its history rows.
    pub rows: HistoryRows,
    /// Each checked account's flows in each token (SYNC.md 5.4): the registered clones' and the router's.
    pub flows: Flows,
    /// The tokens the block registered, by id: their metadata is read for it (SYNC.md 5.3).
    pub registered: Vec<(TokenId, Address)>,
    /// Its logs' Transfers to or from the book, in log order: those that decode (EVENTS.md 3.6), of any token.
    pub transfers: Vec<BookTransfer>,
    /// The state's hashes after the block (STATE.md 9.1).
    pub hashes: StateHashes,
}

/// What a block's logs produced: its touched pairs, its history rows, its checked accounts' flows, its book transfers.
type Applied = (
    BTreeSet<(Address, TokenId)>,
    HistoryRows,
    Flows,
    Vec<BookTransfer>,
);

/// The block being applied, and what it produced so far.
struct Applying<'a> {
    block: &'a BlockInput<'a>,
    references: References,
    touched: BTreeSet<(Address, TokenId)>,
    rows: HistoryRows,
    flows: Flows,
    transfers: Vec<BookTransfer>,
}

impl DeploymentState {
    /// Applies a block. On an error the state is exactly as it was before the block.
    pub fn apply_block(&mut self, block: &BlockInput<'_>) -> Result<BlockOutput, ApplyError> {
        self.check_input(block)?;
        let previous_time = self.book().cursor().time;
        self.begin_block(block.number);
        match self.apply_logs(block, previous_time) {
            Ok((touched, rows, flows, transfers)) => {
                // STATE.md 2: the invariants are checked in debug builds after every block. A release build relies on
                // the states it starts from keeping them: an import refuses one that does not, in every build.
                #[cfg(debug_assertions)]
                if let Some(what) = self.broken_invariant() {
                    self.discard_block();
                    return Err(ApplyError::BrokenInvariant {
                        block: block.number,
                        what,
                    });
                }
                self.end_block(block.number, block.hash, block.time);
                let registered = (self.book().tokens())
                    .filter(|(_, token)| token.registered_block == block.number)
                    .map(|(id, token)| (*id, token.address))
                    .collect();
                Ok(BlockOutput {
                    touched,
                    rows,
                    flows,
                    registered,
                    transfers,
                    hashes: self.hashes(),
                })
            }
            Err(error) => {
                self.discard_block();
                Err(error)
            }
        }
    }

    fn check_input(&self, block: &BlockInput<'_>) -> Result<(), ApplyError> {
        let input = |fault| ApplyError::Input {
            block: block.number,
            fault,
        };
        let cursor = self.book().cursor().block;
        if block.number <= cursor {
            return Err(input(InputFault::NotAfterCursor { cursor }));
        }
        for pair in block.logs.windows(2) {
            if let [before, after] = pair
                && after.log_index <= before.log_index
            {
                return Err(input(InputFault::LogOrder {
                    log_index: after.log_index,
                }));
            }
        }
        Ok(())
    }

    fn apply_logs(
        &mut self,
        block: &BlockInput<'_>,
        previous_time: u64,
    ) -> Result<Applied, ApplyError> {
        let at_log = |log: &RawLog| log_at(block, log);
        // EVENTS.md 8: from the state at the end of the previous block.
        let book = self.config().book;
        let references = prologue::references(self, book, block.logs, at_log)?;
        let start = LogAt {
            ordinal: Ordinal {
                block: block.number,
                log_index: 0,
                sub_index: 0,
            },
            tx: B256::ZERO,
            time: block.time,
        };
        self.in_event(|state| prologue::write_hourly(state, &start, previous_time, block.time))?;
        let mut applying = Applying {
            block,
            references,
            touched: BTreeSet::new(),
            rows: HistoryRows::default(),
            flows: Flows::new(),
            transfers: Vec::new(),
        };
        let mut tx: Option<(TxState, LogAt)> = None;
        for (index, log) in block.logs.iter().enumerate() {
            let at = at_log(log);
            if tx
                .as_ref()
                .is_some_and(|(open, _)| open.hash != log.tx_hash)
                && let Some((done, last)) = tx.take()
            {
                self.end_transaction(&mut applying, done, &last)?;
            }
            if tx.is_none() {
                let logs = transaction_logs(block.logs, index);
                let config = *self.config();
                self.in_event(|state| periphery::register_creations(state, &config, &at, logs))?;
                tx = Some((TxState::new(log.tx_hash), at));
            }
            let Some((open, last)) = tx.as_mut() else {
                continue;
            };
            *last = at;
            self.apply_log(&mut applying, open, &at, log)?;
        }
        if let Some((done, last)) = tx.take() {
            self.end_transaction(&mut applying, done, &last)?;
        }
        self.touch_accounts(block, &applying.touched)?;
        self.trim_windows(block.time);
        flows::of_rows(self, &applying.rows, &mut applying.flows)?;
        Ok((
            applying.touched,
            applying.rows,
            applying.flows,
            applying.transfers,
        ))
    }

    /// One log, by its source (EVENTS.md 2).
    fn apply_log(
        &mut self,
        applying: &mut Applying<'_>,
        tx: &mut TxState,
        at: &LogAt,
        log: &RawLog,
    ) -> Result<(), ApplyError> {
        let config = *self.config();
        let source = periphery::source(self, &config, log).ok_or(ApplyError::Input {
            block: applying.block.number,
            fault: InputFault::UnexpectedEmitter {
                log_index: log.log_index,
                address: log.address,
            },
        })?;
        if source != Source::Book {
            let out = self.in_event(|state| {
                let mut out = EventOut::default();
                periphery::apply(state, at, tx, &mut out, (source, log))?;
                Ok::<_, ApplyError>(out)
            })?;
            tx.rows.extend(out.rows);
            applying.transfers.extend(out.transfers);
            return Ok(());
        }
        let event = decode_book(log).map_err(|source| ApplyError::BookDecode {
            at: at.log_ref(),
            source: Box::new(source),
        })?;
        let references = &applying.references;
        let out = self.in_event(|state| {
            let mut out = EventOut::default();
            dispatch(state, at, tx, &mut out, &event, references)?;
            for (market, pending) in &out.markets {
                crossing::settle_market(state, at, *market, pending)?;
            }
            Ok::<_, ApplyError>(out)
        })?;
        tx.entries.push(TxEntry::Book(book_call(self, at, &event)?));
        tx.previous = Some(PreviousBookLog {
            log_index: log.log_index,
            claimed: if let BookEvent::Claimed(claimed) = &event {
                Some((
                    claimed.word.market_id,
                    claimed.word.version,
                    claimed.word.pos,
                ))
            } else {
                None
            },
        });
        flows::merge(&mut applying.flows, out.flows);
        applying.touched.extend(out.touched);
        tx.rows.extend(out.rows);
        for (key, maker, incarnation) in out.placed {
            tx.unbound.insert(key, (maker, incarnation));
        }
        tx.logged.extend(out.logged);
        tx.cancelled.extend(out.cancelled);
        tx.ended.extend(out.ended);
        tx.homes.extend(out.homes);
        Ok(())
    }

    /// The transaction's epilogue (EVENTS.md 7), its rows then the block's.
    fn end_transaction(
        &mut self,
        applying: &mut Applying<'_>,
        mut tx: TxState,
        last: &LogAt,
    ) -> Result<(), ApplyError> {
        let config = *self.config();
        let senders = applying.block.senders;
        self.in_event(|state| epilogue(state, &config, senders, &mut tx, last))?;
        applying.rows.extend(tx.rows);
        Ok(())
    }

    /// Sets each touched pair's `touched_block` (EVENTS.md 1.6), keeping its balance read.
    fn touch_accounts(
        &mut self,
        block: &BlockInput<'_>,
        touched: &BTreeSet<(Address, TokenId)>,
    ) -> Result<(), ApplyError> {
        for key in touched {
            let previous = self.account(*key).copied();
            let account = Account {
                balance: previous.and_then(|account| account.balance),
                read_block: previous.and_then(|account| account.read_block),
                touched_block: block.number,
            };
            self.set::<Accounts>(*key, Some(account))
                .map_err(|source| ApplyError::BlockInvariant {
                    block: block.number,
                    source,
                })?;
        }
        Ok(())
    }

    /// Drops every window's takes at or before `block_time − 86,400` (STATE.md 4.1).
    fn trim_windows(&mut self, block_time: u64) {
        let Some(until) = block_time.checked_sub(WINDOW_SECS) else {
            return;
        };
        let markets: Vec<MarketId> = self.book().window_markets().collect();
        for market in markets {
            self.drop_takes(market, until);
        }
    }
}

/// Where a log of the block sits.
fn log_at(block: &BlockInput<'_>, log: &RawLog) -> LogAt {
    LogAt {
        ordinal: Ordinal {
            block: block.number,
            log_index: log.log_index,
            sub_index: 0,
        },
        tx: log.tx_hash,
        time: block.time,
    }
}

/// The logs of the transaction whose first log is `logs[first]` (EVENTS.md 1.3: its logs are consecutive).
fn transaction_logs(logs: &[RawLog], first: usize) -> &[RawLog] {
    let Some(rest) = logs.get(first..) else {
        return &[];
    };
    let tx = rest.first().map(|log| log.tx_hash);
    let len = rest
        .iter()
        .take_while(|log| Some(log.tx_hash) == tx)
        .count();
    rest.get(..len).unwrap_or(rest)
}

/// Applies one book event by its handler (EVENTS.md 4).
fn dispatch(
    state: &mut DeploymentState,
    at: &LogAt,
    tx: &mut TxState,
    out: &mut EventOut,
    event: &BookEvent,
    references: &References,
) -> Result<(), ApplyError> {
    let previous = tx.previous;
    match event {
        BookEvent::Placed(placed) => {
            let svt = references.get(&(at.ordinal.log_index, 0)).cloned();
            pool::placed(state, at, out, placed, svt)
        }
        BookEvent::Claimed(claimed) => pool::claimed(state, at, out, claimed),
        BookEvent::Cancelled(cancelled) => pool::cancelled(state, at, out, cancelled, previous),
        BookEvent::Modified(modified) => pool::modified(state, at, out, modified, previous),
        BookEvent::Ops(event) => ops::ops(state, at, out, event, references),
        BookEvent::Take(event) => take::take(state, at, out, event),
        BookEvent::BatchUpdated(event) => batch::batch_updated(state, at, out, event),
        BookEvent::MarketListed(event) => market::market_listed(state, at, tx, event),
        BookEvent::ProprietaryMarketListed(event) => {
            market::proprietary_listed(state, at, tx, event)
        }
        BookEvent::ProprietaryListerSet(_) => Ok(()),
        BookEvent::MarketConfigSet(event) => market::market_config_set(state, at, event),
        BookEvent::PoolWarmed(event) => market::pool_warmed(state, at, event),
        BookEvent::Deposit(event) => {
            settings::touch_balance(state, out, event.user, event.token);
            Ok(())
        }
        BookEvent::Withdraw(event) => {
            settings::touch_balance(state, out, event.user, event.token);
            flows::withdrawn(state, out, event);
            Ok(())
        }
        BookEvent::Flash(event) => {
            settings::touch_balance(state, out, event.borrower, event.token);
            flows::flashed(state, out, event);
            Ok(())
        }
        BookEvent::FeesCollected(event) => settings::fees_collected(state, at, event.token),
        BookEvent::FeeRecipientSet(_)
        | BookEvent::ListingFeeSet(_)
        | BookEvent::GlobalFeeFloorSet(_)
        | BookEvent::PairFeeFloorSet(..)
        | BookEvent::PairFeeFloorLifted(_)
        | BookEvent::GlobalMakerShareSet(_)
        | BookEvent::PairMakerShareSet(..)
        | BookEvent::PairMakerShareLifted(_)
        | BookEvent::OwnerProposed(_)
        | BookEvent::OwnerSet(_) => settings::settings_event(state, at, event).map(|_| ()),
    }
}
