//! The SDK's errors (CONTRIBUTING.md R16, R17): each names what failed and with what, so a caller can tell a refusal
//! (TRANSACTIONS 5) from a fault of a source (IS API 1.4, 1.5; BACKEND_API 1.5), the node or the signer.

use alloy_primitives::Address;
use olobook_core::protocol::verify::Refusal;
use olobook_core::state::{AmendError, ApplyError, SnapshotError, UndoError};
use std::time::Duration;

use crate::wire::WireError;

/// What following an indexing service can fail with.
#[derive(Debug, thiserror::Error)]
pub enum IndexerError {
    /// The transport: a connection, a timeout, a frame.
    #[error("transport: {0}")]
    Http(String),
    /// An API error (IS API 1.5).
    #[error("{status} {code}: {message}")]
    Api {
        /// The HTTP status.
        status: u16,
        /// The error's code.
        code: String,
        /// Its message.
        message: String,
    },
    /// An answer that is not a success and carries no API error (IS API 1.5): a proxy's or a firewall's page, say.
    #[error("{status}: {body}")]
    Status {
        /// The HTTP status.
        status: u16,
        /// The start of the body (`http::SNIPPET` bytes at most).
        body: String,
    },
    /// A successful answer whose body is not JSON.
    #[error("json: {0}")]
    Json(String),
    /// A field that is not what the API says.
    #[error(transparent)]
    Wire(#[from] WireError),
    /// A service this SDK does not follow: another protocol or reducer version, snapshot format.
    #[error("protocol: {0}")]
    Protocol(&'static str),
    /// The service did not answer in time (`indexer::Timeouts`): a fault of the source, told apart from the rest for
    /// a caller's readiness (BACKEND_API 1.7: a service not heard from is `indexer_unreachable`).
    #[error("{what:?} timed out after {after:?}")]
    Timeout {
        /// What did not answer.
        what: TimedOut,
        /// The limit it had.
        after: Duration,
    },
    /// `/v1/info` lists no deployment of this book on this chain (IS API 1.7, 2.1).
    #[error("no deployment of book {book:#x} on chain {chain_id}")]
    NoDeployment {
        /// The chain asked for.
        chain_id: u64,
        /// The book asked for.
        book: Address,
    },
    /// A snapshot the core refuses.
    #[error("snapshot: {0}")]
    Snapshot(#[from] SnapshotError),
    /// A snapshot that does not decompress.
    #[error("decompress: {0}")]
    Decompress(String),
    /// A block the core refuses.
    #[error("apply: {0}")]
    Apply(#[from] ApplyError),
    /// A rollback or finalization the journal refuses.
    #[error("journal: {0}")]
    Undo(#[from] UndoError),
    /// A token's metadata the state refuses.
    #[error("token metadata: {0}")]
    Amend(#[from] AmendError),
    /// The state's hash after a block is not the service's (STATE.md 9.1).
    #[error("block {block}: the state's hash is not the service's")]
    HashMismatch {
        /// The block.
        block: u64,
    },
    /// The service cannot continue from the client's block: load the snapshot again (IS API 4.2, 4.3).
    #[error("reload the snapshot")]
    ReloadSnapshot,
    /// The source was shut down.
    #[error("closed")]
    Closed,
}

/// What did not answer in time: of an indexing service any of these, of a backend or a node a connect or a request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimedOut {
    /// An HTTP connect.
    Connect,
    /// An HTTP request, from its connect to the end of its body.
    Request,
    /// The stream's connect and WebSocket handshake.
    Handshake,
    /// The stream, silent: no message, the heartbeat included (IS API 4.3).
    Idle,
}

/// What a backend call can fail with.
#[derive(Debug, thiserror::Error)]
pub enum BackendError {
    /// The transport.
    #[error("transport: {0}")]
    Http(String),
    /// An API error (BACKEND_API 1.5).
    #[error("{status} {code}: {message}")]
    Api {
        /// The HTTP status.
        status: u16,
        /// The error's code (Binance's form, a negative number).
        code: i64,
        /// Its message.
        message: String,
        /// Its `details`, the object its row of 1.5 names fields in (`param`, `constraint`, `syncedBlock`, `reason`);
        /// none where the body's is null.
        details: Option<serde_json::Value>,
    },
    /// An answer that is not a success and carries no API error (BACKEND_API 1.5): a proxy's or a firewall's page,
    /// say.
    #[error("{status}: {body}")]
    Status {
        /// The HTTP status.
        status: u16,
        /// The start of the body (`http::SNIPPET` bytes at most).
        body: String,
    },
    /// A successful answer whose body is not JSON, or a request body that does not serialize.
    #[error("json: {0}")]
    Json(String),
    /// A field that is not what the API says.
    #[error(transparent)]
    Wire(#[from] WireError),
    /// The backend did not answer in time (`backend::Timeouts`), told apart from the rest of the transport.
    #[error("{what:?} timed out after {after:?}")]
    Timeout {
        /// What did not answer: [`TimedOut::Connect`] or [`TimedOut::Request`].
        what: TimedOut,
        /// The limit it had.
        after: Duration,
    },
}

/// What talking to a node can fail with.
#[derive(Debug, thiserror::Error)]
pub enum RpcError {
    /// The transport.
    #[error("transport: {0}")]
    Http(String),
    /// A JSON-RPC error.
    #[error("rpc {code}: {message}")]
    Rpc {
        /// The error's code.
        code: i64,
        /// Its message.
        message: String,
        /// The revert data, when the node gives it.
        data: Option<Vec<u8>>,
    },
    /// A result that is not what the method returns.
    #[error("result: {0}")]
    Result(String),
    /// The node did not answer in time (`rpc::Timeouts`), told apart from the rest of the transport.
    #[error("{what:?} timed out after {after:?}")]
    Timeout {
        /// What did not answer: [`TimedOut::Connect`] or [`TimedOut::Request`].
        what: TimedOut,
        /// The limit it had.
        after: Duration,
    },
}

/// What signing can fail with (TRANSACTIONS 5, "Release": only a definite refusal returns a confirmation).
#[derive(Debug, thiserror::Error)]
pub enum SignError {
    /// The user refused the request (EIP-1193 4001).
    #[error("rejected by the user")]
    Rejected,
    /// The wallet refused it before signing.
    #[error("refused before signing: {0}")]
    RefusedBeforeSigning(String),
    /// Anything else: the wallet may have signed.
    #[error("unknown outcome: {0}")]
    Unknown(String),
}

impl SignError {
    /// A definite refusal: the wallet did not sign, so what was taken for the request is given back (TRANSACTIONS 5,
    /// "Release").
    pub(crate) fn is_refusal(&self) -> bool {
        match self {
            Self::Rejected | Self::RefusedBeforeSigning(_) => true,
            Self::Unknown(_) => false,
        }
    }
}

impl From<olobook_core::engine::build::BuildError> for SdkError {
    fn from(error: olobook_core::engine::build::BuildError) -> Self {
        match error {
            olobook_core::engine::build::BuildError::Preview { missing } => Self::Preview {
                missing: missing.into_iter().map(String::from).collect(),
            },
            other => Self::Build(other),
        }
    }
}

/// What sending a transaction through the SDK can fail with. New errors may come in a minor version: a caller's match
/// keeps an arm for others.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SdkError {
    /// The checks before signing refused it (TRANSACTIONS 5).
    #[error("refused: {0}")]
    Refused(#[from] Refusal),
    /// The confirmation was reserved or spent by another main (TRANSACTIONS 5).
    #[error("the confirmation is {0}")]
    Confirmation(&'static str),
    /// A fact the checks need could not be read (TRANSACTIONS 5: no signature without it).
    #[error("missing fact: {0}")]
    MissingFact(&'static str),
    /// The simulation reverted.
    #[error("simulation reverted")]
    Simulation(Option<Vec<u8>>),
    /// A signed transaction the node did not take: kept as pending all the same, since it may have reached the
    /// network (BACKEND_API 4.1).
    #[error("signed but not sent ({hash}): {error}")]
    Unsent {
        /// The signed transaction's hash.
        hash: alloy_primitives::B256,
        /// The node's answer.
        error: RpcError,
    },
    /// The node.
    #[error(transparent)]
    Rpc(#[from] RpcError),
    /// The signer.
    #[error(transparent)]
    Sign(#[from] SignError),
    /// The backend.
    #[error(transparent)]
    Backend(#[from] BackendError),
    /// The indexing service.
    #[error(transparent)]
    Indexer(#[from] IndexerError),
    /// The engine.
    #[error(transparent)]
    Engine(#[from] olobook_core::engine::EngineError),
    /// The build rules, but for a preview.
    #[error(transparent)]
    Build(olobook_core::engine::build::BuildError),
    /// A build without a bound its request requires, so without transactions (TRANSACTIONS 1; BACKEND_API 3.6,
    /// `missing`): every bound it lacks, in TRANSACTIONS 1's order, or a ladder's `mask`. Built again with them
    /// confirmed, it is a build. A thick build's and a thin one's alike.
    #[error("a preview: {missing:?} not confirmed")]
    Preview {
        /// The bounds missing.
        missing: Vec<String>,
    },
    /// A build asked of a view at or above `min_block` from a view below it: the backend's `409 not_synced`
    /// (BACKEND_API 1.4, 1.5: `-1007`, `details.syncedBlock`), or a thick client's followed state. Build again once the
    /// view has reached it (`IndexerSource::wait_for_block` in thick mode).
    #[error("the view is at block {view}, below {min_block}")]
    NotSynced {
        /// The view's block.
        view: u64,
        /// The block asked for.
        min_block: u64,
    },
    /// A thin quote asked to leave out these makers, which the backend's quote cannot: it leaves out the request's
    /// maker alone, by `from` and `via` (BACKEND_API 3.4).
    #[error("a thin quote leaves out only the request's maker, not {0:?}")]
    UnsentExclude(std::collections::BTreeSet<Address>),
}

#[cfg(test)]
mod tests;
