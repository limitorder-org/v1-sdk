//! The consistency checks of EVENTS.md 4 and 7.6 a book log can fail (EVENTS.md 1.5: an inconsistent log stops the
//! block). Each names the section it comes from.

use alloy_primitives::{Address, U256};

use crate::protocol::error::ConfigFault;
use crate::protocol::ids::{MarketId, Pos, Tick, TokenId, VersionNo};

/// A consistency check of EVENTS.md 4 or 7.6 that a book log failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Check {
    /// The market the log names was never listed.
    #[error("market {market_id} is not listed")]
    UnknownMarket {
        /// The market named.
        market_id: MarketId,
    },
    /// The version the log names does not exist (EVENTS.md 4.5, 4.7 to 4.12).
    #[error("market {market_id} has no version {version}")]
    UnknownVersion {
        /// The market.
        market_id: MarketId,
        /// The version named.
        version: VersionNo,
    },
    /// A listing's id is not the next one (EVENTS.md 4.1).
    #[error("market id {market_id} listed, {expected} expected")]
    MarketIdNotNext {
        /// The id logged.
        market_id: MarketId,
        /// The next id.
        expected: MarketId,
    },
    /// A config word without OLO_INDEXING 1.1's structure (EVENTS.md 4.1).
    #[error("config word: {fault}")]
    ConfigStructure {
        /// What is wrong with it.
        fault: ConfigFault,
    },
    /// A config word whose version or market id is not the log's (EVENTS.md 4.1, 4.4).
    #[error("config word names market {market_id} version {version}, not the log's")]
    ConfigIdentity {
        /// The market the word names.
        market_id: MarketId,
        /// The version the word names.
        version: VersionNo,
    },
    /// A listing's token ids are not the registry's (EVENTS.md 4.1; OLO_INDEXING 1.3).
    #[error(
        "token ids {base_id}/{quote_id}, the registry assigns {expected_base}/{expected_quote}"
    )]
    TokenIds {
        /// The base id in C.
        base_id: TokenId,
        /// The quote id in C.
        quote_id: TokenId,
        /// The registry's base id.
        expected_base: TokenId,
        /// The registry's quote id.
        expected_quote: TokenId,
    },
    /// A listing's fee below its floor (EVENTS.md 4.1; OLO_INDEXING 1.7).
    #[error("fee {fee_ppm} ppm below the floor {floor_ppm}")]
    BelowFeeFloor {
        /// The fee.
        fee_ppm: u32,
        /// The floor.
        floor_ppm: u32,
    },
    /// A listing's maker share other than its pair's (EVENTS.md 4.1; OLO_INDEXING 1.7).
    #[error("maker share {maker_bps} bps, the pair's is {share_bps}")]
    ShareNotPairs {
        /// The share in C.
        maker_bps: u32,
        /// The pair's, or the global one.
        share_bps: u32,
    },
    /// A `ProprietaryMarketListed` of a market not listed in its transaction (EVENTS.md 4.2).
    #[error("market {market_id} was not listed in this transaction")]
    NotListedInTransaction {
        /// The market.
        market_id: MarketId,
    },
    /// A `ProprietaryMarketListed` of a market without C's bit 170 (EVENTS.md 4.2).
    #[error("market {market_id} is not proprietary")]
    NotProprietary {
        /// The market.
        market_id: MarketId,
    },
    /// A second `ProprietaryMarketListed` (EVENTS.md 4.2).
    #[error("market {market_id} already has its proprietary lister")]
    ListerAlreadySet {
        /// The market.
        market_id: MarketId,
    },
    /// A proprietary market listed without its `ProprietaryMarketListed` in the transaction (EVENTS.md 7.6).
    #[error("proprietary market {market_id} listed without its ProprietaryMarketListed")]
    ProprietaryUnannounced {
        /// The market.
        market_id: MarketId,
    },
    /// A version that is not the market's next (EVENTS.md 4.4).
    #[error("version {version} logged, {expected} expected")]
    VersionNotNext {
        /// The version logged.
        version: VersionNo,
        /// The next version.
        expected: VersionNo,
    },
    /// A config word whose K is not the market's (EVENTS.md 4.4).
    #[error("config word's K is not market {market_id}'s")]
    ConfigKey {
        /// The market.
        market_id: MarketId,
    },
    /// A new version that changes not exactly one of the fee and the share (EVENTS.md 4.4).
    #[error("version {version} changes the fee and the share both or neither")]
    NotOneChange {
        /// The version.
        version: VersionNo,
    },
    /// An order rested in a version other than the market's current one (EVENTS.md 4.6, 4.9, 4.12).
    #[error("version {version} is not the current version {current}")]
    NotCurrentVersion {
        /// The version named.
        version: VersionNo,
        /// The market's current version.
        current: VersionNo,
    },
    /// An order placed on a position that holds a live order (EVENTS.md 4.6).
    #[error("position {pos} holds a live order")]
    PositionLive {
        /// The position.
        pos: Pos,
    },
    /// An event of an order that is not live (EVENTS.md 4.7 to 4.9, 4.11).
    #[error("position {pos} holds no live order")]
    PositionNotLive {
        /// The position.
        pos: Pos,
    },
    /// An order resting on a tick that is not a maker tick of its market (EVENTS.md 4.6; OLO_INDEXING 1.2).
    #[error("tick {tick} is not a maker tick of spacing {spacing}")]
    NotMakerTick {
        /// The tick.
        tick: Tick,
        /// The market's spacing.
        spacing: u32,
    },
    /// A stored amount worth less than the market's minQuote at its tick (EVENTS.md 4.6; OLO_INDEXING 1.2).
    #[error("{stored} base wei at tick {tick} are worth less than minQuote {min_quote}")]
    BelowMinQuote {
        /// The stored amount.
        stored: U256,
        /// The tick.
        tick: Tick,
        /// The market's minQuote.
        min_quote: U256,
    },
    /// A kept order (its tick and open amount, after fills) that stores nothing: a kept order is exempt from minQuote
    /// but its stored amount must be above 0 (EVENTS.md 4.9, 4.12; since v1-core 8ae05c4).
    #[error("a kept order at tick {tick} stores nothing")]
    KeptEmpty {
        /// The tick.
        tick: Tick,
    },
    /// A claim of an order with nothing unclaimed (EVENTS.md 4.7, 4.10).
    #[error("position {pos} has nothing unclaimed")]
    NothingUnclaimed {
        /// The position.
        pos: Pos,
    },
    /// A logged amount other than the state's (EVENTS.md 4.7: the unclaimed and the proceeds; 4.8: the open).
    #[error("{what}: {logged} logged, {expected} expected")]
    Amount {
        /// Which amount.
        what: &'static str,
        /// The amount logged.
        logged: U256,
        /// The state's.
        expected: U256,
    },
    /// A modify whose logged old tick is not the order's (EVENTS.md 4.9).
    #[error("old tick {logged} logged, the order's is {tick}")]
    OldTick {
        /// The tick logged.
        logged: Tick,
        /// The order's.
        tick: Tick,
    },
    /// An Ops MODIFY that keeps its order without fills to settle (EVENTS.md 4.10).
    #[error("position {pos} kept by a MODIFY without fills")]
    KeptWithoutFills {
        /// The position.
        pos: Pos,
    },
    /// An Ops header word an op uses that names no market's version (EVENTS.md 4.10; OLO_INDEXING 5.2).
    #[error("Ops header word {index} names no market version")]
    UnknownWord {
        /// The word's index.
        index: u8,
    },
    /// A token id that is not registered (EVENTS.md 4.10).
    #[error("token {token_id} is not registered")]
    UnknownToken {
        /// The id.
        token_id: TokenId,
    },
    /// A fee collection of a token the registry does not know: the book refuses `collectFees` of one with
    /// UnknownToken, so no such log exists (EVENTS.md 4.15; OLO_INDEXING 3).
    #[error("fees collected of {token}, a token the registry does not know")]
    UnregisteredToken {
        /// The token.
        token: Address,
    },
    /// A take's fill record that the order cannot take (EVENTS.md 4.11): not live, on the other side, another q, or
    /// more units than open.
    #[error("fill {sub_index}: {what}")]
    Fill {
        /// The record's index.
        sub_index: u32,
        /// What is wrong.
        what: &'static str,
    },
    /// A take's logged base, quote or fee other than its records' exact sum (EVENTS.md 4.11).
    #[error("take {what}: {logged} logged, {expected} summed")]
    TakeSum {
        /// Which amount.
        what: &'static str,
        /// The amount logged.
        logged: U256,
        /// The sum.
        expected: U256,
    },
    /// A batch call's `acted` that its kind does not allow on the slot (EVENTS.md 4.12; OLO_INDEXING 5.2).
    #[error("batch acted {acted:#06b} not allowed with live {live:#06b}, filled {filled:#06b}")]
    BatchActed {
        /// The indices acted on.
        acted: u8,
        /// The slot's live indices.
        live: u8,
        /// The slot's filled indices.
        filled: u8,
    },
    /// A batch call's words other than the expected ones (EVENTS.md 4.12).
    #[error("batch {what} word {logged:#x} logged, {expected:#x} expected")]
    BatchWord {
        /// Which word.
        what: &'static str,
        /// The word logged.
        logged: U256,
        /// The expected word.
        expected: U256,
    },
    /// A batch modify that rests a sub-order unchanged without fills (EVENTS.md 4.12).
    #[error("batch index {index} rested unchanged without fills")]
    BatchUnchanged {
        /// The index.
        index: u8,
    },
    /// A batch sub-order the state holds with less base than open (OLO_INDEXING 2: `base_i ≥ open_i`).
    #[error("batch index {index} has base below open")]
    BaseBelowOpen {
        /// The index.
        index: u8,
    },
    /// A batch call's split of its maker part that breaks EVENTS.md 4.12's call-level checks.
    #[error("batch maker part split breaks its sums")]
    SplitSums,
}
