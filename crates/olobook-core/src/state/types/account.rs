//! A wallet's book account (STATE.md 2, `Account`; EVENTS.md 1.6; SYNC.md 5.1): `DeploymentState.accounts`.

use alloy_primitives::{Address, U256};

use crate::protocol::ids::TokenId;

/// A wallet's book account in one token (STATE.md 2, `Account`; EVENTS.md 1.6; SYNC.md 5.1): the entity of kind 13.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Account {
    /// Its balance; `None`: never read.
    pub balance: Option<U256>,
    /// The block it was read at.
    pub read_block: Option<u64>,
    /// The last block whose events touched it.
    pub touched_block: u64,
}

/// The key of a wallet's account: its address and the token's id (STATE.md 6.2, kind 13).
pub type AccountKey = (Address, TokenId);
