//! The router's event (EVENTS.md 3.2): `Swept`. Uncross is not a source (EVENTS.md 2, 3.3): none of its events is
//! decoded.

use alloy_primitives::{Address, U256};

use crate::protocol::abi::Fields;
use crate::protocol::error::DecodeError;
use crate::protocol::events::RawLog;

/// `Swept(address indexed token, address indexed to, uint256 account, uint256 wallet)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Swept {
    /// The token (0: native ETH, wallet only).
    pub token: Address,
    /// The recipient.
    pub to: Address,
    /// What left the sweeper's book account.
    pub account: U256,
    /// What left its wallet.
    pub wallet: U256,
}

pub(super) fn swept(log: &RawLog) -> Result<Swept, DecodeError> {
    let fields = Fields::fixed(log, "Swept", 3, 2)?;
    Ok(Swept {
        token: fields.topic_address(1, "token")?,
        to: fields.topic_address(2, "to")?,
        account: fields.word(0)?,
        wallet: fields.word(1)?,
    })
}
