//! The state layer's errors (EVENTS.md 1.5; STATE.md 6, 8.1). A book log that does not decode or breaks a check of
//! EVENTS.md 4 stops the block (the caller pauses the chain); every error names the log it came from.

use alloy_primitives::{Address, B256};
use core::fmt;

use crate::protocol::error::{ArithmeticError, DecodeError, UnitsError};
use crate::protocol::ids::{Ordinal, TokenId};
pub use crate::state::check::Check;

/// The log, and the part of it, an error came from (EVENTS.md 1.2, 1.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LogRef {
    /// Its block, log index and part.
    pub ordinal: Ordinal,
    /// Its transaction.
    pub tx: B256,
}

impl fmt::Display for LogRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (tx {})", self.ordinal, self.tx)
    }
}

/// Why a block could not be applied. The state is as it was before the block (STATE.md 6).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ApplyError {
    /// A book log that does not decode (EVENTS.md 1.5).
    #[error("book log {at}: {source}")]
    BookDecode {
        /// The log.
        at: LogRef,
        /// The decode error (boxed: it is far larger than any other error's fields).
        source: Box<DecodeError>,
    },
    /// A book log that breaks a consistency check (EVENTS.md 1.5, 4).
    #[error("book log {at} is inconsistent: {check}")]
    Inconsistent {
        /// The log.
        at: LogRef,
        /// The check it failed (boxed: its amounts make it far larger than any other error's fields).
        check: Box<Check>,
    },
    /// A book log that takes an amount the book holds too past 256 bits (EVENTS.md 1.5).
    #[error("book log {at}: {source}")]
    Arithmetic {
        /// The log.
        at: LogRef,
        /// The arithmetic error.
        source: ArithmeticError,
    },
    /// A log that would leave a record no order can hold (OLO_INDEXING 1.2): every check of its section passed, so
    /// this is a defect of the reducer, never a rounding.
    #[error("book log {at} would leave a record the state cannot hold: {source}")]
    Invariant {
        /// The log.
        at: LogRef,
        /// What the record breaks.
        source: UnitsError,
    },
    /// A state that breaks an invariant of STATE.md 2 (a record's sums, a slot's words): a defect of the reducer or
    /// of the state loaded, never of the log.
    #[error("book log {at}: the state breaks an invariant: {what}")]
    State {
        /// The log.
        at: LogRef,
        /// What is broken.
        what: &'static str,
    },
    /// A block-level write (an account, a window) that leaves a value the state cannot hold: a defect of the
    /// reducer.
    #[error("block {block} would leave a value the state cannot hold: {source}")]
    BlockInvariant {
        /// The block.
        block: u64,
        /// What the value breaks.
        source: UnitsError,
    },
    /// In a debug build, a block after which the state breaks an invariant of STATE.md 2: a defect of the reducer or
    /// of the state loaded. The block is undone.
    #[error("block {block} would break an invariant: {what}")]
    BrokenInvariant {
        /// The block.
        block: u64,
        /// The invariant.
        what: &'static str,
    },
    /// The block given is not one the state can apply.
    #[error("block {block}: {fault}")]
    Input {
        /// The block.
        block: u64,
        /// What is wrong with it.
        fault: InputFault,
    },
}

/// A block input the state cannot apply: the caller's fault, not the chain's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum InputFault {
    /// The block is not above the state's cursor.
    #[error("not above the cursor block {cursor}")]
    NotAfterCursor {
        /// The cursor's block.
        cursor: u64,
    },
    /// The logs are not in strictly ascending log index order (EVENTS.md 1.2).
    #[error("log index {log_index} out of order")]
    LogOrder {
        /// The log out of order.
        log_index: u32,
    },
    /// A router take whose transaction's sender the input does not give (EVENTS.md 7.1).
    #[error("no sender for transaction {tx}")]
    MissingSender {
        /// The transaction.
        tx: B256,
    },
    /// A log of an emitter that is no source of the deployment (EVENTS.md 2).
    #[error("log {log_index} from {address}, no source of the deployment")]
    UnexpectedEmitter {
        /// The log.
        log_index: u32,
        /// Its emitter.
        address: Address,
    },
}

/// Why a rollback, a finalization, a read of the rows written or a block's undo record was refused. The state is
/// unchanged.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum UndoError {
    /// The journal holds no record of a block the rollback would undo.
    #[error("block {block} has no undo record")]
    NotInJournal {
        /// The block.
        block: u64,
    },
    /// A rollback below the finalized block (STATE.md 6.1, SYNC.md 4.3).
    #[error("block {block} is below the finalized block {finalized}")]
    BelowFinalized {
        /// The rollback's target.
        block: u64,
        /// The finalized block.
        finalized: u64,
    },
    /// Rows asked for blocks whose writes are no longer held: finalized, or loaded from their undo records.
    #[error("the rows written up to block {through} are no longer held")]
    WritesDropped {
        /// The last block whose writes are not held.
        through: u64,
    },
    /// A block's undo record the state cannot make: a warm range list shorter than the length the journal holds of it
    /// (STATE.md 6.2), which breaks an invariant: a defect of the reducer. No record is given.
    #[error("block {block}'s undo record breaks an invariant: {what}")]
    BrokenInvariant {
        /// The block.
        block: u64,
        /// The invariant.
        what: &'static str,
    },
    /// A finalized block above the cursor.
    #[error("block {block} is above the cursor block {cursor}")]
    FinalizeAhead {
        /// The block given as finalized.
        block: u64,
        /// The cursor's block.
        cursor: u64,
    },
}

/// Why the writer's change to a block it has applied was refused (SYNC.md 5.1, 5.3). The state is unchanged.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum AmendError {
    /// A block is being applied.
    #[error("a block is being applied")]
    Applying,
    /// The journal holds no record of the block.
    #[error("block {block} has no undo record")]
    NotInJournal {
        /// The block.
        block: u64,
    },
    /// A balance read of a pair no block touched (SYNC.md 5.1, step 2).
    #[error("no account ({owner}, {token_id})")]
    NoAccount {
        /// The account.
        owner: Address,
        /// The token.
        token_id: TokenId,
    },
    /// Metadata of a token no listing registered.
    #[error("token {token_id} is not registered")]
    NoToken {
        /// The token.
        token_id: TokenId,
    },
    /// Metadata as a change of a block before the one that registered the token.
    #[error("token {token_id} was registered in block {registered}, after block {block}")]
    BeforeRegistration {
        /// The token.
        token_id: TokenId,
        /// The block the change was for.
        block: u64,
        /// The block that registered the token.
        registered: u64,
    },
    /// Metadata as a change of a block committed already: its rows and its undo record are written, and the state does
    /// not hold them.
    #[error(
        "block {block} is committed: the state holds the rows of the blocks after {through} only"
    )]
    Committed {
        /// The block the change was for.
        block: u64,
        /// The last block whose rows the state does not hold.
        through: u64,
    },
    /// Metadata as a change of a block after which another block changed the token.
    #[error("token {token_id} was changed in block {later}, after block {block}")]
    ChangedLater {
        /// The token.
        token_id: TokenId,
        /// The block the change was for.
        block: u64,
        /// The later block that changed it.
        later: u64,
    },
    /// A value the state cannot hold.
    #[error("{0}")]
    Units(#[from] UnitsError),
}

/// Why a snapshot file was not exported or imported (STATE.md 8.3, 8.4). Nothing changes.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SnapshotError {
    /// Its first bytes are not `OLOS`.
    #[error("not a snapshot file")]
    Magic,
    /// A format this build does not read.
    #[error("snapshot format {found} is not this build's")]
    Format {
        /// The file's.
        found: u16,
    },
    /// Another reducer version's state.
    #[error("reducer version {found} is not this build's")]
    Reducer {
        /// The file's.
        found: u32,
    },
    /// Another chain's.
    #[error("chain id {found} is not the deployment's")]
    ChainId {
        /// The file's.
        found: u64,
    },
    /// Another book's.
    #[error("book {found} is not the deployment's")]
    Book {
        /// The file's.
        found: Address,
    },
    /// A header whose block, hash or time is not the cursor's.
    #[error("the header's block is not the cursor's")]
    Header,
    /// Bytes that are no snapshot's (STATE.md 8.1).
    #[error("{0}")]
    Encoding(#[from] CanonicalError),
    /// A record the state cannot hold.
    #[error("{0}")]
    Units(#[from] UnitsError),
    /// A state without its book's settings.
    #[error("the state has no book settings")]
    NoSettings,
    /// Bytes whose state breaks an invariant of STATE.md 2: no state (8.3, step 4).
    #[error("the snapshot's state breaks an invariant: {what}")]
    Invariant {
        /// The invariant.
        what: &'static str,
    },
}

/// Bytes that are not the canonical encoding of a value (STATE.md 8.1). `at` is the offset where reading failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CanonicalError {
    /// The bytes end inside a value.
    #[error("bytes end at {at} inside a value")]
    UnexpectedEnd {
        /// The offset.
        at: usize,
    },
    /// Bytes are left after the value.
    #[error("trailing bytes from {at}")]
    TrailingBytes {
        /// The offset.
        at: usize,
    },
    /// A `bool` other than 0 or 1.
    #[error("bool byte {byte} at {at}")]
    BadBool {
        /// The offset.
        at: usize,
        /// The byte.
        byte: u8,
    },
    /// An `Option` tag other than 0 or 1.
    #[error("option tag {tag} at {at}")]
    BadOptionTag {
        /// The offset.
        at: usize,
        /// The tag.
        tag: u8,
    },
    /// An enum code that names nothing.
    #[error("{name} code {code} at {at} names nothing")]
    BadEnumCode {
        /// The offset.
        at: usize,
        /// The enum.
        name: &'static str,
        /// The code.
        code: u8,
    },
    /// A `BigUint` with a leading zero byte.
    #[error("BigUint with a leading zero byte at {at}")]
    NonMinimalBigUint {
        /// The offset.
        at: usize,
    },
    /// A length that does not fit this platform's memory.
    #[error("length at {at} does not fit in memory")]
    LengthTooLarge {
        /// The offset.
        at: usize,
    },
    /// A `String` that is not UTF-8.
    #[error("string at {at} is not UTF-8")]
    InvalidUtf8 {
        /// The offset.
        at: usize,
    },
    /// Map keys, or a list's keys, that do not strictly ascend.
    #[error("key at {at} does not ascend")]
    KeysNotAscending {
        /// The offset.
        at: usize,
    },
    /// An array whose count is not its length.
    #[error("array at {at} has {found} elements, not {expected}")]
    ArrayLength {
        /// The offset.
        at: usize,
        /// Its length.
        expected: usize,
        /// The count read.
        found: usize,
    },
    /// A value the encoding cannot stand for (a fee pot of 0, a pair default with neither part set, a pending owner
    /// of the zero address: STATE.md 8.1).
    #[error("value at {at} stands for nothing: {what}")]
    NotCanonical {
        /// The offset.
        at: usize,
        /// What it is.
        what: &'static str,
    },
}
