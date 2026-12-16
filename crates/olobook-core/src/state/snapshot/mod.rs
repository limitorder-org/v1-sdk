//! The snapshot file (STATE.md 8.4): the header; the `BookState` nested as STATE.md 2 declares it (each market's
//! versions and take window inside it, each version's warm ranges, positions and slots, each broker's delegates and
//! Hosting totals; the strategies' pairs and leg bindings; `cursor` last; no `token_ids`, 8.1); then the hourly values,
//! the accounts' touched blocks and the carry (8.6); in the canonical encoding (8.1), uncompressed (the writer compresses it, 8.2). An import decodes it
//! strictly (8.1: one value, one encoding) and checks its header against the deployment (8.3), so a state imported
//! from a snapshot exports to that very snapshot (8.2). The manifest (8.5) is in `manifest`.

mod import;
pub mod manifest;

use alloy_primitives::Address;
use std::collections::BTreeSet;

use crate::REDUCER_VERSION;
use crate::state::deployment::DeploymentState;
use crate::state::encoding::{Encode, count};
use crate::state::error::SnapshotError;
use crate::state::types::TakeWindow;

/// The file's first bytes (STATE.md 8.4).
pub const MAGIC: [u8; 4] = *b"OLOS";
/// The file format this build reads and writes (STATE.md 8.4).
pub const FORMAT: u16 = 1;

/// The lifetime sums over history a snapshot carries (STATE.md 8.6). A strategy's flips and round trips need none:
/// they are state (`FlipPair`, the strategy's retired counts; ALGORITHMS.md 11.4).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Carries {
    /// `mismatchCarry`: the clones whose money ever failed to add up (ALGORITHMS.md 11.3).
    pub mismatches: BTreeSet<Address>,
}

/// Each item's encoding, after their `u32` count (STATE.md 8.1).
fn list<T>(out: &mut Vec<u8>, items: &[T], mut each: impl FnMut(&mut Vec<u8>, &T)) {
    count(items.len(), out);
    for item in items {
        each(out, item);
    }
}

impl DeploymentState {
    /// The state's snapshot file (STATE.md 8.4), uncompressed, with `carries` (8.6). Refused only for a state without
    /// settings, which `DeploymentState::new` always writes.
    pub fn export_snapshot(&self, carries: &Carries) -> Result<Vec<u8>, SnapshotError> {
        let book = self.book();
        let settings = book.settings().ok_or(SnapshotError::NoSettings)?;
        let cursor = book.cursor();
        let mut out = MAGIC.to_vec();
        FORMAT.encode_to(&mut out);
        REDUCER_VERSION.encode_to(&mut out);
        (book.chain_id(), book.book()).encode_to(&mut out);
        (cursor.block, cursor.hash, cursor.time).encode_to(&mut out);
        (book.chain_id(), book.book()).encode_to(&mut out);
        settings.encode_to(&mut out);
        let pairs: Vec<_> = book.pair_defaults().collect();
        list(&mut out, &pairs, |out, (key, value)| {
            key.encode_to(out);
            value.encode_to(out);
        });
        let tokens: Vec<_> = book.tokens().collect();
        list(&mut out, &tokens, |out, (id, token)| {
            id.encode_to(out);
            token.encode_to(out);
        });
        self.export_markets(&mut out);
        let pots: Vec<_> = book.fee_pots().collect();
        list(&mut out, &pots, |out, (id, amount)| {
            id.encode_to(out);
            amount.encode_to(out);
        });
        self.export_brokers(&mut out);
        let strategies: Vec<_> = book.strategies().collect();
        list(&mut out, &strategies, |out, (address, strategy)| {
            address.encode_to(out);
            strategy.encode_to(out);
        });
        let flip_pairs: Vec<_> = book.flip_pairs().collect();
        list(&mut out, &flip_pairs, |out, (key, pair)| {
            key.encode_to(out);
            pair.encode_to(out);
        });
        let bindings: Vec<_> = book.bindings().collect();
        list(&mut out, &bindings, |out, (key, pair_id)| {
            key.encode_to(out);
            pair_id.encode_to(out);
        });
        cursor.encode_to(&mut out);
        let hourly: Vec<_> = self.hourly().collect();
        list(&mut out, &hourly, |out, (key, value)| {
            key.encode_to(out);
            value.encode_to(out);
        });
        let accounts: Vec<_> = self.accounts().collect();
        list(&mut out, &accounts, |out, (key, account)| {
            key.encode_to(out);
            account.touched_block.encode_to(out);
        });
        let clones: Vec<_> = carries.mismatches.iter().collect();
        list(&mut out, &clones, |out, clone| clone.encode_to(out));
        Ok(out)
    }

    /// The markets, each with its versions (their warm ranges, positions and slots) and its take window, empty when
    /// it has none.
    fn export_markets(&self, out: &mut Vec<u8>) {
        let book = self.book();
        let markets: Vec<_> = book.markets().collect();
        list(out, &markets, |out, (id, market)| {
            id.encode_to(out);
            market.encode_to(out);
            let versions: Vec<_> = book.market_versions(**id).collect();
            list(out, &versions, |out, (key, version)| {
                key.1.encode_to(out);
                version.encode_to(out);
                book.warm_ranges(**key).encode_to(out);
                let positions: Vec<_> = book.version_positions(**key).collect();
                list(out, &positions, |out, (position, order)| {
                    position.2.encode_to(out);
                    order.encode_to(out);
                });
                let slots: Vec<_> = book.version_slots(**key).collect();
                list(out, &slots, |out, (slot, value)| {
                    (slot.2, slot.3).encode_to(out);
                    value.encode_to(out);
                });
            });
            match book.window(**id) {
                Some(window) => window.encode_to(out),
                None => TakeWindow::default().encode_to(out),
            }
        });
    }

    /// The brokers, each with its delegates and Hosting totals.
    fn export_brokers(&self, out: &mut Vec<u8>) {
        let book = self.book();
        let brokers: Vec<_> = book.brokers().collect();
        list(out, &brokers, |out, (clone, broker)| {
            clone.encode_to(out);
            broker.encode_to(out);
            let delegates: Vec<_> = book.clone_delegates(**clone).collect();
            list(out, &delegates, |out, (key, delegate)| {
                key.1.encode_to(out);
                delegate.encode_to(out);
            });
            let hosting: Vec<_> = book.clone_hosting(**clone).collect();
            list(out, &hosting, |out, (key, total)| {
                key.1.encode_to(out);
                total.encode_to(out);
            });
        });
    }
}
