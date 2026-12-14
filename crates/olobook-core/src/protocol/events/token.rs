//! Token transfers to and from the book (EVENTS.md 3.6): `Transfer(address indexed from, address indexed to, uint256
//! value)`. Fetched from every contract on the chain, so one that does not decode is dropped, never an error.

use alloy_primitives::{Address, U256};

use crate::protocol::abi::Fields;
use crate::protocol::events::RawLog;
use crate::protocol::topics;

/// A standard ERC-20 `Transfer`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Transfer {
    /// The token, the log's emitter.
    pub token: Address,
    /// The sender.
    pub from: Address,
    /// The recipient.
    pub to: Address,
    /// The amount.
    pub value: U256,
}

/// The transfer a log is, or `None` for one that is not a standard ERC-20 `Transfer` (another topic 0, another
/// topic count or data length, as an ERC-721's four topics, or an address with high bytes set).
pub fn decode_transfer(log: &RawLog) -> Option<Transfer> {
    if log.topics.first() != Some(&topics::TRANSFER) {
        return None;
    }
    let fields = Fields::fixed(log, "Transfer", 3, 1).ok()?;
    Some(Transfer {
        token: log.address,
        from: fields.topic_address(1, "from").ok()?,
        to: fields.topic_address(2, "to").ok()?,
        value: fields.word(0).ok()?,
    })
}
