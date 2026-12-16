//! Tests of every source's decoder (EVENTS.md 3): one log of each event, assembled by hand, decodes to the fields
//! its table names; each check of EVENTS.md 1.5 and of the tables refuses what it must. This module holds the
//! helpers that assemble logs.

mod book;
mod periphery;

use alloy_primitives::{Address, B256, U256};
use proptest::prelude::*;

use super::*;
use crate::protocol::error::{DecodeError, FieldFault, FillsError, OpsError};
use crate::protocol::fills::FillRecord;
use crate::protocol::ids::{MarketId, Pos, Slot, Tick, VersionNo};
use crate::protocol::ops_stream::Op;
use crate::protocol::topics as t;

fn log(topics: Vec<B256>, data: Vec<u8>) -> RawLog {
    RawLog {
        address: Address::repeat_byte(0xee),
        topics,
        data,
        log_index: 0,
        tx_hash: B256::ZERO,
        tx_index: 0,
    }
}

fn a(byte: u8) -> Address {
    Address::repeat_byte(byte)
}

fn at(byte: u8) -> B256 {
    a(byte).into_word()
}

fn ut(value: u64) -> B256 {
    B256::from(U256::from(value))
}

fn w(value: U256) -> Vec<u8> {
    value.to_be_bytes::<32>().to_vec()
}

fn wu(value: u64) -> Vec<u8> {
    w(U256::from(value))
}

fn wa(byte: u8) -> Vec<u8> {
    at(byte).0.to_vec()
}

/// A head of `head` words (the last the offset) and then `bytes`, canonically encoded.
fn with_bytes(head: Vec<Vec<u8>>, bytes: &[u8]) -> Vec<u8> {
    let words = head.len() + 1;
    let mut data = head.concat();
    data.extend(wu(32 * u64::try_from(words).unwrap()));
    data.extend(wu(u64::try_from(bytes.len()).unwrap()));
    data.extend_from_slice(bytes);
    data.resize(32 * (words + 1) + bytes.len().div_ceil(32) * 32, 0);
    data
}
