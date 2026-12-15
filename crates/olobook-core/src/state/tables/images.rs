//! Each memory entity as the rows it is in the current-state tables (STATE.md 1: one state, three forms; 6.1: every
//! row a block can write is the image of a memory entity), and back.

use alloy_primitives::{Address, U256};

use crate::protocol::ids::{MarketId, Ordinal, TokenId};
use crate::state::deployment::{PairKey, PositionKey, SlotKey, VersionKey};
use crate::state::encoding::{Encode, encode};
use crate::state::tables::Table;
use crate::state::tables::rows::{
    AccountRow, BatchOrderRow, BatchSlotRow, BindingRow, DelegateRow, FeePotRow, HostingRow,
    HourlyRow, MarketRow, PairDefaultRow, PoolOrderRow, TokenRow, VersionRow, WarmRangeRow,
};
use crate::state::types::{
    Account, BatchOrder, BatchSlot, BindingKey, BookSettings, Broker, Decimal, Delegate, FillRef,
    FlipPair, FlipPairKey, FlipStrategy, HostingTotal, Market, PairDefaults, PoolOrder,
    SvtReference, Token, Version, WarmRange,
};

/// One physical row: its table, the encoding of its primary key, its encoding (STATE.md 6.2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PhysicalRow {
    pub(crate) table: Table,
    pub(crate) key: Vec<u8>,
    pub(crate) row: Vec<u8>,
}

fn row(table: Table, key: &impl Encode, row: &impl Encode) -> PhysicalRow {
    PhysicalRow {
        table,
        key: encode(key),
        row: encode(row),
    }
}

/// Splits an ordinal into the block, log index and sub index columns.
fn columns(at: Option<Ordinal>) -> (Option<u64>, Option<u32>, Option<u32>) {
    (
        at.map(|at| at.block),
        at.map(|at| at.log_index),
        at.map(|at| at.sub_index),
    )
}

fn ordinal(block: Option<u64>, log_index: Option<u32>, sub_index: Option<u32>) -> Option<Ordinal> {
    Some(Ordinal {
        block: block?,
        log_index: log_index?,
        sub_index: sub_index?,
    })
}

pub(crate) fn settings_rows(settings: &BookSettings) -> Vec<PhysicalRow> {
    vec![row(Table::BookSettings, &(), settings)]
}

pub(crate) fn pair_row((token0, token1): PairKey, d: &PairDefaults) -> PairDefaultRow {
    PairDefaultRow {
        token0,
        token1,
        floor_ppm: d.floor_ppm,
        floor_set: d.floor_set,
        maker_bps: d.maker_bps,
        share_set: d.share_set,
    }
}

pub(crate) fn pair_rows(key: PairKey, d: &PairDefaults) -> Vec<PhysicalRow> {
    vec![row(Table::PairDefaults, &key, &pair_row(key, d))]
}

pub(crate) fn token_row(token_id: TokenId, t: &Token) -> TokenRow {
    TokenRow {
        token_id,
        address: t.address,
        symbol: t.symbol.clone(),
        name: t.name.clone(),
        decimals: t.decimals,
        registered_block: t.registered_block,
        metadata_block: t.metadata_block,
    }
}

pub(crate) fn token_rows(id: TokenId, t: &Token) -> Vec<PhysicalRow> {
    vec![row(Table::Tokens, &id, &token_row(id, t))]
}

pub(crate) fn market_row(m: &Market) -> MarketRow {
    MarketRow {
        market_id: m.market_id,
        key: m.key,
        base_id: m.base_id,
        quote_id: m.quote_id,
        spacing: m.spacing,
        min_quote: m.min_quote,
        proprietary: m.proprietary,
        proprietary_lister: m.proprietary_lister,
        proprietary_policy: m.proprietary_policy,
        current_version: m.current_version,
        listing_fee_paid: m.listing_fee_paid,
        listed_block: m.listed.block,
        listed_log_index: m.listed.log_index,
        listed_tx: m.listed_tx,
        listed_time: m.listed_time,
    }
}

pub(crate) fn market_rows(id: MarketId, m: &Market) -> Vec<PhysicalRow> {
    vec![row(Table::Markets, &id, &market_row(m))]
}

pub(crate) fn version_row((market_id, version): VersionKey, v: &Version) -> VersionRow {
    VersionRow {
        market_id,
        version,
        fee_ppm: v.fee_ppm,
        maker_bps: v.maker_bps,
        cause: v.cause,
        block_number: v.made.block,
        log_index: v.made.log_index,
        tx_hash: v.made_tx,
        block_time: v.made_time,
    }
}

pub(crate) fn version_rows(key: VersionKey, v: &Version) -> Vec<PhysicalRow> {
    vec![row(Table::MarketVersions, &key, &version_row(key, v))]
}

pub(crate) fn warm_row((market_id, version): VersionKey, r: &WarmRange) -> WarmRangeRow {
    WarmRangeRow {
        market_id,
        version,
        from_pos: r.from,
        n: r.n,
        block_number: r.made.block,
        log_index: r.made.log_index,
    }
}

pub(crate) fn warm_rows(key: VersionKey, ranges: &[WarmRange]) -> Vec<PhysicalRow> {
    ranges
        .iter()
        .map(|r| {
            let image = warm_row(key, r);
            let pk = (
                image.market_id,
                image.version,
                image.from_pos,
                image.block_number,
                image.log_index,
            );
            row(Table::WarmRanges, &pk, &image)
        })
        .collect()
}

pub(crate) fn pool_row((market_id, version, pos): PositionKey, r: &PoolOrder) -> PoolOrderRow {
    let (queue_block, queue_log_index, queue_sub_index) = columns(r.queue);
    let (last_fill_block, last_fill_log_index, last_fill_sub_index) =
        columns(r.last_fill.map(|f| f.ordinal));
    PoolOrderRow {
        market_id,
        version,
        pos,
        incarnation: r.incarnation,
        maker: r.maker,
        owner: r.owner,
        is_bid: r.is_bid,
        tick: r.tick,
        q: r.q,
        placed_tick: r.placed_tick,
        placed_amount: r.placed_amount,
        open: r.open,
        unclaimed: r.unclaimed,
        filled_total: r.filled_total,
        claimed_total: r.claimed_total,
        proceeds_base_total: r.proceeds_base_total,
        proceeds_quote_total: r.proceeds_quote_total,
        refunded_base_total: r.refunded_base_total,
        refunded_quote_total: r.refunded_quote_total,
        maker_part_total: r.maker_part_total,
        status: r.status,
        modifications: r.modifications,
        queue_block,
        queue_log_index,
        queue_sub_index,
        crossing: r.crossing,
        svt_best_tick: r.svt.as_ref().map(|s| s.best_tick),
        svt_walk_base: r.svt.as_ref().map(|s| s.walk_base),
        svt_walk_quote_num: r.svt.as_ref().map(|s| s.walk_quote.num.clone()),
        svt_walk_quote_exp: r.svt.as_ref().map(|s| s.walk_quote.exp),
        created_block: r.created.block,
        created_log_index: r.created.log_index,
        created_sub_index: r.created.sub_index,
        created_tx: r.created_tx,
        created_time: r.created_time,
        closed_block: r.closed.map(|(at, _)| at.block),
        closed_log_index: r.closed.map(|(at, _)| at.log_index),
        closed_time: r.closed.map(|(_, time)| time),
        last_fill_block,
        last_fill_log_index,
        last_fill_sub_index,
        last_fill_time: r.last_fill.map(|f| f.time),
        last_fill_tx: r.last_fill.map(|f| f.tx),
    }
}

/// A `pool_orders` row as its record and key; `None` for a row whose nullable column groups are half null.
pub(crate) fn pool_record(row: &PoolOrderRow) -> Option<(PositionKey, PoolOrder)> {
    let svt = match (
        row.svt_best_tick,
        row.svt_walk_base,
        &row.svt_walk_quote_num,
        row.svt_walk_quote_exp,
    ) {
        (Some(best_tick), Some(walk_base), Some(num), Some(exp)) => Some(SvtReference {
            best_tick,
            walk_base,
            walk_quote: Decimal {
                num: num.clone(),
                exp,
            },
        }),
        (None, None, None, None) => None,
        _ => return None,
    };
    let record = PoolOrder {
        pos: row.pos,
        incarnation: row.incarnation,
        maker: row.maker,
        owner: row.owner,
        is_bid: row.is_bid,
        tick: row.tick,
        q: row.q,
        placed_tick: row.placed_tick,
        placed_amount: row.placed_amount,
        open: row.open,
        unclaimed: row.unclaimed,
        filled_total: row.filled_total,
        claimed_total: row.claimed_total,
        proceeds_base_total: row.proceeds_base_total,
        proceeds_quote_total: row.proceeds_quote_total,
        refunded_base_total: row.refunded_base_total,
        refunded_quote_total: row.refunded_quote_total,
        maker_part_total: row.maker_part_total,
        status: row.status,
        modifications: row.modifications,
        queue: ordinal(row.queue_block, row.queue_log_index, row.queue_sub_index),
        crossing: row.crossing,
        svt,
        last_fill: last_fill(
            row.last_fill_block,
            row.last_fill_log_index,
            row.last_fill_sub_index,
            row.last_fill_time,
            row.last_fill_tx,
        ),
        created: Ordinal {
            block: row.created_block,
            log_index: row.created_log_index,
            sub_index: row.created_sub_index,
        },
        created_tx: row.created_tx,
        created_time: row.created_time,
        closed: closed(row.closed_block, row.closed_log_index, row.closed_time),
    };
    Some(((row.market_id, row.version, row.pos), record))
}

fn last_fill(
    block: Option<u64>,
    log_index: Option<u32>,
    sub_index: Option<u32>,
    time: Option<u64>,
    tx: Option<alloy_primitives::B256>,
) -> Option<FillRef> {
    Some(FillRef {
        ordinal: ordinal(block, log_index, sub_index)?,
        time: time?,
        tx: tx?,
    })
}

fn closed(block: Option<u64>, log_index: Option<u32>, time: Option<u64>) -> Option<(Ordinal, u64)> {
    Some((ordinal(block, log_index, Some(0))?, time?))
}

pub(crate) fn position_rows(key: PositionKey, r: &PoolOrder) -> Vec<PhysicalRow> {
    let image = pool_row(key, r);
    let pk = (key.0, key.1, key.2, r.incarnation);
    vec![row(Table::PoolOrders, &pk, &image)]
}

pub(crate) fn slot_row((market_id, version, maker, slot): SlotKey, s: &BatchSlot) -> BatchSlotRow {
    BatchSlotRow {
        market_id,
        version,
        maker,
        slot,
        word: s.word,
        set: s.set,
        update_count: s.update_count,
    }
}

pub(crate) fn batch_row(
    (market_id, version, maker, slot): SlotKey,
    o: &BatchOrder,
) -> BatchOrderRow {
    let (queue_block, queue_log_index, queue_sub_index) = columns(o.queue);
    let (last_fill_block, last_fill_log_index, last_fill_sub_index) =
        columns(o.last_fill.map(|f| f.ordinal));
    BatchOrderRow {
        market_id,
        version,
        maker,
        slot,
        idx: o.idx,
        incarnation: o.incarnation,
        owner: o.owner,
        is_bid: o.is_bid,
        tick: o.tick,
        q: o.q,
        placed_tick: o.placed_tick,
        placed_amount: o.placed_amount,
        open: o.open,
        unclaimed: o.unclaimed,
        filled_total: o.filled_total,
        claimed_total: o.claimed_total,
        proceeds_base_total: o.proceeds_base_total,
        proceeds_quote_total: o.proceeds_quote_total,
        refunded_base_total: o.refunded_base_total,
        refunded_quote_total: o.refunded_quote_total,
        maker_part_total: o.maker_part_total,
        status: o.status,
        modifications: o.modifications,
        queue_block,
        queue_log_index,
        queue_sub_index,
        crossing: o.crossing,
        created_block: o.created.block,
        created_log_index: o.created.log_index,
        created_tx: o.created_tx,
        created_time: o.created_time,
        closed_block: o.closed.map(|(at, _)| at.block),
        closed_log_index: o.closed.map(|(at, _)| at.log_index),
        closed_time: o.closed.map(|(_, time)| time),
        last_fill_block,
        last_fill_log_index,
        last_fill_sub_index,
        last_fill_time: o.last_fill.map(|f| f.time),
        last_fill_tx: o.last_fill.map(|f| f.tx),
    }
}

/// A `batch_orders` row as its record: its created sub_index is its index (EVENTS.md 1.2).
pub(crate) fn batch_record(row: &BatchOrderRow) -> BatchOrder {
    BatchOrder {
        idx: row.idx,
        incarnation: row.incarnation,
        owner: row.owner,
        is_bid: row.is_bid,
        tick: row.tick,
        q: row.q,
        placed_tick: row.placed_tick,
        placed_amount: row.placed_amount,
        open: row.open,
        unclaimed: row.unclaimed,
        filled_total: row.filled_total,
        claimed_total: row.claimed_total,
        proceeds_base_total: row.proceeds_base_total,
        proceeds_quote_total: row.proceeds_quote_total,
        refunded_base_total: row.refunded_base_total,
        refunded_quote_total: row.refunded_quote_total,
        maker_part_total: row.maker_part_total,
        status: row.status,
        modifications: row.modifications,
        queue: ordinal(row.queue_block, row.queue_log_index, row.queue_sub_index),
        crossing: row.crossing,
        last_fill: last_fill(
            row.last_fill_block,
            row.last_fill_log_index,
            row.last_fill_sub_index,
            row.last_fill_time,
            row.last_fill_tx,
        ),
        created: Ordinal {
            block: row.created_block,
            log_index: row.created_log_index,
            sub_index: u32::from(row.idx),
        },
        created_tx: row.created_tx,
        created_time: row.created_time,
        closed: closed(row.closed_block, row.closed_log_index, row.closed_time),
    }
}

/// A batch record's row; its primary key `(market_id, version, maker, slot, idx, incarnation)` (SCHEMA.md 3.6).
pub(crate) fn batch_order_row(key: SlotKey, order: &BatchOrder) -> PhysicalRow {
    let pk = (key.0, key.1, key.2, key.3, order.idx, order.incarnation);
    row(Table::BatchOrders, &pk, &batch_row(key, order))
}

pub(crate) fn slot_rows(key: SlotKey, s: &BatchSlot) -> Vec<PhysicalRow> {
    let mut rows = vec![row(Table::BatchSlots, &key, &slot_row(key, s))];
    rows.extend(s.orders.iter().flatten().map(|o| batch_order_row(key, o)));
    rows
}

pub(crate) fn pot_rows(token_id: TokenId, amount: &U256) -> Vec<PhysicalRow> {
    vec![row(
        Table::FeePots,
        &token_id,
        &FeePotRow {
            token_id,
            amount: *amount,
        },
    )]
}

pub(crate) fn broker_rows(clone: Address, b: &Broker) -> Vec<PhysicalRow> {
    vec![row(Table::Brokers, &clone, b)]
}

pub(crate) fn delegate_row((clone, who): (Address, Address), d: &Delegate) -> DelegateRow {
    DelegateRow {
        clone,
        who,
        generation: d.generation,
        expiry: d.expiry,
        actions: d.actions,
        all_markets: d.all_markets,
        retired: d.retired,
        market_permissions: d.market_permissions.clone(),
        inflow: d.inflow.clone(),
    }
}

pub(crate) fn delegate_rows(key: (Address, Address), d: &Delegate) -> Vec<PhysicalRow> {
    vec![row(Table::BrokerDelegates, &key, &delegate_row(key, d))]
}

pub(crate) fn strategy_rows(strategy: Address, s: &FlipStrategy) -> Vec<PhysicalRow> {
    vec![row(Table::FlipStrategies, &strategy, s)]
}

/// A `flip_pairs` row: the pair's fields in DDL order (SCHEMA.md 3.9).
pub(crate) fn flip_pair_rows(key: FlipPairKey, pair: &FlipPair) -> Vec<PhysicalRow> {
    vec![row(Table::FlipPairs, &key, pair)]
}

/// A binding as its `flip_leg_bindings` row (SCHEMA.md 3.9).
pub(crate) fn binding_row(
    (strategy, market_id, version, pos): BindingKey,
    pair_id: u32,
) -> BindingRow {
    BindingRow {
        strategy,
        market_id,
        version,
        pos,
        pair_id,
    }
}

pub(crate) fn binding_rows(key: BindingKey, pair_id: &u32) -> Vec<PhysicalRow> {
    vec![row(
        Table::FlipLegBindings,
        &key,
        &binding_row(key, *pair_id),
    )]
}

pub(crate) fn account_row((owner, token_id): (Address, TokenId), a: &Account) -> AccountRow {
    AccountRow {
        owner,
        token_id,
        balance: a.balance,
        read_block: a.read_block,
        touched_block: a.touched_block,
    }
}

pub(crate) fn account_rows(key: (Address, TokenId), a: &Account) -> Vec<PhysicalRow> {
    vec![row(Table::BookAccounts, &key, &account_row(key, a))]
}

pub(crate) fn hourly_rows(key: (Address, MarketId, u64), value: &U256) -> Vec<PhysicalRow> {
    let image = HourlyRow {
        owner: key.0,
        market_id: key.1,
        hour: key.2,
        value: *value,
    };
    vec![row(Table::WalletHourly, &key, &image)]
}

pub(crate) fn hosting_row((clone, token_id): (Address, TokenId), h: &HostingTotal) -> HostingRow {
    HostingRow {
        clone,
        token_id,
        deposited: h.deposited,
        withdrawn: h.withdrawn,
        deposited_value: h.deposited_value,
        withdrawn_value: h.withdrawn_value,
    }
}

pub(crate) fn hosting_rows(key: (Address, TokenId), h: &HostingTotal) -> Vec<PhysicalRow> {
    vec![row(Table::HostingTotals, &key, &hosting_row(key, h))]
}
