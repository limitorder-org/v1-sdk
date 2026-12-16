//! `IndexerSource` (ARCHITECTURE.md, thick mode; IS API 1.7, 2.1, 4.1-4.3; STATE.md 6, 8.3, 9.1; SYNC.md 1, 6.1, 7.6;
//! BACKEND_API 1.1): a `DeploymentState` that follows an indexing service. It checks the service's versions
//! (`/v1/info`: protocol 1, this build's reducer, snapshot format 1) and finds its deployment there by its chain and
//! its book, never another book of the chain, then reads it at the path listed for it (`{chainId}:{book}` when the
//! service has more than one deployment on the chain). It imports the snapshot and compares its hashes, catches up with
//! `/events` pages, then follows the stream: each block applied as the writer applied it, its registered tokens'
//! metadata set, its book hash (or full hash) compared, and what it produced sent to subscribers; a rollback undone
//! with the journal and sent to subscribers with its block and hash (BACKEND_API 6); a finalized block dropping journal
//! entries. A hash that differs, a `410 reload_snapshot` or close 4410, a generation that changes, or a rollback below
//! the snapshot loads the snapshot again, aside: the status says `Reloading` since it began and reads keep the old
//! state, while the new one catches up with `/events` pages to within `swap_lag` blocks of the service's synced block,
//! and is then swapped in in one step (BACKEND_API 1.4). A reload that fails stays `Reloading` and is tried
//! again after a wait that doubles from `reconnect` up to 30 s, the old state following nothing meanwhile: it stays at
//! the last block that passed its check, since every cause of a reload says it no longer matches the service's. Any
//! other end of a connection resumes after the last applied block (IS API 4.3). A close 1012 resumes at once, unless
//! that connection began less than `reconnect` before: the process stops after it published every committed block,
//! and the instance's other processes serve the same API (SYNC.md 1, 7.6). A close 1013 or another code, a lost
//! connection, a failed connect, or a stream silent past `timeouts.idle`, a few of its heartbeat intervals, resumes
//! after `reconnect`. So no resume opens the stream within `reconnect` of the connection before it, and a service
//! that closes with 1012 right after each resume meets the wait each time. Every request and the stream's handshake
//! have time limits too ([`Timeouts`]), and a limit passed fails as `IndexerError::Timeout`. The state is read under a
//! lock held only in synchronous closures, never across an await (CONTRIBUTING.md R24); [`IndexerSource::read_view`]
//! gives the state and its view under one lock, so a response's view is the state its data was read from (BACKEND_API
//! 1.4). What the service tells of itself is kept as last heard, with when ([`IndexerSource::indexer_head`]; IS API
//! 1.3, 4.3; SYNC.md 6.4; BACKEND_API 1.7's readiness): a heartbeat's and an `/events` page's `status`,
//! `chainHead` and `syncedBlock` as they are, a paused deployment's heartbeats included, and a block message as a
//! synced block at least its own. The source keeps the values, not a verdict: what makes a service ready is its
//! reader's rule.

use alloy_primitives::{Address, B256};
use olobook_core::REDUCER_VERSION;
use olobook_core::protocol::ids::TokenId;
use olobook_core::state::{
    BlockInput, BlockOutput, DeploymentConfig, DeploymentState, TokenMetadata,
};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, watch};
use tokio::task::JoinHandle;

use super::client::{IndexerClient, Timeouts};
use super::stream::{self, Frame, RELOAD_SNAPSHOT, SERVICE_RESTART};
use super::types::{BlockMessage, Meta, ServiceStatus, StreamMessage};
use crate::error::{IndexerError, TimedOut};

/// Which hash each block is held to (STATE.md 9.1).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HashCheck {
    /// The book hash (tags 0 to 9).
    #[default]
    Book,
    /// The full hash, the book's and the rest.
    Full,
}

/// How a source follows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IndexerOptions {
    /// The chain whose deployment it follows.
    pub chain_id: u64,
    /// That deployment's book: a chain may have more than one (IS API 1.7, 2.1).
    pub book: Address,
    /// Which hash it checks.
    pub check: HashCheck,
    /// Blocks per `/events` page (1 to 1,000).
    pub page: u32,
    /// The wait before the stream is opened again, and the first between two tries of a reload. None after a close 1012
    /// on a connection begun at least this long before (IS API 4.3; SYNC.md 1, 7.6: the process stops, the instance's
    /// others serve the same blocks): no resume opens the stream within it of the connection before.
    pub reconnect: Duration,
    /// The most blocks a reloaded state may trail the service's synced block when it is swapped in (BACKEND_API 1.4,
    /// 1.7: the chain's configured lag); until then it catches up aside and reads keep the old state.
    pub swap_lag: u64,
    /// How long it waits on the service: each request, the stream's handshake, and the stream's silence.
    pub timeouts: Timeouts,
}

impl IndexerOptions {
    /// The book `book` on chain `chain_id`: book hashes, pages of 1,000, a `reconnect` of a second, the default
    /// timeouts.
    pub fn new(chain_id: u64, book: Address) -> Self {
        Self {
            chain_id,
            book,
            check: HashCheck::Book,
            page: 1_000,
            reconnect: Duration::from_secs(1),
            swap_lag: 0,
            timeouts: Timeouts::default(),
        }
    }
}

/// What changed in the state (sent to subscribers, in order).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SourceEvent {
    /// A block was applied to the followed state.
    Block {
        /// The block.
        number: u64,
        /// Its hash.
        hash: B256,
        /// What applying it produced: its history rows, its checked accounts' flows, the pairs it touched, the hashes
        /// after its logs, before its tokens' metadata is set (backend API 6's `@trade` and `@user`, 5.2's caches).
        output: Arc<BlockOutput>,
    },
    /// Blocks above `to_block` were undone: the service's `rollback` (IS API 4.3), passed on with its hash, which the
    /// state's cursor was checked to hold (backend API 6's `rollback` message is `{ toBlock, toHash }`).
    Rollback {
        /// The block rolled back to.
        to_block: u64,
        /// Its hash.
        to_hash: B256,
    },
    /// The finalized block moved.
    Finalized {
        /// The block.
        block: u64,
    },
    /// A reload began: the state of `generation` is still the one read, while a new one is loaded and caught up aside.
    Reloading {
        /// The generation still followed.
        generation: u64,
    },
    /// A reloaded state was swapped in, caught up within `swap_lag` blocks of the service. A subscriber must drop every
    /// state it derived from earlier events, balances, allowances, depth and any other cache, and read again: the
    /// blocks the state was caught up with aside are sent as no `Block`, and under a new generation the chain's history
    /// may differ from what the earlier events told (the service rebuilt, or went back below its snapshot).
    Reloaded {
        /// The generation now followed.
        generation: u64,
        /// The block it was swapped in at.
        block: u64,
    },
}

/// Whether the source follows its state or is reloading one aside (BACKEND_API 1.4, 1.5, 1.7: during a reload, reads
/// keep the old view and builds answer 503, within the reload's grace from `since`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceStatus {
    /// The followed state is current.
    Following,
    /// A new state is loading and catching up aside since `since`.
    Reloading {
        /// When the reload began.
        since: Instant,
    },
}

/// The state's position.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct View {
    /// The generation followed.
    pub generation: u64,
    /// The last applied block.
    pub block: u64,
    /// Its hash.
    pub hash: B256,
    /// Its time.
    pub time: u64,
}

/// What the service last told of its deployment, and when (IS API 1.3 `status`, `chainHead`, `syncedBlock`; 4.3 a
/// heartbeat's). Every value is the service's own, as last heard; none is inferred but the synced block a streamed
/// block raises.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexerHead {
    /// The deployment's status, as the last heartbeat or `/events` page told it.
    pub status: ServiceStatus,
    /// The chain's head as the service saw it, as the last heartbeat or `/events` page told it.
    pub chain_head: u64,
    /// The block the service has synced: as the last heartbeat or `/events` page told it, or a block the stream
    /// published since, whichever is higher.
    pub synced_block: u64,
    /// When the last heartbeat or `/events` page arrived: the time of `status` and `chain_head`. A stream that sends
    /// blocks sends no heartbeat (IS API 4.3: one every 10 s without another message), so this can be older than
    /// `heard_at`.
    pub told_at: Instant,
    /// When the SDK last heard from the service: `told_at`, or a block message since.
    pub heard_at: Instant,
}

/// The followed state.
struct Followed {
    state: DeploymentState,
    generation: u64,
    snapshot_block: u64,
}

struct Shared {
    followed: RwLock<Followed>,
    events: broadcast::Sender<SourceEvent>,
    client: IndexerClient,
    options: IndexerOptions,
    config: DeploymentConfig,
    reloads: AtomicU64,
    head: Mutex<Option<IndexerHead>>,
    status: Mutex<SourceStatus>,
}

/// A state that follows an indexing service.
pub struct IndexerSource {
    shared: Arc<Shared>,
    stop: watch::Sender<bool>,
    task: JoinHandle<()>,
}

/// The deployment of `book` on `chain_id` in `/v1/info`, the service checked against this build: its configuration
/// and its path (IS API 1.7, 2.1). Another book of the chain is never taken for it.
async fn deployment(
    client: &IndexerClient,
    chain_id: u64,
    book: Address,
) -> Result<(DeploymentConfig, String), IndexerError> {
    let info = client.info().await?;
    if info.protocol_version != 1 {
        return Err(IndexerError::Protocol("protocolVersion is not 1"));
    }
    if info.reducer_version != u64::from(REDUCER_VERSION) {
        return Err(IndexerError::Protocol("reducerVersion is not this build's"));
    }
    if info.snapshot_format != 1 {
        return Err(IndexerError::Protocol("snapshotFormat is not 1"));
    }
    let chain = info
        .chains
        .iter()
        .find(|c| c.chain_id == chain_id && c.book == book)
        .ok_or(IndexerError::NoDeployment { chain_id, book })?;
    let config = DeploymentConfig {
        chain_id,
        book: chain.book,
        router: chain.router,
        broker_factory: chain.broker_factory,
        flip_factory: chain.flip_factory,
    };
    Ok((config, chain.path.clone()))
}

/// The snapshot, imported and its hashes compared (STATE.md 8.3 step 4, 9.1).
async fn load(
    client: &IndexerClient,
    config: DeploymentConfig,
    check: HashCheck,
) -> Result<Followed, IndexerError> {
    let file = client.snapshot().await?;
    if file.format != 1 || file.reducer != u64::from(REDUCER_VERSION) {
        return Err(IndexerError::Protocol(
            "a snapshot of another format or reducer",
        ));
    }
    let (generation, block, book_hash, full_hash) =
        (file.generation, file.block, file.book_hash, file.full_hash);
    // A blocking import of a whole state, off the async workers.
    let (state, _) =
        tokio::task::spawn_blocking(move || DeploymentState::import_snapshot(config, &file.bytes))
            .await
            .map_err(|e| IndexerError::Http(e.to_string()))??;
    let hashes = state.hashes();
    if hashes.book != book_hash || (check == HashCheck::Full && hashes.full != full_hash) {
        return Err(IndexerError::HashMismatch { block });
    }
    Ok(Followed {
        state,
        generation,
        snapshot_block: block,
    })
}

/// A block applied as the writer applied it, its tokens' metadata set, its hash compared. A block whose metadata or
/// hash fails is undone with the journal before the error (STATE.md 6): the state stays at the last block that passed
/// its check, and that is what reads see while a reload follows. Were the undo refused, the error is a reload's.
fn apply(
    f: &mut Followed,
    block: &BlockMessage,
    check: HashCheck,
) -> Result<BlockOutput, IndexerError> {
    let before = f.state.book().cursor().block;
    let input = BlockInput {
        number: block.number,
        hash: block.hash,
        time: block.time,
        logs: &block.logs,
        senders: &block.senders,
    };
    let out = f.state.apply_block(&input)?;
    match checked(f, block, check, &out) {
        Ok(()) => Ok(out),
        Err(error) => {
            f.state
                .rollback_to(before)
                .map_err(|_| IndexerError::ReloadSnapshot)?;
            Err(error)
        }
    }
}

/// An applied block's tokens' metadata set and its hash compared with the message's (STATE.md 9.1).
fn checked(
    f: &mut Followed,
    block: &BlockMessage,
    check: HashCheck,
    out: &BlockOutput,
) -> Result<(), IndexerError> {
    for token in &block.tokens {
        let metadata = TokenMetadata {
            symbol: token.symbol.clone(),
            name: token.name.clone(),
            decimals: token.decimals,
            block: token.metadata_block,
        };
        f.state
            .set_token_metadata(TokenId(token.token_id), metadata)?;
    }
    let hashes = if block.tokens.is_empty() {
        out.hashes
    } else {
        f.state.hashes()
    };
    if hashes.book != block.book_hash
        || (check == HashCheck::Full && hashes.full != block.full_hash)
    {
        return Err(IndexerError::HashMismatch {
            block: block.number,
        });
    }
    Ok(())
}

/// A rollback to `to_block`, its hash checked; below the snapshot or out of the journal: reload.
fn roll_back(f: &mut Followed, to_block: u64, to_hash: B256) -> Result<(), IndexerError> {
    if to_block < f.snapshot_block {
        return Err(IndexerError::ReloadSnapshot);
    }
    f.state
        .rollback_to(to_block)
        .map_err(|_| IndexerError::ReloadSnapshot)?;
    if f.state.book().cursor().hash != to_hash {
        return Err(IndexerError::ReloadSnapshot);
    }
    Ok(())
}

/// The longest wait between two tries of a reload.
const RELOAD_BACKOFF_CAP: Duration = Duration::from_secs(30);

/// The wait after `failed + 1` reloads failed in a row: `reconnect × 2^failed`, at most 30 s. The documents set no
/// wait between tries; this one doubles so that a service that is down is not asked for its snapshot every second, and
/// stops at 30 s, a few tries within the 120 s reload grace the default timeouts take (BACKEND_API 1.7).
fn reload_backoff(reconnect: Duration, failed: u32) -> Duration {
    reconnect
        .saturating_mul(2u32.saturating_pow(failed))
        .min(RELOAD_BACKOFF_CAP)
}

/// How a connection of the stream ended.
enum Ended {
    /// The snapshot must be loaded again: a hash that differs, a block that fails, a new generation, close 4410.
    Reload,
    /// Close 1012: the process stops, the instance's others serve the same blocks (SYNC.md 1, 7.6).
    Restart,
    /// Any other end, or a stop.
    Resume,
}

/// What a message tells of the service: its own status, head and synced block (a heartbeat, an `/events` page's
/// meta), or a block it published (so a synced block at least that one).
enum Heard {
    Told {
        status: ServiceStatus,
        chain_head: u64,
        synced_block: u64,
    },
    AtLeast(u64),
}

impl Heard {
    /// What an `/events` page's meta tells (IS API 1.3).
    fn told(meta: &Meta) -> Self {
        Self::Told {
            status: meta.status.clone(),
            chain_head: meta.chain_head,
            synced_block: meta.synced_block,
        }
    }
}

impl Shared {
    fn hear(&self, heard: Heard) {
        let mut head = self.head.lock().unwrap_or_else(PoisonError::into_inner);
        let now = Instant::now();
        match heard {
            Heard::Told {
                status,
                chain_head,
                synced_block,
            } => {
                *head = Some(IndexerHead {
                    status,
                    chain_head,
                    synced_block,
                    told_at: now,
                    heard_at: now,
                });
            }
            // Before the service told its values, a block tells none of them: the head stays unknown.
            Heard::AtLeast(n) => {
                if let Some(head) = head.as_mut() {
                    head.synced_block = head.synced_block.max(n);
                    head.heard_at = now;
                }
            }
        }
    }

    fn send(&self, event: SourceEvent) {
        // No subscriber is no error: the event is for whoever listens.
        self.events.send(event).ok();
    }

    fn resume(&self) -> Result<(u64, B256, u64), IndexerError> {
        let f = self.followed.read().map_err(|_| IndexerError::Closed)?;
        let cursor = f.state.book().cursor();
        Ok((cursor.block, cursor.hash, f.generation))
    }

    fn with<R>(
        &self,
        op: impl FnOnce(&mut Followed) -> Result<R, IndexerError>,
    ) -> Result<R, IndexerError> {
        let mut f = self.followed.write().map_err(|_| IndexerError::Closed)?;
        op(&mut f)
    }

    fn set_status(&self, status: SourceStatus) {
        *self.status.lock().unwrap_or_else(PoisonError::into_inner) = status;
    }

    /// Loads the snapshot again aside, catches it up there, and swaps it in in one step (BACKEND_API 1.4): the
    /// old state is read meanwhile, and the status says the reload since it began, across failed attempts.
    async fn reload(&self) -> Result<(), IndexerError> {
        let following =
            *self.status.lock().unwrap_or_else(PoisonError::into_inner) == SourceStatus::Following;
        if following {
            let generation = self
                .followed
                .read()
                .map_err(|_| IndexerError::Closed)?
                .generation;
            self.set_status(SourceStatus::Reloading {
                since: Instant::now(),
            });
            self.send(SourceEvent::Reloading { generation });
        }
        let fresh = load(&self.client, self.config, self.options.check).await?;
        let fresh = self.caught_up(fresh).await?;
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

    /// A state loaded aside, caught up with `/events` pages until none follows or it trails the service's synced
    /// block by at most `swap_lag` (IS API 4.2): no event is sent for its blocks.
    async fn caught_up(&self, mut fresh: Followed) -> Result<Followed, IndexerError> {
        loop {
            let cursor = *fresh.state.book().cursor();
            let page = self
                .client
                .events(
                    cursor.block,
                    cursor.hash,
                    fresh.generation,
                    self.options.page,
                )
                .await?;
            if page.meta.generation != fresh.generation {
                return Err(IndexerError::ReloadSnapshot);
            }
            self.hear(Heard::told(&page.meta));
            if let Some((to_block, to_hash)) = page.rollback {
                roll_back(&mut fresh, to_block, to_hash)?;
            }
            for block in &page.blocks {
                apply(&mut fresh, block, self.options.check)?;
            }
            let at = fresh.state.book().cursor().block;
            // Clamps at 0: a state past the service's synced block trails it by nothing.
            let behind = page.meta.synced_block.saturating_sub(at);
            if page.next.is_none() || behind <= self.options.swap_lag {
                return Ok(fresh);
            }
        }
    }

    /// `/events` pages from the last applied block until none follows (IS API 4.2).
    async fn catch_up(&self) -> Result<(), IndexerError> {
        loop {
            let (after, hash, generation) = self.resume()?;
            let page = self
                .client
                .events(after, hash, generation, self.options.page)
                .await?;
            if page.meta.generation != generation {
                return Err(IndexerError::ReloadSnapshot);
            }
            self.hear(Heard::told(&page.meta));
            if let Some((to_block, to_hash)) = page.rollback {
                self.with(|f| roll_back(f, to_block, to_hash))?;
                self.send(SourceEvent::Rollback { to_block, to_hash });
            }
            for block in &page.blocks {
                let output = self.with(|f| apply(f, block, self.options.check))?;
                self.send(SourceEvent::Block {
                    number: block.number,
                    hash: block.hash,
                    output: Arc::new(output),
                });
            }
            if page.next.is_none() {
                return Ok(());
            }
        }
    }

    /// One stream message.
    fn on_message(&self, message: StreamMessage) -> Result<(), IndexerError> {
        match message {
            StreamMessage::Hello { generation } => {
                let same = self
                    .followed
                    .read()
                    .map_err(|_| IndexerError::Closed)?
                    .generation
                    == generation;
                if !same {
                    return Err(IndexerError::ReloadSnapshot);
                }
            }
            StreamMessage::Block(block) => {
                self.hear(Heard::AtLeast(block.number));
                let output = self.with(|f| apply(f, &block, self.options.check))?;
                self.send(SourceEvent::Block {
                    number: block.number,
                    hash: block.hash,
                    output: Arc::new(output),
                });
            }
            StreamMessage::Rollback { to_block, to_hash } => {
                self.with(|f| roll_back(f, to_block, to_hash))?;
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
            } => self.hear(Heard::Told {
                status,
                chain_head,
                synced_block,
            }),
            StreamMessage::Unknown => {}
        }
        Ok(())
    }

    /// One connection of the stream, until it closes.
    async fn follow_once(&self, stop: &mut watch::Receiver<bool>) -> Result<Ended, IndexerError> {
        let url = self.client.stream_url(Some(self.resume()?))?;
        let Timeouts { connect, idle, .. } = self.options.timeouts;
        let mut socket = stream::open(
            url,
            self.client.api_key(),
            self.client.user_agent(),
            connect,
        )
        .await?;
        let silent = || IndexerError::Timeout {
            what: TimedOut::Idle,
            after: idle,
        };
        loop {
            let frame = tokio::select! {
                frame = tokio::time::timeout(idle, stream::next(&mut socket)) => {
                    frame.map_err(|_| silent())??
                }
                _ = stop.changed() => return Ok(Ended::Resume),
            };
            match frame {
                Frame::Message(message) => match self.on_message(message) {
                    Ok(()) => {}
                    Err(
                        IndexerError::HashMismatch { .. }
                        | IndexerError::ReloadSnapshot
                        | IndexerError::Apply(_),
                    ) => return Ok(Ended::Reload),
                    Err(other) => return Err(other),
                },
                Frame::Closed(Some(RELOAD_SNAPSHOT)) => return Ok(Ended::Reload),
                Frame::Closed(Some(SERVICE_RESTART)) => return Ok(Ended::Restart),
                // 1013, another code or a lost connection: resume after the last applied block.
                Frame::Closed(_) => return Ok(Ended::Resume),
            }
        }
    }

    /// Whether a reload is due: begun and not yet swapped in.
    fn reloading(&self) -> bool {
        matches!(
            *self.status.lock().unwrap_or_else(PoisonError::into_inner),
            SourceStatus::Reloading { .. }
        )
    }

    /// The follower: the stream, reconnects and reloads, until stopped. A reload that fails is tried again after
    /// [`reload_backoff`], each try within the client's time limits ([`Timeouts`]), until one swaps in; while one is
    /// due the stream is not followed, so the followed state applies no block and stays at the last that passed. A
    /// connection that ends resumes after `reconnect`, or at once after a close 1012 if it began at least `reconnect`
    /// before: one immediate resume per close, none within `reconnect` of the connection before it.
    async fn run(self: Arc<Self>, mut stop: watch::Receiver<bool>) {
        // Reloads that failed in a row.
        let mut failed: u32 = 0;
        while !*stop.borrow() {
            // The runtime's clock, which a test can pause.
            let begun = tokio::time::Instant::now();
            let ended = if self.reloading() {
                Ended::Reload
            } else {
                match self.follow_once(&mut stop).await {
                    Ok(ended) => ended,
                    Err(IndexerError::ReloadSnapshot) => Ended::Reload,
                    Err(_) => Ended::Resume,
                }
            };
            if *stop.borrow() {
                return;
            }
            let wait = match ended {
                Ended::Reload => {
                    if self.reload().await.is_ok() {
                        failed = 0;
                        continue;
                    }
                    let wait = reload_backoff(self.options.reconnect, failed);
                    failed = failed.saturating_add(1);
                    wait
                }
                Ended::Restart if begun.elapsed() >= self.options.reconnect => continue,
                Ended::Restart | Ended::Resume => self.options.reconnect,
            };
            tokio::select! {
                () = tokio::time::sleep(wait) => {}
                _ = stop.changed() => return,
            }
        }
    }
}

impl IndexerSource {
    /// Connects: the service's versions checked, the deployment of `options.book` found and `client` pointed at its
    /// path, the snapshot loaded, the events caught up, the stream followed. The path `client` was made with is
    /// replaced by the one `/v1/info` lists for that deployment (IS API 1.7, 2.1): it is used only before then, and
    /// [`IndexerSource::api`] reads at the listed path.
    pub async fn connect(
        client: IndexerClient,
        options: IndexerOptions,
    ) -> Result<Self, IndexerError> {
        let client = client.with_timeouts(options.timeouts)?;
        let (config, path) = deployment(&client, options.chain_id, options.book).await?;
        let client = client.at(path);
        let followed = load(&client, config, options.check).await?;
        let (events, _) = broadcast::channel(1_024);
        let shared = Arc::new(Shared {
            followed: RwLock::new(followed),
            events,
            client,
            options,
            config,
            reloads: AtomicU64::new(0),
            head: Mutex::new(None),
            status: Mutex::new(SourceStatus::Following),
        });
        match shared.catch_up().await {
            Ok(()) => {}
            Err(IndexerError::ReloadSnapshot | IndexerError::HashMismatch { .. }) => {
                shared.reload().await?;
            }
            Err(other) => return Err(other),
        }
        let (stop, receiver) = watch::channel(false);
        let task = tokio::spawn(Arc::clone(&shared).run(receiver));
        Ok(Self { shared, stop, task })
    }

    /// Reads the state.
    pub fn read<R>(&self, f: impl FnOnce(&DeploymentState) -> R) -> Result<R, IndexerError> {
        let followed = self
            .shared
            .followed
            .read()
            .map_err(|_| IndexerError::Closed)?;
        Ok(f(&followed.state))
    }

    /// Where the state stands.
    pub fn view(&self) -> Result<View, IndexerError> {
        self.read_view(|_, view| view)
    }

    /// Reads the state with its view, both under one lock: the view is the state's own (BACKEND_API 1.4).
    pub fn read_view<R>(
        &self,
        f: impl FnOnce(&DeploymentState, View) -> R,
    ) -> Result<R, IndexerError> {
        let followed = self
            .shared
            .followed
            .read()
            .map_err(|_| IndexerError::Closed)?;
        let c = followed.state.book().cursor();
        let view = View {
            generation: followed.generation,
            block: c.block,
            hash: c.hash,
            time: c.time,
        };
        Ok(f(&followed.state, view))
    }

    /// Whether the source follows its state or reloads one aside (BACKEND_API 1.4).
    pub fn status(&self) -> SourceStatus {
        *self
            .shared
            .status
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// What the service last told of its deployment (status, chain head, synced block) and when; none before the
    /// first `/events` page or heartbeat (IS API 1.3, 4.3). The values for a readiness rule (BACKEND_API 1.7),
    /// which is the reader's: the source decides nothing by them.
    pub fn indexer_head(&self) -> Option<IndexerHead> {
        self.shared
            .head
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The state's changes, as they happen.
    pub fn subscribe(&self) -> broadcast::Receiver<SourceEvent> {
        self.shared.events.subscribe()
    }

    /// How many times the snapshot was loaded again.
    pub fn reloads(&self) -> u64 {
        self.shared.reloads.load(Ordering::Relaxed)
    }

    /// The API client, for history and account reads, at the deployment's path as `/v1/info` lists it.
    pub fn api(&self) -> &IndexerClient {
        &self.shared.client
    }

    /// Stops following.
    pub async fn shutdown(self) {
        self.stop.send(true).ok();
        self.task.await.ok();
    }
}

mod wait;

#[cfg(test)]
mod tests;
