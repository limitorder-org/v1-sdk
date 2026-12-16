//! Test seams (CONTRIBUTING.md R31): ways to put a state together for a test, compiled only for tests. Each writes
//! through the journal as a block of its own (STATE.md 6), so a test can roll it back like any block. `logs` and
//! `periphery_logs` assemble logs by hand (EVENTS.md 3) and apply them through the reducer, for the state, derived
//! and engine layers' tests alike.

use alloy_primitives::B256;

use crate::protocol::error::UnitsError;
use alloy_primitives::Address;

use crate::state::deployment::{DeploymentState, Markets, Tokens, Versions};
use crate::state::types::{Market, Token, Version};

pub(crate) mod logs;
pub(crate) mod periphery_logs;

/// The address the seed gives token `id`: `0x70` bytes ending in the id's four bytes, one address per id.
pub(crate) fn seeded_token_for_test(id: u32) -> Address {
    let mut bytes = [0x70u8; 20];
    bytes[16..].copy_from_slice(&id.to_be_bytes());
    Address::from(bytes)
}

/// Lists `market` with its version `version` in block `block`, as if a log had, registering its base and quote
/// (STATE.md 2: every market's tokens are registered) at the seed's addresses.
pub(crate) fn seed_market_for_test(
    state: &mut DeploymentState,
    block: u64,
    market: Market,
    version: Version,
) -> Result<(), UnitsError> {
    state.begin_block(block);
    let version_key = (market.market_id, version.version);
    let token = |id| Token {
        address: seeded_token_for_test(id),
        symbol: None,
        name: None,
        decimals: None,
        registered_block: block,
        metadata_block: 0,
    };
    let (base, quote) = (market.base_id, market.quote_id);
    let written = state
        .set::<Tokens>(base, Some(token(base.0)))
        .and_then(|()| state.set::<Tokens>(quote, Some(token(quote.0))))
        .and_then(|()| state.set::<Markets>(market.market_id, Some(market)))
        .and_then(|()| state.set::<Versions>(version_key, Some(version)));
    match written {
        Ok(()) => {
            state.end_block(block, B256::with_last_byte(1), 1_700_000_000);
            Ok(())
        }
        Err(error) => {
            state.discard_block();
            Err(error)
        }
    }
}

/// The kinds of the entities the last applied block changed, in the order recorded (STATE.md 6.1, 6.2).
pub(crate) fn last_block_kinds_for_test(state: &DeploymentState) -> Vec<u8> {
    state.last_record_kinds()
}
