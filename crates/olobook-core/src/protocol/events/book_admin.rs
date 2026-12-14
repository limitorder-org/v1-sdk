//! The book's market, money and settings events (EVENTS.md 3.1): listings, versions, warming, deposits and
//! withdrawals, fees and the owner's settings.

use alloy_primitives::{Address, U256};

use crate::protocol::abi::Fields;
use crate::protocol::error::{DecodeError, FieldFault};
use crate::protocol::events::{BookEvent, RawLog};
use crate::protocol::ids::{MarketId, Pos, VersionNo, split_market_key};

/// `MarketListed(uint32 indexed marketId, address base, address quote, uint256 config)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MarketListed {
    /// The new market's id.
    pub market_id: MarketId,
    /// The base token.
    pub base: Address,
    /// The quote token.
    pub quote: Address,
    /// C at version 1.
    pub config: U256,
}

/// `ProprietaryMarketListed(uint32 indexed marketId, address indexed lister, address policy)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProprietaryMarketListed {
    /// The market.
    pub market_id: MarketId,
    /// Its lister.
    pub lister: Address,
    /// Its admission policy.
    pub policy: Address,
}

/// `ProprietaryListerSet(address indexed lister, bool allowed)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProprietaryListerSet {
    /// The lister.
    pub lister: Address,
    /// Whether it may list proprietary markets.
    pub allowed: bool,
}

/// `MarketConfigSet(uint32 indexed marketId, uint16 version, uint256 config)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MarketConfigSet {
    /// The market.
    pub market_id: MarketId,
    /// Its next version.
    pub version: VersionNo,
    /// That version's C.
    pub config: U256,
}

/// `PoolWarmed(uint48 indexed marketKey, uint32 from, uint256 n)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PoolWarmed {
    /// The market.
    pub market_id: MarketId,
    /// The version warmed.
    pub version: VersionNo,
    /// The first position.
    pub from: Pos,
    /// How many positions, 1 to 2^64 − 1.
    pub n: u64,
}

/// `Deposit(address indexed user, address indexed token, uint256 amount)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Deposit {
    /// The account's owner.
    pub user: Address,
    /// The token.
    pub token: Address,
    /// The amount.
    pub amount: U256,
}

/// `Withdraw(address indexed user, address indexed token, address to, uint256 amount)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Withdraw {
    /// The account's owner.
    pub user: Address,
    /// The token.
    pub token: Address,
    /// The wallet paid: the user itself for `withdraw`.
    pub to: Address,
    /// The amount.
    pub amount: U256,
}

/// `FeesCollected(address indexed token, address to, uint256 amount)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FeesCollected {
    /// The token; 0 for the native currency.
    pub token: Address,
    /// The recipient.
    pub to: Address,
    /// The whole pot, or the native balance.
    pub amount: U256,
}

/// `Flash(address indexed borrower, address indexed token, uint256 amount)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Flash {
    /// The borrower.
    pub borrower: Address,
    /// The token.
    pub token: Address,
    /// The amount lent.
    pub amount: U256,
}

/// A pair as the pair events name it: its two addresses sorted, `token0 < token1`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pair {
    /// The lower address.
    pub token0: Address,
    /// The higher address.
    pub token1: Address,
}

pub(super) fn market_listed(log: &RawLog) -> Result<BookEvent, DecodeError> {
    let fields = Fields::fixed(log, "MarketListed", 2, 3)?;
    Ok(BookEvent::MarketListed(MarketListed {
        market_id: MarketId(fields.narrow(
            fields.topic_uint(1, 32, "marketId")?,
            32,
            "marketId",
        )?),
        base: fields.address(0, "base")?,
        quote: fields.address(1, "quote")?,
        config: fields.word(2)?,
    }))
}

pub(super) fn proprietary_market_listed(log: &RawLog) -> Result<BookEvent, DecodeError> {
    let fields = Fields::fixed(log, "ProprietaryMarketListed", 3, 1)?;
    Ok(BookEvent::ProprietaryMarketListed(
        ProprietaryMarketListed {
            market_id: MarketId(fields.narrow(
                fields.topic_uint(1, 32, "marketId")?,
                32,
                "marketId",
            )?),
            lister: fields.topic_address(2, "lister")?,
            policy: fields.address(0, "policy")?,
        },
    ))
}

pub(super) fn proprietary_lister_set(log: &RawLog) -> Result<BookEvent, DecodeError> {
    let fields = Fields::fixed(log, "ProprietaryListerSet", 2, 1)?;
    Ok(BookEvent::ProprietaryListerSet(ProprietaryListerSet {
        lister: fields.topic_address(1, "lister")?,
        allowed: fields.bool(0, "allowed")?,
    }))
}

pub(super) fn market_config_set(log: &RawLog) -> Result<BookEvent, DecodeError> {
    let fields = Fields::fixed(log, "MarketConfigSet", 2, 2)?;
    Ok(BookEvent::MarketConfigSet(MarketConfigSet {
        market_id: MarketId(fields.narrow(
            fields.topic_uint(1, 32, "marketId")?,
            32,
            "marketId",
        )?),
        version: VersionNo(fields.narrow(fields.uint(0, 16, "version")?, 16, "version")?),
        config: fields.word(1)?,
    }))
}

pub(super) fn pool_warmed(log: &RawLog) -> Result<BookEvent, DecodeError> {
    const EVENT: &str = "PoolWarmed";
    let fields = Fields::fixed(log, EVENT, 2, 2)?;
    let key = fields.topic_uint(1, 48, "marketKey")?;
    let (market_id, version) = split_market_key(key).ok_or(DecodeError::UintOverflow {
        event: EVENT,
        field: "marketKey",
        bits: 48,
    })?;
    let n = match u64::try_from(fields.word(1)?) {
        Ok(n) if n != 0 => n,
        Ok(_) | Err(_) => {
            return Err(DecodeError::Field {
                event: EVENT,
                field: "n",
                fault: FieldFault::WarmCount,
            });
        }
    };
    Ok(BookEvent::PoolWarmed(PoolWarmed {
        market_id,
        version,
        from: Pos(fields.narrow(fields.uint(0, 32, "from")?, 32, "from")?),
        n,
    }))
}

pub(super) fn deposit(log: &RawLog) -> Result<BookEvent, DecodeError> {
    let fields = Fields::fixed(log, "Deposit", 3, 1)?;
    Ok(BookEvent::Deposit(Deposit {
        user: fields.topic_address(1, "user")?,
        token: fields.topic_address(2, "token")?,
        amount: fields.word(0)?,
    }))
}

pub(super) fn withdraw(log: &RawLog) -> Result<BookEvent, DecodeError> {
    let fields = Fields::fixed(log, "Withdraw", 3, 2)?;
    Ok(BookEvent::Withdraw(Withdraw {
        user: fields.topic_address(1, "user")?,
        token: fields.topic_address(2, "token")?,
        to: fields.address(0, "to")?,
        amount: fields.word(1)?,
    }))
}

pub(super) fn fees_collected(log: &RawLog) -> Result<BookEvent, DecodeError> {
    let fields = Fields::fixed(log, "FeesCollected", 2, 2)?;
    Ok(BookEvent::FeesCollected(FeesCollected {
        token: fields.topic_address(1, "token")?,
        to: fields.address(0, "to")?,
        amount: fields.word(1)?,
    }))
}

pub(super) fn flash(log: &RawLog) -> Result<BookEvent, DecodeError> {
    let fields = Fields::fixed(log, "Flash", 3, 1)?;
    Ok(BookEvent::Flash(Flash {
        borrower: fields.topic_address(1, "borrower")?,
        token: fields.topic_address(2, "token")?,
        amount: fields.word(0)?,
    }))
}

pub(super) fn fee_recipient_set(log: &RawLog) -> Result<BookEvent, DecodeError> {
    let fields = Fields::fixed(log, "FeeRecipientSet", 1, 1)?;
    Ok(BookEvent::FeeRecipientSet(
        fields.address(0, "feeRecipient")?,
    ))
}

pub(super) fn listing_fee_set(log: &RawLog) -> Result<BookEvent, DecodeError> {
    let fields = Fields::fixed(log, "ListingFeeSet", 1, 1)?;
    Ok(BookEvent::ListingFeeSet(fields.uint(0, 80, "fee")?))
}

pub(super) fn global_fee_floor_set(log: &RawLog) -> Result<BookEvent, DecodeError> {
    let fields = Fields::fixed(log, "GlobalFeeFloorSet", 1, 1)?;
    Ok(BookEvent::GlobalFeeFloorSet(fields.narrow(
        fields.uint(0, 24, "feePpm")?,
        24,
        "feePpm",
    )?))
}

pub(super) fn global_maker_share_set(log: &RawLog) -> Result<BookEvent, DecodeError> {
    let fields = Fields::fixed(log, "GlobalMakerShareSet", 1, 1)?;
    Ok(BookEvent::GlobalMakerShareSet(fields.narrow(
        fields.uint(0, 16, "makerShareBps")?,
        16,
        "makerShareBps",
    )?))
}

/// A pair event's pair, `token0 < token1` (MUST), and the value of a set (`bits` wide) if it has one.
fn pair(
    log: &RawLog,
    event: &'static str,
    value: Option<(u16, &'static str)>,
) -> Result<(Pair, u32), DecodeError> {
    let fields = Fields::fixed(log, event, 3, usize::from(value.is_some()))?;
    let pair = Pair {
        token0: fields.topic_address(1, "token0")?,
        token1: fields.topic_address(2, "token1")?,
    };
    if pair.token0 >= pair.token1 {
        return Err(DecodeError::Field {
            event,
            field: "token0",
            fault: FieldFault::PairOrder,
        });
    }
    let value = match value {
        Some((bits, field)) => fields.narrow(fields.uint(0, bits, field)?, bits, field)?,
        None => 0,
    };
    Ok((pair, value))
}

pub(super) fn pair_fee_floor_set(log: &RawLog) -> Result<BookEvent, DecodeError> {
    let (pair, fee_ppm) = pair(log, "PairFeeFloorSet", Some((24, "feePpm")))?;
    Ok(BookEvent::PairFeeFloorSet(pair, fee_ppm))
}

pub(super) fn pair_fee_floor_lifted(log: &RawLog) -> Result<BookEvent, DecodeError> {
    pair(log, "PairFeeFloorLifted", None).map(|(pair, _)| BookEvent::PairFeeFloorLifted(pair))
}

pub(super) fn pair_maker_share_set(log: &RawLog) -> Result<BookEvent, DecodeError> {
    let (pair, bps) = pair(log, "PairMakerShareSet", Some((16, "makerShareBps")))?;
    Ok(BookEvent::PairMakerShareSet(pair, bps))
}

pub(super) fn pair_maker_share_lifted(log: &RawLog) -> Result<BookEvent, DecodeError> {
    pair(log, "PairMakerShareLifted", None).map(|(pair, _)| BookEvent::PairMakerShareLifted(pair))
}

pub(super) fn owner_proposed(log: &RawLog) -> Result<BookEvent, DecodeError> {
    let fields = Fields::fixed(log, "OwnerProposed", 2, 0)?;
    Ok(BookEvent::OwnerProposed(
        fields.topic_address(1, "pending")?,
    ))
}

pub(super) fn owner_set(log: &RawLog) -> Result<BookEvent, DecodeError> {
    let fields = Fields::fixed(log, "OwnerSet", 2, 0)?;
    Ok(BookEvent::OwnerSet(fields.topic_address(1, "owner")?))
}
