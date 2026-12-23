//! Tests of the reducer (EVENTS.md 4, 7.6), its crossing classes (STATE.md 5), the journal it writes through
//! (STATE.md 6) and the hashes it keeps (STATE.md 9.1), with the fixtures they share. Every expected value is worked
//! out from those sections and OLO_INDEXING, by hand.

mod amend;
mod batch;
mod batch_states;
mod bytes;
mod chain_reads;
mod crossing;
mod derived_amounts;
mod derived_totals;
mod epilogue_rules;
mod goldens;
mod hosting;
mod invariants;
mod journal;
mod market;
mod ops;
mod pair_events;
mod pairs;
mod periphery;
mod periphery_rules;
mod placed;
mod pool;
mod pool_amounts;
mod prologue;
mod prologue_values;
mod properties;
mod row_goldens;
mod scenario_a;
mod scenario_a_rows;
mod settings;
mod snapshot;
mod snapshot_golden;
mod snapshot_refusals;
mod table_rows;
mod take;
mod touched;
mod transfer_candidates;
mod transfer_pulls;
mod transfer_zero;
mod undo;
mod warm_ranges;

use alloy_primitives::{Address, B256, U256, keccak256};
use proptest::prelude::*;
use std::collections::BTreeSet;

use crate::protocol::error::DecodeError;
use crate::protocol::events::RawLog;
use crate::protocol::ids::{MarketId, Ordinal, Pos, Tick, TokenId, VersionNo};
use crate::protocol::topics::PLACED;
use crate::state::apply::{BlockInput, BlockOutput};
use crate::state::deployment::DeploymentState;
use crate::state::encoding::encode;
use crate::state::error::{ApplyError, Check, InputFault, LogRef, UndoError};
use crate::state::test_support::{
    logs, periphery_logs, seed_market_for_test, seeded_token_for_test,
};
use crate::state::types::{Cursor, Market, PoolOrder, PoolStatus, Version, VersionCause};

const TIME: u64 = 1_700_000_000;

fn book_address() -> Address {
    Address::repeat_byte(0xb0)
}

fn deployer() -> Address {
    Address::repeat_byte(0xde)
}

fn maker() -> Address {
    Address::repeat_byte(0xaa)
}

fn genesis() -> DeploymentState {
    let hash = B256::with_last_byte(0x99);
    let cursor = Cursor {
        block: 99,
        hash,
        time: TIME,
        finalized_block: 99,
        finalized_hash: hash,
    };
    DeploymentState::new(
        crate::state::DeploymentConfig::book_only(56, book_address()),
        deployer(),
        cursor,
    )
}

/// Market 2: base id 1, quote id 2, spacing 1, minQuote 1e6 (one 6-decimal quote token).
fn market(current: u16) -> Market {
    let min_quote = U256::from(1_000_000u32);
    // K = baseId | quoteId << 32 | spacing << 64 | minQuote << 74 | marketId << 224 (OLO_INDEXING 1.1).
    let key = U256::from(1u8)
        | (U256::from(2u8) << 32)
        | (U256::from(1u8) << 64)
        | (min_quote << 74)
        | (U256::from(2u8) << 224);
    Market {
        market_id: MarketId(2),
        key,
        base_id: TokenId(1),
        quote_id: TokenId(2),
        spacing: 1,
        min_quote,
        proprietary: false,
        proprietary_lister: None,
        proprietary_policy: None,
        current_version: VersionNo(current),
        listing_fee_paid: U256::ZERO,
        listed: Ordinal {
            block: 100,
            log_index: 0,
            sub_index: 0,
        },
        listed_tx: B256::repeat_byte(0x10),
        listed_time: TIME,
    }
}

fn version(number: u16) -> Version {
    Version {
        version: VersionNo(number),
        fee_ppm: 300,
        maker_bps: 5_000,
        cause: if number == 1 {
            VersionCause::Listing
        } else {
            VersionCause::Fee
        },
        made: Ordinal {
            block: 100,
            log_index: u32::from(number),
            sub_index: 0,
        },
        made_tx: B256::repeat_byte(0x10),
        made_time: TIME,
    }
}

fn seeded() -> DeploymentState {
    let mut state = genesis();
    seed_market_for_test(&mut state, 100, market(1), version(1)).unwrap();
    state
}

/// The maker word of EVENTS.md 3.1.1 for a Placed.
fn placed_word(
    tick: u32,
    is_bid: bool,
    q: u8,
    amount: U256,
    pos: u32,
    version: u16,
    market: u32,
) -> U256 {
    U256::from(tick)
        | (U256::from(u8::from(is_bid)) << 26)
        | (U256::from(q) << 27)
        | (amount << 32)
        | (U256::from(pos) << 144)
        | (U256::from(version) << 176)
        | (U256::from(market) << 192)
}

/// OLO_INDEXING 4.1's example: an ask of 1e19 at tick 26,250,000 (q 10), position 7, market 2 at version 1.
fn example_word() -> U256 {
    placed_word(
        26_250_000,
        false,
        10,
        U256::from(10_000_000_000_000_000_000u128),
        7,
        1,
        2,
    )
}

fn log(log_index: u32, word: U256) -> RawLog {
    RawLog {
        address: book_address(),
        topics: vec![PLACED, maker().into_word()],
        data: word.to_be_bytes::<32>().to_vec(),
        log_index,
        tx_hash: B256::with_last_byte(0xf0 | u8::try_from(log_index % 16).unwrap()),
        tx_index: log_index,
    }
}

fn apply(
    state: &mut DeploymentState,
    number: u64,
    logs: &[RawLog],
) -> Result<BlockOutput, ApplyError> {
    let hash = B256::with_last_byte(u8::try_from(number % 256).unwrap());
    state.apply_block(&BlockInput {
        number,
        hash,
        time: TIME + 12 * (number - 100),
        logs,
        senders: &std::collections::BTreeMap::new(),
    })
}

/// Applies a block that must fail with `expected`, and checks it left the state exactly as it was.
fn refused(mut state: DeploymentState, number: u64, logs: &[RawLog], expected: ApplyError) {
    let before = state.clone();
    assert_eq!(apply(&mut state, number, logs), Err(expected));
    assert_eq!(state.book(), before.book());
    assert_eq!(state.hashes(), before.hashes());
    assert_eq!(state.recompute_hashes(), Ok(before.hashes()));
}

fn at(block: u64, log_index: u32) -> LogRef {
    LogRef {
        ordinal: Ordinal {
            block,
            log_index,
            sub_index: 0,
        },
        tx: B256::with_last_byte(0xf0 | u8::try_from(log_index % 16).unwrap()),
    }
}
