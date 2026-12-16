//! Logs and their strict decoding by source (EVENTS.md 1.5, 3). A log is decoded only by the table of its emitter's
//! source; a topic 0 the table does not hold, or a failed check, is a decode error. A token `Transfer` that does not
//! decode is not an error: it is dropped (EVENTS.md 3.6).

mod book_admin;
mod book_orders;
mod broker;
mod router;
mod strategy;
#[cfg(test)]
mod tests;
mod token;

use alloy_primitives::{Address, B256, U256};

pub use book_admin::{
    Deposit, FeesCollected, Flash, MarketConfigSet, MarketListed, Pair, PoolWarmed,
    ProprietaryListerSet, ProprietaryMarketListed, Withdraw,
};
pub use book_orders::{BatchUpdated, Claimed, MakerLog, Ops, Take};
pub use broker::{BrokerCreated, CloneFlow, DelegateInflowSet, MarketPermission, Seat};
pub use router::Swept;
pub use strategy::{FlipLeg, PairWord, Policy, StrategyCreated, flip_leg, pair_word};
pub use token::{Transfer, decode_transfer};

use crate::protocol::error::DecodeError;
use crate::protocol::topics as t;

/// A log as the RPC returns it, with the position and transaction EVENTS.md 1.2 and 1.3 use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawLog {
    /// The emitter.
    pub address: Address,
    /// Topic 0 (the event's signature hash) and the indexed parameters.
    pub topics: Vec<B256>,
    /// The non-indexed parameters, ABI-encoded.
    pub data: Vec<u8>,
    /// The log's index in its block.
    pub log_index: u32,
    /// Its transaction.
    pub tx_hash: B256,
    /// Its transaction's index in the block.
    pub tx_index: u32,
}

/// A decoded log of the book: the 26 events of EVENTS.md 3.1.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BookEvent {
    /// An order rested (EVENTS.md 4.6).
    Placed(MakerLog),
    /// An order modified (4.9).
    Modified(MakerLog),
    /// An order cancelled (4.8).
    Cancelled(MakerLog),
    /// An order's fills paid (4.7).
    Claimed(Claimed),
    /// A multicall stream (4.10).
    Ops(Ops),
    /// A take (4.11).
    Take(Take),
    /// A batch slot's call (4.12).
    BatchUpdated(BatchUpdated),
    /// A listing (4.1).
    MarketListed(MarketListed),
    /// A proprietary listing's lister and policy (4.2).
    ProprietaryMarketListed(ProprietaryMarketListed),
    /// Who may list proprietary markets (4.3).
    ProprietaryListerSet(ProprietaryListerSet),
    /// A market's next version (4.4).
    MarketConfigSet(MarketConfigSet),
    /// Positions warmed (4.5).
    PoolWarmed(PoolWarmed),
    /// A deposit (4.14).
    Deposit(Deposit),
    /// A withdrawal (4.14).
    Withdraw(Withdraw),
    /// A pot or the native fees collected (4.15).
    FeesCollected(FeesCollected),
    /// A flash loan (4.14).
    Flash(Flash),
    /// The fee recipient (4.16).
    FeeRecipientSet(Address),
    /// The listing fee, native wei (4.16).
    ListingFeeSet(U256),
    /// The global fee floor, ppm (4.16).
    GlobalFeeFloorSet(u32),
    /// A pair's fee floor, ppm (4.16).
    PairFeeFloorSet(Pair, u32),
    /// A pair's fee floor lifted (4.16).
    PairFeeFloorLifted(Pair),
    /// The global maker share, bps (4.16).
    GlobalMakerShareSet(u32),
    /// A pair's maker share, bps (4.16).
    PairMakerShareSet(Pair, u32),
    /// A pair's maker share lifted (4.16).
    PairMakerShareLifted(Pair),
    /// An owner proposed; 0 withdraws a proposal (4.16).
    OwnerProposed(Address),
    /// The owner (4.16).
    OwnerSet(Address),
}

/// A decoded log of the router (EVENTS.md 3.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RouterEvent {
    /// A sweep (EVENTS.md 5.1).
    Swept(Swept),
}

/// A decoded log of a Broker clone (EVENTS.md 3.4, 5.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloneEvent {
    /// `Initialized(address indexed owner)`.
    Initialized {
        /// The owner.
        owner: Address,
    },
    /// `PausedSet(bool paused)`.
    PausedSet {
        /// Paused or not.
        paused: bool,
    },
    /// `DelegateAdded(address indexed who, uint256 seat)`.
    DelegateAdded {
        /// The delegate.
        who: Address,
        /// Its seat.
        seat: Seat,
    },
    /// `DelegateUpdated(address indexed who, bool allMarkets, uint16 actions, uint64 expiry)`.
    DelegateUpdated {
        /// The delegate.
        who: Address,
        /// Every market or the permitted ones.
        all_markets: bool,
        /// Its actions.
        actions: u16,
        /// Its expiry.
        expiry: u64,
    },
    /// `DelegateRetired(address indexed who, uint64 generation)`.
    DelegateRetired {
        /// The delegate.
        who: Address,
        /// The generation retired.
        generation: u64,
    },
    /// `MarketPermission(...)`.
    MarketPermission(MarketPermission),
    /// `DelegateInflowSet(...)`.
    DelegateInflowSet(DelegateInflowSet),
    /// `Deposited(address indexed actor, address indexed token, uint256 amount)`.
    Deposited(CloneFlow),
    /// `Withdrew(address indexed owner, address indexed token, uint256 amount)`.
    Withdrew(CloneFlow),
    /// `Rescued(address indexed owner, address indexed token, uint256 amount)`.
    Rescued(CloneFlow),
    /// `NoncesInvalidated(address indexed signer, uint256 next)`.
    NoncesInvalidated {
        /// The signer.
        signer: Address,
        /// Its next nonce.
        next: U256,
    },
}

/// A decoded log of a FlipStrategy (EVENTS.md 3.5, 5.6).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StrategyEvent {
    /// `Initialized(address indexed owner, address indexed broker)`.
    Initialized {
        /// The owner.
        owner: Address,
        /// The broker.
        broker: Address,
    },
    /// `PolicySet(policy)`.
    PolicySet(Policy),
    /// `PairSet(uint32 indexed pairId, uint256 pair)`: a pair hosted, amended, relocated or moved.
    PairSet {
        /// The pair.
        pair_id: u32,
        /// Its word.
        pair: PairWord,
    },
    /// `PairCancelled(uint32 indexed pairId, uint256 pair)`: a pair cancelled, both legs.
    PairCancelled {
        /// The pair.
        pair_id: u32,
        /// Its word, as it was.
        pair: PairWord,
    },
    /// `Flipped(address indexed caller, uint32 indexed pairId, uint256 leg)`: one leg of a pair grown.
    Flipped {
        /// Who called `flip`.
        caller: Address,
        /// The pair.
        pair_id: u32,
        /// The leg grown.
        leg: FlipLeg,
    },
}

/// The decoder of one event.
type Decoder<T> = fn(&RawLog) -> Result<T, DecodeError>;

/// One source's table: topic 0 and the decoder of its event.
type Table<T> = [(B256, Decoder<T>)];

/// Decodes a log by its source's table.
fn decode<T>(log: &RawLog, emitter: &'static str, table: &Table<T>) -> Result<T, DecodeError> {
    let topic0 = log.topics.first().copied();
    let (_, decoder) = table
        .iter()
        .find(|(topic, _)| Some(*topic) == topic0)
        .ok_or(DecodeError::UnknownTopic { emitter, topic0 })?;
    decoder(log)
}

const BOOK: [(B256, Decoder<BookEvent>); 26] = [
    (t::PLACED, book_orders::placed),
    (t::MODIFIED, book_orders::modified),
    (t::CANCELLED, book_orders::cancelled),
    (t::CLAIMED, book_orders::claimed),
    (t::OPS, book_orders::ops),
    (t::TAKE, book_orders::take),
    (t::BATCH_UPDATED, book_orders::batch_updated),
    (t::MARKET_LISTED, book_admin::market_listed),
    (
        t::PROPRIETARY_MARKET_LISTED,
        book_admin::proprietary_market_listed,
    ),
    (
        t::PROPRIETARY_LISTER_SET,
        book_admin::proprietary_lister_set,
    ),
    (t::MARKET_CONFIG_SET, book_admin::market_config_set),
    (t::POOL_WARMED, book_admin::pool_warmed),
    (t::DEPOSIT, book_admin::deposit),
    (t::WITHDRAW, book_admin::withdraw),
    (t::FEES_COLLECTED, book_admin::fees_collected),
    (t::FLASH, book_admin::flash),
    (t::FEE_RECIPIENT_SET, book_admin::fee_recipient_set),
    (t::LISTING_FEE_SET, book_admin::listing_fee_set),
    (t::GLOBAL_FEE_FLOOR_SET, book_admin::global_fee_floor_set),
    (t::PAIR_FEE_FLOOR_SET, book_admin::pair_fee_floor_set),
    (t::PAIR_FEE_FLOOR_LIFTED, book_admin::pair_fee_floor_lifted),
    (
        t::GLOBAL_MAKER_SHARE_SET,
        book_admin::global_maker_share_set,
    ),
    (t::PAIR_MAKER_SHARE_SET, book_admin::pair_maker_share_set),
    (
        t::PAIR_MAKER_SHARE_LIFTED,
        book_admin::pair_maker_share_lifted,
    ),
    (t::OWNER_PROPOSED, book_admin::owner_proposed),
    (t::OWNER_SET, book_admin::owner_set),
];

/// Decodes a log the book emitted (EVENTS.md 3.1).
pub fn decode_book(log: &RawLog) -> Result<BookEvent, DecodeError> {
    decode(log, "book", &BOOK)
}

/// Decodes a log the router emitted (EVENTS.md 3.2).
pub fn decode_router(log: &RawLog) -> Result<RouterEvent, DecodeError> {
    decode(
        log,
        "router",
        &[(t::SWEPT, |log| router::swept(log).map(RouterEvent::Swept))],
    )
}

/// Decodes a log the BrokerFactory emitted (EVENTS.md 3.4).
pub fn decode_broker_factory(log: &RawLog) -> Result<BrokerCreated, DecodeError> {
    decode(
        log,
        "brokerFactory",
        &[(t::BROKER_CREATED, broker::broker_created)],
    )
}

const CLONE: [(B256, Decoder<CloneEvent>); 11] = [
    (t::CLONE_INITIALIZED, broker::initialized),
    (t::PAUSED_SET, broker::paused_set),
    (t::DELEGATE_ADDED, broker::delegate_added),
    (t::DELEGATE_UPDATED, broker::delegate_updated),
    (t::DELEGATE_RETIRED, broker::delegate_retired),
    (t::MARKET_PERMISSION, broker::market_permission),
    (t::DELEGATE_INFLOW_SET, broker::delegate_inflow_set),
    (t::DEPOSITED, broker::deposited),
    (t::WITHDREW, broker::withdrew),
    (t::RESCUED, broker::rescued),
    (t::NONCES_INVALIDATED, broker::nonces_invalidated),
];

/// Decodes a log a registered Broker clone emitted (EVENTS.md 3.4).
pub fn decode_clone(log: &RawLog) -> Result<CloneEvent, DecodeError> {
    decode(log, "clone", &CLONE)
}

/// Decodes a log the FlipStrategyFactory emitted (EVENTS.md 3.5).
pub fn decode_flip_factory(log: &RawLog) -> Result<StrategyCreated, DecodeError> {
    decode(
        log,
        "flipFactory",
        &[(t::STRATEGY_CREATED, strategy::strategy_created)],
    )
}

/// Decodes a log a registered FlipStrategy emitted (EVENTS.md 3.5).
pub fn decode_strategy(log: &RawLog) -> Result<StrategyEvent, DecodeError> {
    decode(
        log,
        "strategy",
        &[
            (t::STRATEGY_INITIALIZED, strategy::initialized),
            (t::POLICY_SET, strategy::policy_set),
            (t::PAIR_SET, strategy::pair_set),
            (t::PAIR_CANCELLED, strategy::pair_cancelled),
            (t::FLIPPED, strategy::flipped),
        ],
    )
}

impl BookEvent {
    /// The event's name, as EVENTS.md 3.1 writes it.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Placed(_) => "Placed",
            Self::Modified(_) => "Modified",
            Self::Cancelled(_) => "Cancelled",
            Self::Claimed(_) => "Claimed",
            Self::Ops(_) => "Ops",
            Self::Take(_) => "Take",
            Self::BatchUpdated(_) => "BatchUpdated",
            Self::MarketListed(_) => "MarketListed",
            Self::ProprietaryMarketListed(_) => "ProprietaryMarketListed",
            Self::ProprietaryListerSet(_) => "ProprietaryListerSet",
            Self::MarketConfigSet(_) => "MarketConfigSet",
            Self::PoolWarmed(_) => "PoolWarmed",
            Self::Deposit(_) => "Deposit",
            Self::Withdraw(_) => "Withdraw",
            Self::FeesCollected(_) => "FeesCollected",
            Self::Flash(_) => "Flash",
            Self::FeeRecipientSet(_) => "FeeRecipientSet",
            Self::ListingFeeSet(_) => "ListingFeeSet",
            Self::GlobalFeeFloorSet(_) => "GlobalFeeFloorSet",
            Self::PairFeeFloorSet(..) => "PairFeeFloorSet",
            Self::PairFeeFloorLifted(_) => "PairFeeFloorLifted",
            Self::GlobalMakerShareSet(_) => "GlobalMakerShareSet",
            Self::PairMakerShareSet(..) => "PairMakerShareSet",
            Self::PairMakerShareLifted(_) => "PairMakerShareLifted",
            Self::OwnerProposed(_) => "OwnerProposed",
            Self::OwnerSet(_) => "OwnerSet",
        }
    }
}
