//! The chain reads of a verification (STATE.md 9.2): what a state at block `B` expects the book to answer at `B`, as
//! calls of the book's views with the bytes each returns, so that every verifier reads one list and compares bytes.
//! In this order:
//!
//! 1. the settings: `owner()`, `pendingOwner()` (address 0 when none is pending), `feeRecipient()`,
//!    `listingFeeCurrent()`;
//! 2. `pairDefaultsOf(token0, token1)` of each pair the state holds defaults for, by pair, then of
//!    `(address(0), address(1))`, a pair no listing can have, so that the global floor and share are read even when no
//!    pair has defaults (read once, in its place among the pairs, if the owner set it): each answered with the pair's
//!    floor and share as a listing meets them, each the pair's own when set (0 included) and the global one when not,
//!    then the global floor and share and the two flags (OLO_INDEXING 1.7; [`PairTerms`]);
//! 3. `balanceOf(tokenId, address(0))`, the fee pot of every registered token, by id, 0 included: a token with no pot
//!    entry (STATE.md 8.1) expects 0;
//! 4. `configOf(marketId)` of every market, by id: its current C;
//! 5. `orderWord(C, pos)` of every live position (EVENTS.md 4.6), by market, version and position, C its version's
//!    (OLO_INDEXING 1.1, 2);
//! 6. `batchOf(C, maker, slot)` of every live slot, one with a live order (EVENTS.md 1.7), by market, version, maker
//!    and slot, its answer the slot's main word and settlement word.
//!
//! The wire format, stable for every reader:
//!
//! - `calldata`: the view's 4-byte selector, then each argument as a 32-byte big-endian word, an address
//!   right-aligned; sent to the book.
//! - `expected`: the view's return values as `eth_call` returns them, each a 32-byte big-endian word (an address
//!   right-aligned, a bool 0 or 1): `orderWord`, `configOf`, `balanceOf` and `listingFeeCurrent` one word, the
//!   addresses one, `batchOf` two, `pairDefaultsOf` six.
//! - `what`: `owner`, `pendingOwner`, `feeRecipient`, `listingFeeCurrent`, `pairDefaultsOf(0x<token0>,0x<token1>)`,
//!   `balanceOf(<token id>,0)`, `configOf(<market id>)`, `orderWord(<market id>:<version>,<pos>)`,
//!   `batchOf(<market id>:<version>,0x<maker>,<slot>)`: numbers in decimal, addresses lowercase hex.
//!
//! A market, live position or live slot the state gives no answer for (no C of its version, or no word) is listed in
//! `unanswered` by its `what`: STATE.md 9.2 counts it a difference, since every one is compared.

use alloy_primitives::{Address, U256};

use super::deployment::{BookState, DeploymentState, PairKey};
use super::types::{BookSettings, PairTerms};
use crate::protocol::params::{Tag, config_of};

/// The views' selectors: the first four bytes of the keccak-256 of each signature.
pub mod selector {
    /// `owner()`.
    pub const OWNER: [u8; 4] = [0x8d, 0xa5, 0xcb, 0x5b];
    /// `pendingOwner()`.
    pub const PENDING_OWNER: [u8; 4] = [0xe3, 0x0c, 0x39, 0x78];
    /// `feeRecipient()`.
    pub const FEE_RECIPIENT: [u8; 4] = [0x46, 0x90, 0x48, 0x40];
    /// `listingFeeCurrent()`.
    pub const LISTING_FEE_CURRENT: [u8; 4] = [0xf5, 0xc0, 0x30, 0xc2];
    /// `pairDefaultsOf(address,address)`.
    pub const PAIR_DEFAULTS_OF: [u8; 4] = [0xfa, 0xe5, 0x1a, 0xe8];
    /// `balanceOf(uint256,address)`.
    pub const BALANCE_OF: [u8; 4] = [0x36, 0x56, 0xee, 0xc2];
    /// `configOf(uint32)`.
    pub const CONFIG_OF: [u8; 4] = [0x74, 0x6d, 0x0e, 0x06];
    /// `orderWord(uint256,uint32)`.
    pub const ORDER_WORD: [u8; 4] = [0xd5, 0x32, 0xe8, 0x77];
    /// `batchOf(uint256,address,uint16)`.
    pub const BATCH_OF: [u8; 4] = [0xf4, 0xf7, 0xab, 0x2f];
}

/// One read: a call of a book view and the answer the state expects.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChainRead {
    /// What is read.
    pub what: String,
    /// The call's data, to the book.
    pub calldata: Vec<u8>,
    /// The bytes the book returns when it agrees.
    pub expected: Vec<u8>,
}

/// A verification's reads, in the order above, and the reads the state gives no answer for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChainReads {
    /// The reads.
    pub reads: Vec<ChainRead>,
    /// The `what` of each read the state gives no answer for: a difference.
    pub unanswered: Vec<String>,
}

fn word(value: U256) -> [u8; 32] {
    value.to_be_bytes::<32>()
}

fn address_word(address: Address) -> [u8; 32] {
    address.into_word().0
}

fn flag(set: bool) -> [u8; 32] {
    word(U256::from(u8::from(set)))
}

fn read(what: String, selector: [u8; 4], args: &[[u8; 32]], answer: &[[u8; 32]]) -> ChainRead {
    let mut calldata = selector.to_vec();
    calldata.extend(args.iter().flatten());
    ChainRead {
        what,
        calldata,
        expected: answer.iter().flatten().copied().collect(),
    }
}

/// `pairDefaultsOf`'s six words for a pair whose terms are `terms` (OLO_INDEXING 1.7).
fn pair_answer(terms: &PairTerms, settings: &BookSettings) -> [[u8; 32]; 6] {
    [
        word(U256::from(terms.floor_ppm)),
        word(U256::from(settings.global_fee_floor_ppm)),
        flag(terms.floor_set),
        word(U256::from(terms.maker_bps)),
        word(U256::from(settings.global_maker_bps)),
        flag(terms.share_set),
    ]
}

/// The settings' and the pairs' reads; the settings' four unanswered when the state has none.
fn settings_reads(book: &BookState, out: &mut ChainReads) {
    let Some(settings) = book.settings() else {
        out.unanswered.extend(
            ["owner", "pendingOwner", "feeRecipient", "listingFeeCurrent"].map(str::to_owned),
        );
        return;
    };
    let pending = settings.pending_owner.unwrap_or(Address::ZERO);
    for (what, selector, answer) in [
        ("owner", selector::OWNER, address_word(settings.owner)),
        (
            "pendingOwner",
            selector::PENDING_OWNER,
            address_word(pending),
        ),
        (
            "feeRecipient",
            selector::FEE_RECIPIENT,
            address_word(settings.fee_recipient),
        ),
        (
            "listingFeeCurrent",
            selector::LISTING_FEE_CURRENT,
            word(settings.listing_fee),
        ),
    ] {
        out.reads
            .push(read(what.to_owned(), selector, &[], &[answer]));
    }
    let mut pairs: Vec<PairKey> = book.pair_defaults().map(|(pair, _)| *pair).collect();
    if !pairs.contains(&GLOBAL_PAIR) {
        pairs.push(GLOBAL_PAIR);
    }
    for (a, b) in pairs {
        let terms = PairTerms::of(book.pair_default((a, b)).copied(), settings);
        out.reads.push(read(
            format!("pairDefaultsOf({a:#x},{b:#x})"),
            selector::PAIR_DEFAULTS_OF,
            &[address_word(a), address_word(b)],
            &pair_answer(&terms, settings),
        ));
    }
}

/// `(address(0), address(1))`: a pair no listing can have, read for the global floor and share (STATE.md 9.2).
const GLOBAL_PAIR: PairKey = (Address::ZERO, Address::with_last_byte(1));

/// A version's C: K with the version's share, fee and number in its tag (OLO_INDEXING 1.1, 2); none when the state
/// has no such market or version.
fn version_c(book: &BookState, (market_id, version): crate::state::VersionKey) -> Option<U256> {
    let market = book.market(market_id)?;
    let v = book.version((market_id, version))?;
    let tag = Tag {
        maker_bps: v.maker_bps,
        fee_ppm: v.fee_ppm,
        version: v.version,
    };
    config_of(market.key, tag).ok()
}

/// Every read of a verification of `state` at its block (STATE.md 9.2), in the order of this module's list.
pub fn chain_reads(state: &DeploymentState) -> ChainReads {
    let book = state.book();
    let mut out = ChainReads::default();
    settings_reads(book, &mut out);
    for (id, _) in book.tokens() {
        out.reads.push(read(
            format!("balanceOf({},0)", id.0),
            selector::BALANCE_OF,
            &[word(U256::from(id.0)), [0; 32]],
            &[word(book.fee_pot(*id))],
        ));
    }
    for (id, _) in book.markets() {
        let what = format!("configOf({})", id.0);
        match book.config_word(*id) {
            Some(c) => out.reads.push(read(
                what,
                selector::CONFIG_OF,
                &[word(U256::from(id.0))],
                &[word(c)],
            )),
            None => out.unanswered.push(what),
        }
    }
    for (key, _) in book.positions().filter(|(_, record)| record.is_live()) {
        let what = format!("orderWord({}:{},{})", key.0.0, key.1.0, key.2.0);
        let c = version_c(book, (key.0, key.1));
        match c.zip(state.position_word(*key).ok()) {
            Some((c, answer)) => out.reads.push(read(
                what,
                selector::ORDER_WORD,
                &[word(c), word(U256::from(key.2.0))],
                &[word(answer)],
            )),
            None => out.unanswered.push(what),
        }
    }
    for (key, slot) in book.slots() {
        if !slot.orders.iter().flatten().any(|order| order.is_live()) {
            continue;
        }
        let what = format!("batchOf({}:{},{:#x},{})", key.0.0, key.1.0, key.2, key.3.0);
        match version_c(book, (key.0, key.1)) {
            Some(c) => out.reads.push(read(
                what,
                selector::BATCH_OF,
                &[word(c), address_word(key.2), word(U256::from(key.3.0))],
                &[word(slot.word), word(slot.set)],
            )),
            None => out.unanswered.push(what),
        }
    }
    out
}
