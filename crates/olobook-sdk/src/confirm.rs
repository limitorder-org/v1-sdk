//! One confirmation, one main transaction (TRANSACTIONS 5): the user's confirmed bounds authorize one main. A
//! confirmation is `unspent`, `reserved` (one main is with the wallet) or `spent` (a main may have been signed). The SDK
//! reserves it in one atomic compare-and-set right before a main reaches the wallet, once every read of the node is
//! done and with nothing to wait for in between (`crate::send`), so a reservation is only ever held while the wallet
//! has the main; a signature or a hash spends it; only a definite refusal (the user's 4001, a refusal before signing)
//! releases it; any other outcome spends it, a reservation dropped unsettled, while the wallet had the main, included.

use olobook_core::protocol::intent::{ConfirmedBounds, Intent};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use crate::error::{SdkError, SignError};

const UNSPENT: u8 = 0;
const RESERVED: u8 = 1;
const SPENT: u8 = 2;

/// A confirmation's state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// No main under it has gone to the wallet.
    Unspent,
    /// One main under it is with the wallet now.
    Reserved,
    /// A main under it may have been signed.
    Spent,
}

/// The user's intent and the bounds they confirmed, held by the SDK instance where they confirmed them.
#[derive(Clone, Debug)]
pub struct Confirmation {
    /// The intent.
    pub intent: Intent,
    /// The confirmed bounds.
    pub bounds: ConfirmedBounds,
    state: Arc<AtomicU8>,
}

impl Confirmation {
    /// A new confirmation, unspent.
    pub fn new(intent: Intent, bounds: ConfirmedBounds) -> Self {
        Self {
            intent,
            bounds,
            state: Arc::new(AtomicU8::new(UNSPENT)),
        }
    }

    /// Its state.
    pub fn state(&self) -> State {
        match self.state.load(Ordering::SeqCst) {
            UNSPENT => State::Unspent,
            RESERVED => State::Reserved,
            _ => State::Spent,
        }
    }

    /// Reserves it for one main: `unspent` to `reserved` in one compare-and-set; refused when reserved or spent.
    pub fn reserve(&self) -> Result<Reservation, SdkError> {
        match self
            .state
            .compare_exchange(UNSPENT, RESERVED, Ordering::SeqCst, Ordering::SeqCst)
        {
            Ok(_) => Ok(Reservation {
                state: Arc::clone(&self.state),
                settled: false,
            }),
            Err(RESERVED) => Err(SdkError::Confirmation("reserved")),
            Err(_) => Err(SdkError::Confirmation("spent")),
        }
    }
}

/// A reserved confirmation, settled by the wallet's outcome; dropped unsettled, it is spent.
#[derive(Debug)]
pub struct Reservation {
    state: Arc<AtomicU8>,
    settled: bool,
}

impl Reservation {
    /// The wallet returned a signature or a hash: spent.
    pub fn spend(mut self) {
        self.state.store(SPENT, Ordering::SeqCst);
        self.settled = true;
    }

    /// The wallet's outcome: a definite refusal releases the confirmation, anything else spends it.
    pub fn settle(mut self, outcome: &SignError) {
        let next = if outcome.is_refusal() { UNSPENT } else { SPENT };
        self.state.store(next, Ordering::SeqCst);
        self.settled = true;
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        if !self.settled {
            // An outcome nobody placed, the send dropped while the wallet had the main: it may have signed.
            self.state.store(SPENT, Ordering::SeqCst);
        }
    }
}

#[cfg(test)]
mod tests;
