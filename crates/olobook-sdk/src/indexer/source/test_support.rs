//! Test seams of `IndexerSource` (CONTRIBUTING.md R31): a source over a state a test put together, following nothing,
//! and that state replaced by another in one step, as a reload swaps one in (BACKEND_API 1.4).

use super::*;

impl IndexerSource {
    /// A source of `state` at `generation`, following nothing: its client names an address nobody is asked, and its
    /// task ends at once. Made inside a Tokio runtime.
    pub(crate) fn of_state_for_test(state: DeploymentState, generation: u64) -> Self {
        let config = *state.config();
        let snapshot_block = state.book().cursor().block;
        let base = url::Url::parse("http://127.0.0.1:9").unwrap();
        let client = IndexerClient::new(base, config.chain_id.to_string(), None).unwrap();
        let (events, _) = broadcast::channel(16);
        let shared = Arc::new(Shared {
            followed: RwLock::new(Followed {
                state,
                generation,
                snapshot_block,
            }),
            events,
            client,
            options: IndexerOptions::new(config.chain_id, config.book),
            config,
            reloads: AtomicU64::new(0),
            head: Head::default(),
            status: Mutex::new(SourceStatus::Following),
        });
        let (stop, _) = watch::channel(false);
        let task = tokio::spawn(async {});
        Self { shared, stop, task }
    }

    /// The followed state and its generation exchanged with `other`'s in one step under the write lock, taken the
    /// moment a read that holds the state's lock lets go (or after `limit` if none does): a reload that lands while a
    /// read is under way.
    pub(crate) fn swap_during_a_read_for_test(
        &self,
        other: &mut (DeploymentState, u64),
        limit: Duration,
    ) {
        let lock = &self.shared.followed;
        let deadline = Instant::now() + limit;
        // Until the write lock is refused, nobody reads: let go at once and try again.
        while Instant::now() < deadline && lock.try_write().is_ok() {
            std::hint::spin_loop();
        }
        let mut followed = loop {
            match lock.try_write() {
                Ok(followed) => break followed,
                Err(_) if Instant::now() >= deadline => break lock.write().unwrap(),
                Err(_) => std::hint::spin_loop(),
            }
        };
        std::mem::swap(&mut followed.state, &mut other.0);
        std::mem::swap(&mut followed.generation, &mut other.1);
        followed.snapshot_block = followed.state.book().cursor().block;
    }
}
