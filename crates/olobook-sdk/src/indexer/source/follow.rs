//! The follower of `IndexerSource` (IS API 4.2, 4.3; SYNC.md 1, 5.3, 6.4, 7.5, 7.6; STATE.md 6, 9.1; BACKEND_API 1.4): the
//! task that keeps the followed state on the stream, and what each failure it can meet leads to. No block is asked for
//! again without end because its message fails: what comes again on every resume is ended by a snapshot, which is past
//! it. A stream refused, or closed with a code that is no failure of a message (any but 1009 and 4410), says nothing of
//! a block: it is asked for again, with the waits below, for as long as that goes on, the status `Following`.
//!
//! **Resumes** after the last applied block (IS API 4.3), nothing of the state in doubt:
//! - a close 1012, at once, unless that connection began less than `reconnect` before: the process stops after it
//!   published every committed block, and the instance's other processes serve the same API (SYNC.md 1, 7.6);
//! - a close 1013, with a code not named here, or with none, after `reconnect`;
//! - a stream that does not open (refused, answered with another status, its handshake not in time), after `reconnect`;
//! - an open stream that broke, after `reconnect`, the first time after a block: it ended without a close, in the middle
//!   of a message or not, was silent past `timeouts.idle`, a few of its heartbeat intervals, or was closed with 1009,
//!   message too big, which a party between the two with a limit of its own sends for the same block each time.
//!
//! **Loads the snapshot again** ([`ReloadReason`]), since a resume would meet the same again or the state is not the
//! service's any more:
//! - a close 4410, or a generation that changes;
//! - a rollback the state cannot make: below its snapshot, or to a block whose hash is another one;
//! - a block whose hash is not the state's after it, a block, a token or a finalized block the state refuses, a token
//!   whose address is not the state's for its id, and a message that is not what the API says; the block is undone
//!   first;
//! - a message past the stream's limit of 128 MiB, at the first;
//! - an open stream that broke for the second time in a row after the same block. Other closes and streams that did not
//!   open between the two change nothing, so a service that restarts causes no reload.
//!
//! A reload that fails, by whatever error, a snapshot or a page that cannot be read or applied among them, stays
//! `Reloading` and is tried again after a wait that doubles from `reconnect` up to 30 s, from a new snapshot each time;
//! the old state follows nothing meanwhile: it stays at the last block that passed its check. A reload asked for less
//! than 30 s after the one before was swapped in waits as if that one had failed, so a snapshot that does not end what
//! asked for it is not loaded in a tight loop. A `reconnect` below 10 ms, zero too, is taken as 10 ms, so that none of
//! these waits is zero.
//!
//! **Ends** when the source is shut down or dropped, in the middle of a wait too, but not of a handshake or a reload,
//! which ends first.
//!
//! **Gives up**, the task ending, only when the state's lock is lost to a panic: every read fails then too
//! (`IndexerError::Closed`). [`IndexerSource::connect`](super::IndexerSource::connect) gives up on any error but those
//! that ask for the snapshot, which it loads once more, and tells its caller.

use alloy_primitives::B256;
use std::sync::atomic::Ordering;
use std::sync::{Arc, PoisonError};
use std::time::Duration;
use tokio::sync::watch;
use tokio::time::Instant;

use super::{Followed, Heard, Shared, SourceEvent, SourceStatus, apply, caught_up, load};
use crate::error::{IndexerError, TimedOut};
use crate::indexer::client::Timeouts;
use crate::indexer::stream::{self, Frame, MESSAGE_TOO_BIG, RELOAD_SNAPSHOT, SERVICE_RESTART};
use crate::indexer::types::StreamMessage;

/// Why the snapshot is loaded again (`SourceEvent::Reloading`): what the source met that a resume of the stream after
/// its last applied block would not end. Its text says it for a log.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ReloadReason {
    /// The service asked for it: it cannot continue from the state's block, or serves another generation (IS API 4.2's
    /// `410 reload_snapshot`, 4.3's close 4410).
    #[error("the service asked for it")]
    Asked,
    /// A `rollback` the state cannot make (IS API 4.3): below its snapshot, or to a block whose hash is another one.
    #[error("a rollback to block {to_block}, which the state cannot go back to")]
    Rollback {
        /// The block the service rolled back to.
        to_block: u64,
    },
    /// The state's hash after a block is not the service's (STATE.md 9.1).
    #[error("block {block}: the state's hash is not the service's")]
    HashMismatch {
        /// The block.
        block: u64,
    },
    /// A message the state refuses: a block, a token's metadata or a finalized block that cannot be applied, or a token
    /// whose address is not the one the state holds for its id.
    #[error("a message that cannot be applied: {problem}")]
    Refused {
        /// What refused it.
        problem: String,
    },
    /// A message that is not what the API says (IS API 4.2, 4.3).
    #[error("a message that cannot be read: {problem}")]
    Unreadable {
        /// What is wrong with it.
        problem: String,
    },
    /// A message of the stream larger than a client takes (IS API 4.3).
    #[error("a message of {size} bytes, past the limit of {limit}")]
    TooBig {
        /// Its size, in bytes.
        size: usize,
        /// The limit: 128 MiB.
        limit: usize,
    },
    /// The open stream broke twice in a row after the same block: it ended without a close, was silent too long, or was
    /// closed with 1009, message too big.
    #[error("the stream broke twice after the same block: {problem}")]
    Broken {
        /// How, the second time.
        problem: String,
    },
}

impl ReloadReason {
    /// Why `error`, met in reading or applying what the service sent, asks for the snapshot; none for an error that
    /// says nothing of the state or of what was sent for it.
    pub(super) fn of(error: &IndexerError) -> Option<Self> {
        match error {
            IndexerError::ReloadSnapshot => Some(Self::Asked),
            IndexerError::HashMismatch { block } => Some(Self::HashMismatch { block: *block }),
            IndexerError::Apply(_)
            | IndexerError::Undo(_)
            | IndexerError::Amend(_)
            | IndexerError::TokenAddress { .. } => Some(Self::Refused {
                problem: error.to_string(),
            }),
            IndexerError::Json(_) | IndexerError::Wire(_) => Some(Self::Unreadable {
                problem: error.to_string(),
            }),
            // The service was not reached, not in time, or is not one this SDK follows; its snapshot itself is refused;
            // or the source is gone.
            IndexerError::Http(_)
            | IndexerError::Api { .. }
            | IndexerError::Status { .. }
            | IndexerError::Timeout { .. }
            | IndexerError::Protocol(_)
            | IndexerError::NoDeployment { .. }
            | IndexerError::Snapshot(_)
            | IndexerError::Decompress(_)
            | IndexerError::Closed => None,
        }
    }
}

/// The least `IndexerOptions::reconnect` is taken as, so that no wait made from it is zero. No document sets one: this
/// is a round trip to a service nearby, short enough for a caller who means "at once".
const RECONNECT_FLOOR: Duration = Duration::from_millis(10);

/// The longest wait between two tries of a reload.
const RELOAD_BACKOFF_CAP: Duration = Duration::from_secs(30);

/// The wait after `failed + 1` reloads failed in a row: `reconnect × 2^failed`, at most 30 s. The documents set no
/// wait between tries; this one doubles so that a service that is down is not asked for its snapshot every second, and
/// stops at 30 s, a few tries within the 120 s reload grace the default timeouts take (BACKEND_API 1.7).
pub(super) fn reload_backoff(reconnect: Duration, failed: u32) -> Duration {
    reconnect
        .saturating_mul(2u32.saturating_pow(failed))
        .min(RELOAD_BACKOFF_CAP)
}

/// How a connection of the stream ended.
enum Ended {
    /// The snapshot must be loaded again.
    Reload(ReloadReason),
    /// Close 1012: the process stops, the instance's others serve the same blocks (SYNC.md 1, 7.6).
    Restart,
    /// It broke while open, the last applied block then `at`.
    Broken { at: (u64, B256), problem: String },
    /// Any other end, or a stop.
    Resume,
    /// The state's lock is lost to a panic.
    Lost,
}

impl From<IndexerError> for Ended {
    /// What a message that fails leads to: a reload. The one error of a message that asks for none is the lost lock's.
    fn from(error: IndexerError) -> Self {
        ReloadReason::of(&error).map_or(Self::Lost, Self::Reload)
    }
}

/// A rollback to `to_block`; whether the state is there now, its hash `to_hash`.
fn rolled_back(f: &mut Followed, to_block: u64, to_hash: B256) -> bool {
    to_block >= f.snapshot_block
        && f.state.rollback_to(to_block).is_ok()
        && f.state.book().cursor().hash == to_hash
}

/// What the follower remembers from one connection, or try of a reload, to the next.
#[derive(Default)]
struct Tries {
    /// Reloads that failed, or did not last, in a row.
    failed: u32,
    /// When the last reload was swapped in.
    swapped: Option<Instant>,
    /// The last applied block of the last open stream that broke, none after a reload.
    broken: Option<(u64, B256)>,
}

impl Tries {
    /// The wait before the next try of a reload, one more failed.
    fn again(&mut self, reconnect: Duration) -> Duration {
        let wait = reload_backoff(reconnect, self.failed);
        self.failed = self.failed.saturating_add(1);
        wait
    }

    /// The wait before the first try of a reload that begins: none, unless the one before was swapped in less than the
    /// longest wait ago.
    fn first(&mut self, reconnect: Duration) -> Duration {
        if (self.swapped).is_some_and(|at| at.elapsed() < RELOAD_BACKOFF_CAP) {
            return self.again(reconnect);
        }
        self.failed = 0;
        Duration::ZERO
    }

    /// A reload was swapped in: the stream is followed again without a wait.
    fn swapped_in(&mut self) -> Duration {
        self.swapped = Some(Instant::now());
        self.broken = None;
        Duration::ZERO
    }

    /// Whether the open stream broke after `at` for the second time in a row.
    fn broken_again(&mut self, at: (u64, B256)) -> bool {
        self.broken.replace(at) == Some(at)
    }
}

impl Shared {
    /// Begins a reload: the status says so from now on, across failed tries, and subscribers are told why.
    fn begin_reload(&self, reason: ReloadReason) -> Result<(), IndexerError> {
        let (block, _, generation) = self.resume()?;
        self.set_status(SourceStatus::Reloading {
            since: std::time::Instant::now(),
        });
        self.send(SourceEvent::Reloading {
            generation,
            block,
            reason,
        });
        Ok(())
    }

    /// Loads the snapshot again aside, catches it up there, and swaps it in in one step (BACKEND_API 1.4): the old state
    /// is read meanwhile.
    async fn reload(&self) -> Result<(), IndexerError> {
        let fresh = load(&self.client, self.config, self.options.check).await?;
        let lag = self.options.swap_lag;
        let fresh = caught_up(&self.client, &self.options, &self.head, lag, fresh).await?;
        let (generation, block) = (fresh.generation, fresh.state.book().cursor().block);
        self.with(|f| {
            *f = fresh;
            Ok(())
        })?;
        self.set_status(SourceStatus::Following);
        self.reloads.fetch_add(1, Ordering::Relaxed);
        self.send(SourceEvent::Reloaded { generation, block });
        Ok(())
    }

    /// One stream message.
    fn on_message(&self, message: StreamMessage) -> Result<(), Ended> {
        match message {
            StreamMessage::Hello { generation } => {
                let (_, _, followed) = self.resume()?;
                if followed != generation {
                    return Err(Ended::Reload(ReloadReason::Asked));
                }
            }
            StreamMessage::Block(block) => {
                self.head.hear(Heard::AtLeast(block.number));
                let output = self.with(|f| apply(f, &block, self.options.check))?;
                self.send(SourceEvent::Block {
                    number: block.number,
                    hash: block.hash,
                    output: Arc::new(output),
                });
            }
            StreamMessage::Rollback { to_block, to_hash } => {
                if !self.with(|f| Ok(rolled_back(f, to_block, to_hash)))? {
                    return Err(Ended::Reload(ReloadReason::Rollback { to_block }));
                }
                self.send(SourceEvent::Rollback { to_block, to_hash });
            }
            StreamMessage::Finalized { block, hash } => {
                // STATE.md 6.1: the journal is trimmed at a finalized message only.
                self.with(|f| Ok(f.state.finalize(block, hash)?))?;
                self.send(SourceEvent::Finalized { block });
            }
            StreamMessage::Heartbeat {
                chain_head,
                synced_block,
                status,
            } => self.head.hear(Heard::Told {
                status,
                chain_head,
                synced_block,
            }),
            StreamMessage::Unknown => {}
        }
        Ok(())
    }

    /// The open stream broke, by `problem`, after the last applied block.
    fn broke(&self, problem: String) -> Ended {
        self.resume().map_or(Ended::Lost, |(block, hash, _)| {
            let at = (block, hash);
            Ended::Broken { at, problem }
        })
    }

    /// One connection of the stream, until it ends.
    async fn follow_once(&self, stop: &mut watch::Receiver<bool>) -> Ended {
        let Timeouts { connect, idle, .. } = self.options.timeouts;
        let (api_key, agent) = (self.client.api_key(), self.client.user_agent());
        let Ok(from) = self.resume() else {
            return Ended::Lost;
        };
        let opened = match self.client.stream_url(Some(from)) {
            Ok(url) => stream::open(url, api_key, agent, connect).await,
            Err(error) => Err(error),
        };
        // Not opened: nothing of the stream was read, so nothing says that a resume would meet the same.
        let Ok(mut socket) = opened else {
            return Ended::Resume;
        };
        loop {
            let frame = tokio::select! {
                frame = tokio::time::timeout(idle, stream::next(&mut socket)) => {
                    // A message that takes longer than this to arrive is silence too, and comes again on a resume.
                    frame.unwrap_or_else(|_| {
                        let (what, after) = (TimedOut::Idle, idle);
                        Frame::Broken(IndexerError::Timeout { what, after }.to_string())
                    })
                }
                _ = stop.changed() => return Ended::Resume,
            };
            return match frame {
                Frame::Message(message) => match self.on_message(message) {
                    Ok(()) => continue,
                    Err(ended) => ended,
                },
                Frame::Unreadable(error) => error.into(),
                Frame::TooBig { size, limit } => {
                    Ended::Reload(ReloadReason::TooBig { size, limit })
                }
                Frame::Broken(problem) => self.broke(problem),
                Frame::Closed(Some(MESSAGE_TOO_BIG)) => {
                    self.broke(format!("closed with {MESSAGE_TOO_BIG}, message too big"))
                }
                Frame::Closed(Some(RELOAD_SNAPSHOT)) => Ended::Reload(ReloadReason::Asked),
                Frame::Closed(Some(SERVICE_RESTART)) => Ended::Restart,
                // 1013, another code or none: resume after the last applied block.
                Frame::Closed(_) => Ended::Resume,
            };
        }
    }

    /// Whether a reload is due: begun and not yet swapped in.
    fn reloading(&self) -> bool {
        matches!(
            *self.status.lock().unwrap_or_else(PoisonError::into_inner),
            SourceStatus::Reloading { .. }
        )
    }

    /// The follower: the stream, resumes and reloads as the module says, until `stop` says so or its sender is gone,
    /// as it is once the source is dropped. While a reload is due the stream is not followed, so the followed state
    /// applies no block and stays at the last that passed. No resume opens the stream within `reconnect` of the
    /// connection before it.
    pub(super) async fn run(self: Arc<Self>, mut stop: watch::Receiver<bool>) {
        let reconnect = self.options.reconnect.max(RECONNECT_FLOOR);
        let mut tries = Tries::default();
        while !*stop.borrow() && stop.has_changed().is_ok() {
            // The runtime's clock, which a test can pause.
            let begun = Instant::now();
            let wait = if self.reloading() {
                match self.reload().await {
                    Ok(()) => tries.swapped_in(),
                    Err(IndexerError::Closed) => return,
                    Err(_) => tries.again(reconnect),
                }
            } else {
                let ended = self.follow_once(&mut stop).await;
                if *stop.borrow() {
                    return;
                }
                let reason = match ended {
                    Ended::Reload(reason) => Some(reason),
                    Ended::Broken { at, problem } => tries
                        .broken_again(at)
                        .then_some(ReloadReason::Broken { problem }),
                    Ended::Restart if begun.elapsed() >= reconnect => continue,
                    Ended::Restart | Ended::Resume => None,
                    Ended::Lost => return,
                };
                match reason.map(|reason| self.begin_reload(reason)) {
                    None => reconnect,
                    Some(Ok(())) => tries.first(reconnect),
                    Some(Err(_)) => return,
                }
            };
            if wait.is_zero() {
                continue;
            }
            tokio::select! {
                () = tokio::time::sleep(wait) => {}
                _ = stop.changed() => return,
            }
        }
    }
}

#[cfg(test)]
mod tests;
