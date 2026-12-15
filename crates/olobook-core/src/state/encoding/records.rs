//! The canonical encoding of the state's identities and records (STATE.md 8.1): a newtype as its integer, an enum
//! as its SCHEMA.md 1.3 code, a struct as its fields in the order STATE.md 2 declares them.

use crate::protocol::ids::{MarketId, Ordinal, Pos, Slot, Tick, TokenId, VersionNo};
use crate::state::encoding::{Decode, Encode, Reader};
use crate::state::error::CanonicalError;
use crate::state::types::{
    Account, BatchOrder, BatchSlot, BatchStatus, BookSettings, Broker, Cursor, Decimal, Delegate,
    FillRef, FlipPair, FlipStrategy, HostingTotal, Inflow, Market, PairDefaults, PoolOrder,
    PoolStatus, SvtReference, TakeWindow, Token, Version, VersionCause, WarmRange, WindowTake,
};

macro_rules! newtype {
    ($($name:ident),*) => {$(
        impl Encode for $name {
            fn encode_to(&self, out: &mut Vec<u8>) {
                self.0.encode_to(out);
            }
        }

        impl Decode for $name {
            fn decode_from(input: &mut Reader<'_>) -> Result<Self, CanonicalError> {
                Decode::decode_from(input).map(Self)
            }
        }
    )*};
}

newtype!(MarketId, TokenId, Tick, Pos, VersionNo, Slot);

/// An enum as its SCHEMA.md 1.3 code: refused when the code names nothing.
macro_rules! codes {
    ($name:ident { $($variant:ident = $code:literal),+ $(,)? }) => {
        impl Encode for $name {
            fn encode_to(&self, out: &mut Vec<u8>) {
                let code: u8 = match self {
                    $(Self::$variant => $code,)+
                };
                code.encode_to(out);
            }
        }

        impl Decode for $name {
            fn decode_from(input: &mut Reader<'_>) -> Result<Self, CanonicalError> {
                let at = input.position();
                match u8::decode_from(input)? {
                    $($code => Ok(Self::$variant),)+
                    code => Err(CanonicalError::BadEnumCode { at, name: stringify!($name), code }),
                }
            }
        }
    };
}

// `u64, u32, u32` (STATE.md 8.1).
fields!(Ordinal {
    block,
    log_index,
    sub_index
});

// SCHEMA.md 1.3, `market_versions.cause`.
codes!(VersionCause {
    Listing = 0,
    Fee = 1,
    Share = 2
});

// SCHEMA.md 1.3, `pool_orders.status`.
codes!(PoolStatus {
    Open = 0,
    PartiallyFilled = 1,
    Filled = 2,
    Claimed = 3,
    Cancelled = 4
});

// SCHEMA.md 1.3, `batch_orders.status`.
codes!(BatchStatus {
    Open = 0,
    PartiallyFilled = 1,
    Filled = 2,
    Settled = 3,
    Cancelled = 4
});

fields!(BookSettings {
    owner,
    pending_owner,
    fee_recipient,
    listing_fee,
    global_fee_floor_ppm,
    global_maker_bps,
    native_fees
});

fields!(PairDefaults {
    floor_ppm,
    floor_set,
    maker_bps,
    share_set
});

fields!(Token {
    address,
    symbol,
    name,
    decimals,
    registered_block,
    metadata_block
});

// STATE.md 2's `Market` without `versions` and `window` (STATE.md 6.2, kind 4).
fields!(Market {
    market_id,
    key,
    base_id,
    quote_id,
    spacing,
    min_quote,
    proprietary,
    proprietary_lister,
    proprietary_policy,
    current_version,
    listing_fee_paid,
    listed,
    listed_tx,
    listed_time
});

// STATE.md 2's `Version` without `warm_ranges`, `positions` and `slots` (STATE.md 6.2, kind 5).
fields!(Version {
    version,
    fee_ppm,
    maker_bps,
    cause,
    made,
    made_tx,
    made_time
});

fields!(WarmRange { from, n, made });

fields!(FillRef { ordinal, time, tx });

// `BigUint num`, then `u32 exp` (STATE.md 8.1).
fields!(Decimal { num, exp });

fields!(SvtReference {
    best_tick,
    walk_base,
    walk_quote
});

fields!(PoolOrder {
    pos,
    incarnation,
    maker,
    owner,
    is_bid,
    tick,
    q,
    placed_tick,
    placed_amount,
    open,
    unclaimed,
    filled_total,
    claimed_total,
    proceeds_base_total,
    proceeds_quote_total,
    refunded_base_total,
    refunded_quote_total,
    maker_part_total,
    status,
    modifications,
    queue,
    crossing,
    svt,
    last_fill,
    created,
    created_tx,
    created_time,
    closed
});

fields!(BatchSlot {
    maker,
    slot,
    word,
    set,
    update_count,
    orders
});

fields!(BatchOrder {
    idx,
    incarnation,
    owner,
    is_bid,
    tick,
    q,
    placed_tick,
    placed_amount,
    open,
    unclaimed,
    filled_total,
    claimed_total,
    proceeds_base_total,
    proceeds_quote_total,
    refunded_base_total,
    refunded_quote_total,
    maker_part_total,
    status,
    modifications,
    queue,
    crossing,
    last_fill,
    created,
    created_tx,
    created_time,
    closed
});

// STATE.md 2's `Broker` without `delegates` and `hosting` (STATE.md 6.2, kind 10).
fields!(Broker {
    clone,
    owner,
    paused,
    strategy,
    home_market_id,
    home_tick,
    unknown_transfers,
    created_block,
    created_time
});

fields!(HostingTotal {
    deposited,
    withdrawn,
    deposited_value,
    withdrawn_value
});

fields!(Delegate {
    generation,
    expiry,
    actions,
    all_markets,
    retired,
    market_permissions,
    inflow
});

fields!(Inflow { remaining, set });

fields!(FlipStrategy {
    strategy,
    broker,
    owner,
    enabled,
    min_eligible_filled,
    retired_flips,
    retired_round_trips,
    created_block
});

fields!(FlipPair {
    strategy,
    pair_id,
    market_id,
    version,
    bid_pos,
    ask_pos,
    bid_tick,
    ask_tick,
    bid_flips,
    ask_flips
});

fields!(Cursor {
    block,
    hash,
    time,
    finalized_block,
    finalized_hash
});

fields!(TakeWindow { takes, before });

fields!(WindowTake {
    ordinal,
    time,
    version,
    is_buy,
    base,
    quote,
    fee,
    first_tick,
    last_tick
});

fields!(Account {
    balance,
    read_block,
    touched_block
});
