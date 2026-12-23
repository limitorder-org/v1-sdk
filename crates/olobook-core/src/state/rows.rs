//! The history rows a block writes (SCHEMA.md 4.1 `takes`, 4.2 `fills`, 4.3 `order_events`, 4.4
//! `broker_transfers`, `flips`, 4.6 `anomalies`, 4.7 `batch_updates`, 4.9 `flip_pair_events`; EVENTS.md 4, 5, 7), as
//! typed records: each the table's columns without `dep`, which the database adds (STATE.md 6.2).

use alloy_primitives::{Address, B256, U256};

use crate::protocol::batch_word::BatchKind;
use crate::protocol::ids::{MarketId, Pos, Slot, Tick, TokenId, VersionNo};

/// The rows of one block, each list in the order its logs and parts were applied.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HistoryRows {
    /// `takes`.
    pub takes: Vec<TakeRow>,
    /// `fills`.
    pub fills: Vec<FillRow>,
    /// `order_events`.
    pub order_events: Vec<OrderEventRow>,
    /// `batch_updates`.
    pub batch_updates: Vec<BatchUpdateRow>,
    /// `broker_transfers`.
    pub broker_transfers: Vec<BrokerTransferRow>,
    /// `flips`.
    pub flips: Vec<FlipRow>,
    /// `flip_pair_events`.
    pub flip_pair_events: Vec<FlipPairEventRow>,
    /// `anomalies`.
    pub anomalies: Vec<AnomalyRow>,
}

impl HistoryRows {
    /// Appends `more`'s rows to these.
    pub fn extend(&mut self, more: Self) {
        self.takes.extend(more.takes);
        self.fills.extend(more.fills);
        self.order_events.extend(more.order_events);
        self.batch_updates.extend(more.batch_updates);
        self.broker_transfers.extend(more.broker_transfers);
        self.flips.extend(more.flips);
        self.flip_pair_events.extend(more.flip_pair_events);
        self.anomalies.extend(more.anomalies);
    }
}

/// A row of `takes` (SCHEMA.md 4.1; EVENTS.md 4.11).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TakeRow {
    /// The block.
    pub block_number: u64,
    /// The `Take`'s log index.
    pub log_index: u32,
    /// The block's time, unix seconds.
    pub block_time: u64,
    /// The transaction.
    pub tx_hash: B256,
    /// The market.
    pub market_id: MarketId,
    /// The version filled.
    pub version: VersionNo,
    /// The taker as logged.
    pub taker: Address,
    /// The take's owner (EVENTS.md 7.2).
    pub owner: Address,
    /// `buyBase`.
    pub is_buy: bool,
    /// `baseAmount`.
    pub base: U256,
    /// The quote before the fee.
    pub quote: U256,
    /// The fee.
    pub fee: U256,
    /// The number of fill records.
    pub fill_count: u32,
    /// The tick of the first record's order.
    pub first_tick: Tick,
    /// The tick of the last record's order.
    pub last_tick: Tick,
    /// A router take's paying wallet (EVENTS.md 7.3).
    pub in_from: Option<Address>,
    /// A router take's delivery address.
    pub out_to: Option<Address>,
    /// Set exactly on router takes.
    pub flows_known: Option<bool>,
}

/// The order a fill or an order event names (SCHEMA.md 4.2, 4.3: `pos`, or `slot` and `idx`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum RowOrder {
    /// A pool position.
    Pool {
        /// The position.
        pos: Pos,
    },
    /// A batch sub-order.
    Batch {
        /// The slot.
        slot: Slot,
        /// The index.
        idx: u8,
    },
}

/// A row of `fills` (SCHEMA.md 4.2; EVENTS.md 4.11).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FillRow {
    /// The block.
    pub block_number: u64,
    /// The `Take`'s log index.
    pub log_index: u32,
    /// The record's index in the `Take`.
    pub sub_index: u32,
    /// The block's time, unix seconds.
    pub block_time: u64,
    /// The market.
    pub market_id: MarketId,
    /// The version.
    pub version: VersionNo,
    /// The order filled.
    pub order: RowOrder,
    /// Its incarnation.
    pub incarnation: u32,
    /// The position's maker or the slot's.
    pub maker: Address,
    /// `attr(maker)`.
    pub owner: Address,
    /// The maker order's side.
    pub is_bid: bool,
    /// The order's tick at the fill.
    pub tick: Tick,
    /// The record's q.
    pub q: u8,
    /// The units of `10^q` filled.
    pub units: u32,
    /// The order's open base wei after the fill.
    pub open_after: U256,
    /// Its unclaimed base wei after the fill.
    pub unclaimed_after: U256,
    /// Whether the maker's owner is the take's (EVENTS.md 7.2).
    pub self_trade: bool,
}

/// `order_events.kind` (SCHEMA.md 1.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrderEventKind {
    /// 0: a pool order's fills paid.
    Claim,
    /// 1: a pool order cancelled.
    Cancel,
    /// 2: a pool order modified.
    Modify,
    /// 10 to 14: a batch call's kind.
    Batch(BatchKind),
}

/// A row of `order_events` (SCHEMA.md 4.3; EVENTS.md 4.7 to 4.13).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrderEventRow {
    /// The block.
    pub block_number: u64,
    /// The log's index.
    pub log_index: u32,
    /// The op's index (Ops), the sub-order's (BatchUpdated), else 0.
    pub sub_index: u32,
    /// 0 or 1 (EVENTS.md 4.10, 4.12).
    pub seq: u8,
    /// The block's time, unix seconds.
    pub block_time: u64,
    /// The transaction.
    pub tx_hash: B256,
    /// The log index grouping one call's rows (EVENTS.md 4.13).
    pub call_log_index: u32,
    /// What happened.
    pub kind: OrderEventKind,
    /// The market.
    pub market_id: MarketId,
    /// The version.
    pub version: VersionNo,
    /// The order.
    pub order: RowOrder,
    /// The record's incarnation.
    pub incarnation: u32,
    /// The maker as logged.
    pub maker: Address,
    /// `attr(maker)`.
    pub owner: Address,
    /// The side before; `None`: no order before (a new record's row).
    pub is_bid_before: Option<bool>,
    /// The side after; `None`: no order after (ended).
    pub is_bid_after: Option<bool>,
    /// The tick before.
    pub tick_before: Option<Tick>,
    /// The tick after.
    pub tick_after: Option<Tick>,
    /// Open base wei before; 0 for a new record.
    pub open_before: U256,
    /// Open base wei after; 0 when ended.
    pub open_after: U256,
    /// Base wei of fills settled.
    pub filled_paid: U256,
    /// An ask's quote, a bid's base (of the side before).
    pub proceeds: U256,
    /// `feeDown` of the fills settled, quote.
    pub fee: U256,
    /// The rebate paid, quote.
    pub maker_part: U256,
    /// Open escrow returned, in the side before's escrow token.
    pub refund: U256,
    /// Escrow taken, in the side after's escrow token.
    pub escrow: U256,
    /// A kept batch bid's rounding given back, quote.
    pub give_back: U256,
}

/// A row of `batch_updates` (SCHEMA.md 4.7; EVENTS.md 4.12).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BatchUpdateRow {
    /// The block.
    pub block_number: u64,
    /// The `BatchUpdated`'s log index.
    pub log_index: u32,
    /// The block's time, unix seconds.
    pub block_time: u64,
    /// The transaction.
    pub tx_hash: B256,
    /// The market.
    pub market_id: MarketId,
    /// The version.
    pub version: VersionNo,
    /// The slot's maker.
    pub maker: Address,
    /// `attr(maker)`.
    pub owner: Address,
    /// The slot.
    pub slot: Slot,
    /// The call's kind.
    pub kind: BatchKind,
    /// The indices acted on.
    pub acted: u8,
    /// W as the state held it.
    pub word_before: U256,
    /// B as the state held it.
    pub set_before: U256,
    /// W', the event's word.
    pub word_after: U256,
    /// B', the event's set.
    pub set_after: U256,
    /// F, the call's settled fees.
    pub fee: U256,
    /// The call's one maker part, as the chain paid it.
    pub maker_part: U256,
}

/// A row of `broker_transfers` (SCHEMA.md 4.4; EVENTS.md 7.4).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrokerTransferRow {
    /// The block.
    pub block_number: u64,
    /// The Transfer's log index.
    pub log_index: u32,
    /// The block's time, unix seconds.
    pub block_time: u64,
    /// The transaction.
    pub tx_hash: B256,
    /// The clone.
    pub clone: Address,
    /// Its owner, the Transfer's counterparty.
    pub owner: Address,
    /// The token.
    pub token_id: TokenId,
    /// Into the book (a deposit) or out of it (a withdrawal).
    pub direction: TransferDirection,
    /// The Transfer's value.
    pub amount: U256,
    /// Whether every candidate call's caller is the clone.
    pub attributed: bool,
    /// Its value in the home market's quote token (ALGORITHMS.md 11.2); none when not valued in its transaction.
    pub value_quote: Option<U256>,
}

/// `broker_transfers.direction` (SCHEMA.md 1.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransferDirection {
    /// 0: owner → book.
    Deposit,
    /// 1: book → owner.
    Withdrawal,
}

/// A row of `flips` (SCHEMA.md 4.4; EVENTS.md 5.6).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlipRow {
    /// The block.
    pub block_number: u64,
    /// The `Flipped`'s log index: one row a leg grown (EVENTS.md 5.6).
    pub log_index: u32,
    /// The block's time, unix seconds.
    pub block_time: u64,
    /// The transaction.
    pub tx_hash: B256,
    /// The strategy.
    pub strategy: Address,
    /// Who called the flip.
    pub caller: Address,
    /// The pair.
    pub pair_id: u32,
    /// The market.
    pub market_id: MarketId,
    /// The leg's version: the market's current one.
    pub version: VersionNo,
    /// The version its fills were in (an older one: a move).
    pub from_version: VersionNo,
    /// The leg's position.
    pub leg_pos: Pos,
    /// Its record's incarnation.
    pub leg_incarnation: u32,
    /// Its tick.
    pub leg_tick: Tick,
    /// Its side.
    pub leg_is_bid: bool,
    /// The base wei it holds once grown, stored.
    pub leg_amount: U256,
    /// `leg_amount` less what the leg held before the flip (EVENTS.md 5.6).
    pub grown_by: U256,
    /// It raised its pair's `min(bid flips, ask flips)` (ALGORITHMS.md 11.4).
    pub round_trip: bool,
}

/// `flip_pair_events.kind` (SCHEMA.md 4.9; EVENTS.md 5.6).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PairEventKind {
    /// 0: a `PairSet` of a pair id not live in the strategy before it (`hostPairs`).
    Hosted,
    /// 1: any other `PairSet` of a live pair, its version not newer than the one it lives in (FlipStrategy logs only
    /// that version: `amendPair`, or `relocatePair` of a current-version pair).
    Updated,
    /// 2: a `PairSet` whose version is newer than the live pair's (a flip's move, or `relocatePair` of an older
    /// version's pair).
    Moved,
    /// 3: a `PairCancelled`.
    Cancelled,
}

/// A row of `flip_pair_events` (SCHEMA.md 4.9; EVENTS.md 5.6): one a `PairSet` or `PairCancelled` that passed its
/// checks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlipPairEventRow {
    /// The block.
    pub block_number: u64,
    /// The `PairSet`'s or `PairCancelled`'s log index.
    pub log_index: u32,
    /// The block's time, unix seconds.
    pub block_time: u64,
    /// The transaction.
    pub tx_hash: B256,
    /// The strategy.
    pub strategy: Address,
    /// Its clone, the legs' maker.
    pub clone: Address,
    /// The strategy's owner.
    pub owner: Address,
    /// The pair.
    pub pair_id: u32,
    /// Which event, and what it did to the pair.
    pub kind: PairEventKind,
    /// The word's market.
    pub market_id: MarketId,
    /// The word's version.
    pub version: VersionNo,
    /// The word's bid position.
    pub bid_pos: Pos,
    /// The word's ask position.
    pub ask_pos: Pos,
    /// The word's bid tick.
    pub bid_tick: Tick,
    /// The word's ask tick.
    pub ask_tick: Tick,
    /// The bid leg's open base wei: after a `PairSet`, just before its cancel for a `PairCancelled`; 0 for an empty
    /// leg.
    pub bid_amount: U256,
    /// The ask leg's, the same way.
    pub ask_amount: U256,
}

/// A row of `anomalies` (SCHEMA.md 4.6; EVENTS.md 1.5): a periphery log that failed to decode or a check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnomalyRow {
    /// The block.
    pub block_number: u64,
    /// The log's index.
    pub log_index: u32,
    /// The block's time, unix seconds.
    pub block_time: u64,
    /// The transaction.
    pub tx_hash: B256,
    /// The log's emitter.
    pub emitter: Address,
    /// The failed check.
    pub kind: AnomalyKind,
    /// The decoded fields and what was expected, as `(name, value)` pairs in order.
    pub detail: Vec<(&'static str, String)>,
}

/// The check a periphery log failed (SCHEMA.md 4.6 `anomalies.kind`; EVENTS.md 5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnomalyKind {
    /// It does not decode (EVENTS.md 1.5).
    Decode,
    /// A creation or initialization that does not match the transaction prologue's registration (EVENTS.md 5.3,
    /// 5.5; 5.4 and 5.6 `Initialized`).
    RegistrationMismatch,
    /// A delegate event of a seat the clone does not have (EVENTS.md 5.4).
    SeatMissing,
    /// A retirement of another generation than the seat's (EVENTS.md 5.4).
    GenerationMismatch,
    /// A delegate's inflow above what it had left (EVENTS.md 5.4).
    InflowAboveRemaining,
    /// A `Flipped` whose leg is no live pair's, or no order the clone rested in the transaction (EVENTS.md 5.6).
    FlipLegMismatch,
    /// A `PairSet` or `PairCancelled` that fails its checks (EVENTS.md 5.6).
    PairMismatch,
}

impl AnomalyKind {
    /// The text of `anomalies.kind`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Decode => "decode",
            Self::RegistrationMismatch => "registration_mismatch",
            Self::SeatMissing => "seat_missing",
            Self::GenerationMismatch => "generation_mismatch",
            Self::InflowAboveRemaining => "inflow_above_remaining",
            Self::FlipLegMismatch => "flip_leg_mismatch",
            Self::PairMismatch => "pair_mismatch",
        }
    }
}
