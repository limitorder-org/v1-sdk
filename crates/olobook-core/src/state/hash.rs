//! The state hashes (STATE.md 9.1): each the sum modulo 2^256 of the terms `keccak256(tag u8 | key | value)` of its
//! entities, read as big-endian integers, so a write changes it in constant time: the entity's old terms out, its
//! new terms in. The book hash sums tags 0 to 9, what the chain itself holds; the full hash every tag.

use alloy_primitives::{Address, U256, keccak256};

use crate::protocol::amount::units_of;
use crate::protocol::error::UnitsError;
use crate::protocol::ids::{MarketId, Ordinal, TokenId};
use crate::protocol::position_word;
use crate::state::encoding::Encode;
use crate::state::types::{
    Account, BatchSlot, BindingKey, BookSettings, Broker, Delegate, FlipPair, FlipPairKey,
    FlipStrategy, HostingTotal, Market, PairDefaults, PoolOrder, Token, Version, WarmRange,
    WindowTake,
};

/// The two hashes of a state (STATE.md 9.1).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StateHashes {
    /// The book hash: tags 0 to 9. A thick SDK checks it.
    pub book: U256,
    /// The full hash: every tag. A follower checks it.
    pub full: U256,
}

impl StateHashes {
    /// Replaces an entity's old terms with its new ones. The hashes are sums modulo 2^256 (STATE.md 9.1): wrapping is
    /// the arithmetic they are defined in, not an overflow.
    pub(crate) fn replace(&mut self, old: Terms, new: Terms) {
        self.book = self.book.wrapping_sub(old.book).wrapping_add(new.book);
        self.full = self
            .full
            .wrapping_sub(old.book)
            .wrapping_sub(old.full_only)
            .wrapping_add(new.book)
            .wrapping_add(new.full_only);
    }
}

/// One entity's terms, split by the hashes they go into.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Terms {
    /// The terms of tags 0 to 9: in both hashes.
    book: U256,
    /// The terms of tags 20 to 35: in the full hash only.
    full_only: U256,
}

/// The tags of STATE.md 9.1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tag {
    Settings,
    PairDefault,
    Token,
    Market,
    Version,
    WarmRanges,
    WrittenPosition,
    SlotWords,
    FeePot,
    NativeFees,
    PoolRecord,
    BatchSlot,
    Broker,
    Delegate,
    Strategy,
    WindowTake,
    HostingTotal,
    WindowBefore,
    MarketListing,
    VersionMaking,
    TokenRegistration,
    WarmRangesMaking,
    Hourly,
    Account,
    FlipPair,
    LegBinding,
}

impl Tag {
    fn code(self) -> u8 {
        match self {
            Self::Settings => 0,
            Self::PairDefault => 1,
            Self::Token => 2,
            Self::Market => 3,
            Self::Version => 4,
            Self::WarmRanges => 5,
            Self::WrittenPosition => 6,
            Self::SlotWords => 7,
            Self::FeePot => 8,
            Self::NativeFees => 9,
            Self::PoolRecord => 20,
            Self::BatchSlot => 21,
            Self::Broker => 22,
            Self::Delegate => 23,
            Self::Strategy => 24,
            Self::WindowTake => 25,
            Self::HostingTotal => 26,
            Self::WindowBefore => 27,
            Self::MarketListing => 28,
            Self::VersionMaking => 29,
            Self::TokenRegistration => 30,
            Self::WarmRangesMaking => 31,
            Self::Hourly => 32,
            Self::Account => 33,
            Self::FlipPair => 34,
            Self::LegBinding => 35,
        }
    }
}

impl Terms {
    /// These terms and `keccak256(tag | key | value)`.
    fn with(mut self, tag: Tag, key: &impl Encode, value: &impl Encode) -> Self {
        let code = tag.code();
        let mut bytes = vec![code];
        key.encode_to(&mut bytes);
        value.encode_to(&mut bytes);
        let term = U256::from_be_bytes(keccak256(&bytes).0);
        // Sums modulo 2^256 (STATE.md 9.1).
        if code <= 9 {
            self.book = self.book.wrapping_add(term);
        } else {
            self.full_only = self.full_only.wrapping_add(term);
        }
        self
    }
}

/// Tags 0 and 9: the settings without `native_fees`, and `native_fees`.
pub(crate) fn settings_terms(settings: &BookSettings) -> Terms {
    let book = (
        settings.owner,
        settings.pending_owner,
        settings.fee_recipient,
        settings.listing_fee,
        settings.global_fee_floor_ppm,
        settings.global_maker_bps,
    );
    Terms::default().with(Tag::Settings, &(), &book).with(
        Tag::NativeFees,
        &(),
        &settings.native_fees,
    )
}

/// Tag 1.
pub(crate) fn pair_terms(pair: (Address, Address), defaults: &PairDefaults) -> Terms {
    Terms::default().with(Tag::PairDefault, &pair, defaults)
}

/// Tags 2 and 30.
pub(crate) fn token_terms(id: TokenId, token: &Token) -> Terms {
    Terms::default().with(Tag::Token, &id, &token.address).with(
        Tag::TokenRegistration,
        &id,
        &token.registered_block,
    )
}

/// Tags 3 and 28.
pub(crate) fn market_terms(market: &Market) -> Terms {
    let book = (
        market.key,
        market.base_id,
        market.quote_id,
        market.spacing,
        market.min_quote,
        market.proprietary,
        market.current_version,
    );
    let listing = (
        market.proprietary_lister,
        market.proprietary_policy,
        market.listing_fee_paid,
        market.listed,
        market.listed_tx,
        market.listed_time,
    );
    Terms::default()
        .with(Tag::Market, &market.market_id, &book)
        .with(Tag::MarketListing, &market.market_id, &listing)
}

/// Tags 4 and 29.
pub(crate) fn version_terms(key: impl Encode, version: &Version) -> Terms {
    let book = (version.fee_ppm, version.maker_bps);
    let making = (
        version.cause,
        version.made,
        version.made_tx,
        version.made_time,
    );
    Terms::default()
        .with(Tag::Version, &key, &book)
        .with(Tag::VersionMaking, &key, &making)
}

/// Tags 5 and 31 of a version's warm ranges, in the list's order. An empty list has no terms: it does not exist
/// (STATE.md 6.1).
pub(crate) fn warm_terms(key: impl Encode, ranges: &[WarmRange]) -> Terms {
    if ranges.is_empty() {
        return Terms::default();
    }
    let spans: Vec<(u32, u64)> = ranges.iter().map(|range| (range.from, range.n)).collect();
    let made: Vec<Ordinal> = ranges.iter().map(|range| range.made).collect();
    Terms::default()
        .with(Tag::WarmRanges, &key, &spans)
        .with(Tag::WarmRangesMaking, &key, &made)
}

/// Tags 6 and 20 of a position's record. A record whose amounts are no order's cannot be hashed: an error.
pub(crate) fn position_terms(key: impl Encode, record: &PoolOrder) -> Result<Terms, UnitsError> {
    Ok(Terms::default()
        .with(Tag::WrittenPosition, &key, &chain_word(record)?)
        .with(Tag::PoolRecord, &key, record))
}

/// Tags 7 and 21 of a batch slot.
pub(crate) fn slot_terms(key: impl Encode, slot: &BatchSlot) -> Terms {
    Terms::default()
        .with(Tag::SlotWords, &key, &(slot.word, slot.set))
        .with(Tag::BatchSlot, &key, slot)
}

/// Tag 8.
pub(crate) fn pot_terms(id: TokenId, pot: &U256) -> Terms {
    Terms::default().with(Tag::FeePot, &id, pot)
}

/// Tag 22.
pub(crate) fn broker_terms(clone: Address, broker: &Broker) -> Terms {
    Terms::default().with(Tag::Broker, &clone, broker)
}

/// Tag 23.
pub(crate) fn delegate_terms(key: (Address, Address), delegate: &Delegate) -> Terms {
    Terms::default().with(Tag::Delegate, &key, delegate)
}

/// Tag 24.
pub(crate) fn strategy_terms(strategy: Address, value: &FlipStrategy) -> Terms {
    Terms::default().with(Tag::Strategy, &strategy, value)
}

/// Tag 34: a live flip pair.
pub(crate) fn flip_pair_terms(key: FlipPairKey, pair: &FlipPair) -> Terms {
    Terms::default().with(Tag::FlipPair, &key, pair)
}

/// Tag 35: a leg binding, its pair id.
pub(crate) fn binding_terms(key: BindingKey, pair_id: &u32) -> Terms {
    Terms::default().with(Tag::LegBinding, &key, pair_id)
}

/// Tag 26.
pub(crate) fn hosting_terms(key: (Address, TokenId), total: &HostingTotal) -> Terms {
    Terms::default().with(Tag::HostingTotal, &key, total)
}

/// Tag 32.
pub(crate) fn hourly_terms(key: (Address, MarketId, u64), value: &U256) -> Terms {
    Terms::default().with(Tag::Hourly, &key, value)
}

/// Tag 33: an account's `touched_block`.
pub(crate) fn account_terms(key: (Address, TokenId), account: &Account) -> Terms {
    Terms::default().with(Tag::Account, &key, &account.touched_block)
}

/// Tag 25: one take of a market's window.
pub(crate) fn window_take_terms(market: MarketId, take: &WindowTake) -> Terms {
    Terms::default().with(Tag::WindowTake, &(market, take.ordinal), take)
}

/// Tag 27: a window's `before`.
pub(crate) fn window_before_terms(market: MarketId, before: &WindowTake) -> Terms {
    Terms::default().with(Tag::WindowBefore, &market, before)
}

/// The position's word as the chain holds it (OLO_INDEXING 2, 5.1): live while the record is (open or unclaimed
/// units; SCHEMA.md 3.5's statuses 0 to 2), dead once it ended. Its owner field is the record's `maker` as logged
/// (STATE.md 9.1, tag 6).
pub(crate) fn chain_word(record: &PoolOrder) -> Result<U256, UnitsError> {
    if record.status.is_ended() {
        return Ok(position_word::dead(record.is_bid, record.maker));
    }
    position_word::live(
        record.tick,
        record.q,
        units_of(record.open, record.q)?,
        units_of(record.unclaimed, record.q)?,
        record.is_bid,
        record.maker,
    )
}
