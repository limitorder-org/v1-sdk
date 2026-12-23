//! The calls a transaction can make (TRANSACTIONS 2, 4; OLO_INDEXING 3 the book's entries; OLO_ROUTER Interface the
//! router's; IBROKER a Broker clone's; BROKER_HOSTING "FlipStrategy" a clone's strategy's `amendPair`; ERC-20
//! `approve`): their selectors, their typed arguments, and calldata read strictly (the canonical ABI encoding of
//! arguments every one of which reads strictly) and written. A book and a clone share selectors
//! (`place(uint256,uint256)`, `take`, `withdraw(address,uint256)`), so calldata is read as a call to one kind of
//! contract, the target's.

mod codec;

use alloy_primitives::{Address, B256, U256};
use thiserror::Error;

use crate::protocol::broker_ops::{BulkError, encode_bulk};
use crate::protocol::error::OpsError;
use crate::protocol::ids::Tick;
use crate::protocol::market_op::MarketOp;
use crate::protocol::ops_stream::{OpsEncodeError, OpsStream};
use crate::protocol::params::{ParamsError, PlaceParams, SettleParams, TakeParams, amount_words};
use crate::protocol::router_words::{Amounts, Dest, Hop, RouterWordError, encode_hops};
use crate::protocol::take_list::{TakeList, TakeListError};
use codec::Arg;

/// The entries' selectors (`cast sig` of each signature; OLO_ROUTER Interface lists the router's).
pub mod selector {
    /// Book `place(uint256,uint256)`, also a clone's.
    pub const PLACE: [u8; 4] = [0x12, 0x78, 0x9b, 0x5b];
    /// Book `cancel(uint256,uint256)`.
    pub const CANCEL: [u8; 4] = [0x00, 0xef, 0xa8, 0x95];
    /// Book `claim(uint256,uint256)`.
    pub const CLAIM: [u8; 4] = [0xc3, 0x49, 0x02, 0x63];
    /// Book `modify(uint256,uint256)`.
    pub const MODIFY: [u8; 4] = [0x85, 0xd0, 0x58, 0x87];
    /// Book `take(uint256,bytes,uint256)`, also a clone's.
    pub const TAKE: [u8; 4] = [0x25, 0xe8, 0x98, 0xa2];
    /// Book `takeAndPay(uint256,bytes,uint256,address)`.
    pub const TAKE_AND_PAY: [u8; 4] = [0xfb, 0xa3, 0xdb, 0xb0];
    /// Book `takeThenRest(uint256,bytes,uint256)`, also a clone's.
    pub const TAKE_THEN_REST: [u8; 4] = [0x31, 0x5c, 0xf9, 0xdc];
    /// Book `manageBatchSubs(uint256,uint256,uint256[2])`.
    pub const MANAGE_BATCH_SUBS: [u8; 4] = [0x91, 0x01, 0xd2, 0xb1];
    /// Book `multicall(uint8,bytes)`.
    pub const MULTICALL: [u8; 4] = [0xbe, 0xa8, 0x70, 0x62];
    /// Book `deposit(address,uint256)`.
    pub const DEPOSIT: [u8; 4] = [0x47, 0xe7, 0xef, 0x24];
    /// Book `withdraw(address,uint256)`, also a clone's.
    pub const WITHDRAW: [u8; 4] = [0xf3, 0xfe, 0xf3, 0xa3];
    /// Book `withdrawTo(address,uint256,address)`.
    pub const WITHDRAW_TO: [u8; 4] = [0xc4, 0xe2, 0xc1, 0xe6];
    /// Router `swap(uint256,uint256,uint256,uint256,bytes)`.
    pub const SWAP: [u8; 4] = [0x08, 0xf8, 0x2c, 0x1a];
    /// Router `swapRoute(uint256,uint256,bytes)`.
    pub const SWAP_ROUTE: [u8; 4] = [0x5b, 0xf1, 0x1e, 0x53];
    /// Router `swapWithPermit(uint256,uint256,uint256,uint256,bytes,(address,uint256,uint256,uint8,bytes32,bytes32))`.
    pub const SWAP_WITH_PERMIT: [u8; 4] = [0x67, 0x62, 0x80, 0x4e];
    /// Router `swapRouteWithPermit(uint256,uint256,bytes,(address,uint256,uint256,uint8,bytes32,bytes32))`.
    pub const SWAP_ROUTE_WITH_PERMIT: [u8; 4] = [0x51, 0x47, 0x98, 0x71];
    /// Clone `amend(uint256,uint256)`.
    pub const AMEND: [u8; 4] = [0x31, 0xc4, 0x80, 0xa1];
    /// Clone `cancel(uint256,uint256,uint8)`.
    pub const BROKER_CANCEL: [u8; 4] = [0xaa, 0x2e, 0xd6, 0x53];
    /// Clone `claim(uint256,uint256,uint8)`.
    pub const BROKER_CLAIM: [u8; 4] = [0xd3, 0x5e, 0x29, 0x5a];
    /// Clone `claimToPlace(uint256,uint256,uint256)`.
    pub const CLAIM_TO_PLACE: [u8; 4] = [0xfc, 0x6c, 0x15, 0xf1];
    /// Clone `manageBatch(uint256,uint256,uint256[2],uint8)`.
    pub const MANAGE_BATCH: [u8; 4] = [0xb1, 0xfb, 0xa3, 0xce];
    /// Clone `runBulk(uint8,bytes)`.
    pub const RUN_BULK: [u8; 4] = [0x47, 0xcb, 0x27, 0x05];
    /// Clone `depositToBook(address,uint256)`.
    pub const DEPOSIT_TO_BOOK: [u8; 4] = [0xbc, 0x83, 0x34, 0x24];
    /// FlipStrategy `amendPair(uint256,uint32,uint256,uint256,uint256,uint256,uint8)`.
    pub const AMEND_PAIR: [u8; 4] = [0x5c, 0x69, 0x81, 0xc2];
    /// ERC-20 `approve(address,uint256)`.
    pub const APPROVE: [u8; 4] = [0x09, 0x5e, 0xa7, 0xb3];
}

/// The kind of contract a transaction calls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// The book.
    Book,
    /// The router.
    Router,
    /// A Broker clone.
    Broker,
    /// A Broker clone's FlipStrategy.
    Strategy,
    /// An ERC-20 token (an approval).
    Token,
}

/// Calldata that is no call this crate reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum CallError {
    /// A selector that names no entry of the target.
    #[error("selector {selector:02x?} names no entry of the {target:?}")]
    Selector {
        /// The target.
        target: Target,
        /// The selector.
        selector: [u8; 4],
    },
    /// Data that is not the canonical encoding of the entry's arguments.
    #[error("calldata that is not {entry}'s canonical encoding")]
    Abi {
        /// The entry.
        entry: &'static str,
    },
    /// An argument outside its type: an address with high bytes, a `uint8` past 255, a `uint32` or a tick past 2^32 − 1,
    /// a `Settlement` past 1.
    #[error("{field} outside its type")]
    Field {
        /// The argument.
        field: &'static str,
    },
    /// A params word.
    #[error(transparent)]
    Params(#[from] ParamsError),
    /// A take list.
    #[error(transparent)]
    List(#[from] TakeListError),
    /// A multicall stream that does not parse.
    #[error(transparent)]
    Ops(#[from] OpsError),
    /// A multicall stream that does not encode.
    #[error(transparent)]
    OpsEncode(#[from] OpsEncodeError),
    /// A bulk stream.
    #[error(transparent)]
    Bulk(#[from] BulkError),
    /// A router word or hops stream.
    #[error(transparent)]
    Router(#[from] RouterWordError),
    /// A clone entry given a `Settlement` it does not take, or none where it takes one.
    #[error("a clone {entry} with the wrong settlement argument")]
    Settlement {
        /// The entry.
        entry: &'static str,
    },
}

/// Where a clone's claim or cancel leaves what it releases (IBROKER `Settlement`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Settlement {
    /// 0: the clone's book account.
    Internal,
    /// 1: the owner's wallet.
    OwnerWallet,
}

/// The router's EIP-2612 `Permit` argument (OLO_ROUTER Interface, Permit).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Permit {
    /// The input token.
    pub token: Address,
    /// The permit's value.
    pub value: U256,
    /// The permit's deadline.
    pub deadline: U256,
    /// The signature's v.
    pub v: u8,
    /// The signature's r.
    pub r: B256,
    /// The signature's s.
    pub s: B256,
}

/// A call to the book.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BookCall {
    /// `place`, `modify`, `cancel`, `claim`, `take`, `takeThenRest`, `manageBatchSubs`.
    Op(MarketOp),
    /// `takeAndPay(K, list, p, to)`.
    TakeAndPay {
        /// The market word.
        k: U256,
        /// The list.
        list: TakeList,
        /// The params.
        p: TakeParams,
        /// Where the proceeds go (0 the caller's account).
        to: Address,
    },
    /// `multicall(settle, data)`.
    Multicall {
        /// The settle flags.
        settle: u8,
        /// The stream.
        stream: OpsStream,
    },
    /// `deposit(token, amount)`.
    Deposit {
        /// The token.
        token: Address,
        /// The amount.
        amount: U256,
    },
    /// `withdraw(token, amount)`.
    Withdraw {
        /// The token.
        token: Address,
        /// The amount.
        amount: U256,
    },
    /// `withdrawTo(token, amount, to)`.
    WithdrawTo {
        /// The token.
        token: Address,
        /// The amount.
        amount: U256,
        /// The recipient.
        to: Address,
    },
}

/// A one-take swap's arguments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Swap {
    /// The version's C.
    pub c: U256,
    /// The take word.
    pub take: TakeParams,
    /// amountIn and amountOut.
    pub amounts: Amounts,
    /// The recipient, deadline and unwrap bit.
    pub dest: Dest,
    /// The list.
    pub list: TakeList,
}

/// A call to the router.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RouterCall {
    /// `swap`.
    Swap(Swap),
    /// `swapRoute(amounts, dest, hops)`.
    SwapRoute {
        /// amountIn and amountOut.
        amounts: Amounts,
        /// The recipient, deadline and unwrap bit.
        dest: Dest,
        /// The hops.
        hops: Vec<Hop>,
    },
    /// `swapWithPermit`.
    SwapWithPermit(Swap, Permit),
    /// `swapRouteWithPermit`.
    SwapRouteWithPermit {
        /// amountIn and amountOut.
        amounts: Amounts,
        /// The recipient, deadline and unwrap bit.
        dest: Dest,
        /// The hops.
        hops: Vec<Hop>,
        /// The permit.
        permit: Permit,
    },
}

/// A router call that makes one take, read alike whichever of its two forms it has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OneTake<'a> {
    /// The version's C.
    pub c: U256,
    /// The take word.
    pub take: &'a TakeParams,
    /// amountIn and amountOut.
    pub amounts: Amounts,
    /// The recipient, deadline and unwrap bit.
    pub dest: Dest,
    /// The list.
    pub list: &'a TakeList,
    /// The hop, when the call is a route: its keep and its flips.
    pub hop: Option<&'a Hop>,
}

impl RouterCall {
    /// amountIn and amountOut.
    pub fn amounts(&self) -> Amounts {
        match self {
            Self::Swap(s) | Self::SwapWithPermit(s, _) => s.amounts,
            Self::SwapRoute { amounts, .. } | Self::SwapRouteWithPermit { amounts, .. } => *amounts,
        }
    }

    /// The call with other amounts, as a caller that writes over the word at [`RouterCall::amounts_offset`] makes it.
    pub fn with_amounts(mut self, with: Amounts) -> Self {
        match &mut self {
            Self::Swap(s) | Self::SwapWithPermit(s, _) => s.amounts = with,
            Self::SwapRoute { amounts, .. } | Self::SwapRouteWithPermit { amounts, .. } => {
                *amounts = with;
            }
        }
        self
    }

    /// Where the amounts word starts in the call's calldata, its selector included (OLO_ROUTER "Interface"; BACKEND_API
    /// 3.7, "Changing the amounts at run time"): amountOut in its upper 16 bytes, amountIn in its lower 16. It is a
    /// `swap`'s third argument, behind the C and the take word, and a `swapRoute`'s first.
    pub fn amounts_offset(&self) -> usize {
        match self {
            Self::Swap(_) | Self::SwapWithPermit(..) => 68,
            Self::SwapRoute { .. } | Self::SwapRouteWithPermit { .. } => 4,
        }
    }

    /// The take of a `swap` or of a `swapRoute` of one hop (TRANSACTIONS 2, the router rows' two entries); none for a
    /// route of more hops, or of none, and for a permit entry.
    pub fn one_take(&self) -> Option<OneTake<'_>> {
        match self {
            Self::Swap(s) => Some(OneTake {
                c: s.c,
                take: &s.take,
                amounts: s.amounts,
                dest: s.dest,
                list: &s.list,
                hop: None,
            }),
            Self::SwapRoute {
                amounts,
                dest,
                hops,
            } => match hops.as_slice() {
                [hop] => Some(OneTake {
                    c: hop.c,
                    take: &hop.take,
                    amounts: *amounts,
                    dest: *dest,
                    list: &hop.list,
                    hop: Some(hop),
                }),
                _ => None,
            },
            Self::SwapWithPermit(..) | Self::SwapRouteWithPermit { .. } => None,
        }
    }
}

/// A call to a Broker clone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BrokerCall {
    /// `place`, `amend`, `take`, `takeThenRest` (no settlement); `cancel`, `claim`, `manageBatch` (a settlement).
    Op {
        /// The operation.
        op: MarketOp,
        /// The settlement, exactly for the entries that take one.
        settlement: Option<Settlement>,
    },
    /// `claimToPlace(k, claimParams, placeParams)`.
    ClaimToPlace {
        /// The market word.
        k: U256,
        /// The claim's params.
        claim: SettleParams,
        /// The place's params.
        place: PlaceParams,
    },
    /// `runBulk(settlement, ops)`.
    RunBulk {
        /// The settlement of every claim and cancel.
        settlement: Settlement,
        /// The operations.
        ops: Vec<MarketOp>,
    },
    /// `depositToBook(token, amount)`.
    DepositToBook {
        /// The token.
        token: Address,
        /// The amount.
        amount: U256,
    },
    /// `withdraw(token, amount)`.
    Withdraw {
        /// The token.
        token: Address,
        /// The amount.
        amount: U256,
    },
}

/// A FlipStrategy's `amendPair(c, pairId, bidTick, bidAmount, askTick, askAmount, flags)` (BROKER_HOSTING
/// "FlipStrategy"): both legs of a pair at the ticks given, each with the amount given, or with what it rests for 0,
/// after the pair's fills flipped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AmendPair {
    /// The market's current C.
    pub c: U256,
    /// The pair's id.
    pub pair_id: u32,
    /// The bid leg's tick.
    pub bid_tick: Tick,
    /// The bid leg's amount, 0 for what it rests.
    pub bid_amount: U256,
    /// The ask leg's tick.
    pub ask_tick: Tick,
    /// The ask leg's amount, 0 for what it rests.
    pub ask_amount: U256,
    /// The settle flag of what the legs escrow, AUTO (0x04) or none, and in bits 4-7 the probes of a leg placed again.
    pub flags: u8,
}

impl AmendPair {
    /// The tick and the amount of the bid leg, or of the ask leg.
    pub fn side(&self, is_bid: bool) -> (Tick, U256) {
        if is_bid {
            (self.bid_tick, self.bid_amount)
        } else {
            (self.ask_tick, self.ask_amount)
        }
    }
}

/// A decoded call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Call {
    /// To the book.
    Book(BookCall),
    /// To the router.
    Router(RouterCall),
    /// To a Broker clone.
    Broker(BrokerCall),
    /// To a Broker clone's FlipStrategy: `amendPair`, the one entry of its that a build calls (TRANSACTIONS 2).
    Strategy(AmendPair),
    /// ERC-20 `approve(spender, amount)`.
    Approve {
        /// The spender.
        spender: Address,
        /// The amount.
        amount: U256,
    },
}

fn word(value: U256) -> Arg {
    Arg::Word(value)
}

fn addr(value: Address) -> Arg {
    Arg::Word(U256::from_be_slice(value.as_slice()))
}

fn small(value: u8) -> Arg {
    Arg::Word(U256::from(value))
}

fn settlement_code(settlement: Settlement) -> u8 {
    match settlement {
        Settlement::Internal => 0,
        Settlement::OwnerWallet => 1,
    }
}

fn permit_args(permit: &Permit) -> [Arg; 6] {
    [
        addr(permit.token),
        word(permit.value),
        word(permit.deadline),
        small(permit.v),
        word(U256::from_be_bytes(permit.r.0)),
        word(U256::from_be_bytes(permit.s.0)),
    ]
}

/// The calldata of `call`.
pub fn encode_call(call: &Call) -> Result<Vec<u8>, CallError> {
    match call {
        Call::Book(book) => encode_book(book),
        Call::Router(router) => encode_router(router),
        Call::Broker(broker) => encode_broker(broker),
        Call::Strategy(amend) => Ok(codec::encode(
            selector::AMEND_PAIR,
            &[
                word(amend.c),
                word(U256::from(amend.pair_id)),
                word(U256::from(amend.bid_tick.0)),
                word(amend.bid_amount),
                word(U256::from(amend.ask_tick.0)),
                word(amend.ask_amount),
                small(amend.flags),
            ],
        )),
        Call::Approve { spender, amount } => Ok(codec::encode(
            selector::APPROVE,
            &[addr(*spender), word(*amount)],
        )),
    }
}

/// A book entry's selector and arguments for one operation.
fn op_args(op: &MarketOp) -> Result<([u8; 4], Vec<Arg>), CallError> {
    let k = word(op.k());
    let p = word(op.params()?);
    Ok(match op {
        MarketOp::Place { .. } => (selector::PLACE, vec![k, p]),
        MarketOp::Modify { .. } => (selector::MODIFY, vec![k, p]),
        MarketOp::Cancel { .. } => (selector::CANCEL, vec![k, p]),
        MarketOp::Claim { .. } => (selector::CLAIM, vec![k, p]),
        MarketOp::Take { list, .. } => (selector::TAKE, vec![k, Arg::Bytes(list.encode()?), p]),
        MarketOp::TakeThenRest { list, .. } => (
            selector::TAKE_THEN_REST,
            vec![k, Arg::Bytes(list.encode()?), p],
        ),
        MarketOp::Batch { amounts, .. } => {
            let [a, b] = amount_words(*amounts)?;
            (selector::MANAGE_BATCH_SUBS, vec![k, p, word(a), word(b)])
        }
    })
}

fn encode_book(call: &BookCall) -> Result<Vec<u8>, CallError> {
    let (sel, args) = match call {
        BookCall::Op(op) => op_args(op)?,
        BookCall::TakeAndPay { k, list, p, to } => (
            selector::TAKE_AND_PAY,
            vec![
                word(*k),
                Arg::Bytes(list.encode()?),
                word(p.encode()?),
                addr(*to),
            ],
        ),
        BookCall::Multicall { settle, stream } => (
            selector::MULTICALL,
            vec![small(*settle), Arg::Bytes(stream.encode()?)],
        ),
        BookCall::Deposit { token, amount } => {
            (selector::DEPOSIT, vec![addr(*token), word(*amount)])
        }
        BookCall::Withdraw { token, amount } => {
            (selector::WITHDRAW, vec![addr(*token), word(*amount)])
        }
        BookCall::WithdrawTo { token, amount, to } => (
            selector::WITHDRAW_TO,
            vec![addr(*token), word(*amount), addr(*to)],
        ),
    };
    Ok(codec::encode(sel, &args))
}

fn swap_args(swap: &Swap) -> Result<Vec<Arg>, CallError> {
    Ok(vec![
        word(swap.c),
        word(swap.take.encode()?),
        word(swap.amounts.encode()?),
        word(swap.dest.encode()),
        Arg::Bytes(swap.list.encode()?),
    ])
}

fn encode_router(call: &RouterCall) -> Result<Vec<u8>, CallError> {
    let (sel, args) = match call {
        RouterCall::Swap(swap) => (selector::SWAP, swap_args(swap)?),
        RouterCall::SwapWithPermit(swap, permit) => {
            let mut args = swap_args(swap)?;
            args.extend(permit_args(permit));
            (selector::SWAP_WITH_PERMIT, args)
        }
        RouterCall::SwapRoute {
            amounts,
            dest,
            hops,
        } => (
            selector::SWAP_ROUTE,
            vec![
                word(amounts.encode()?),
                word(dest.encode()),
                Arg::Bytes(encode_hops(hops)?),
            ],
        ),
        RouterCall::SwapRouteWithPermit {
            amounts,
            dest,
            hops,
            permit,
        } => {
            let mut args = vec![
                word(amounts.encode()?),
                word(dest.encode()),
                Arg::Bytes(encode_hops(hops)?),
            ];
            args.extend(permit_args(permit));
            (selector::SWAP_ROUTE_WITH_PERMIT, args)
        }
    };
    Ok(codec::encode(sel, &args))
}

fn encode_broker(call: &BrokerCall) -> Result<Vec<u8>, CallError> {
    let (sel, args) = match call {
        BrokerCall::Op { op, settlement } => broker_op_args(op, *settlement)?,
        BrokerCall::ClaimToPlace { k, claim, place } => (
            selector::CLAIM_TO_PLACE,
            vec![word(*k), word(claim.encode()?), word(place.encode()?)],
        ),
        BrokerCall::RunBulk { settlement, ops } => (
            selector::RUN_BULK,
            vec![
                small(settlement_code(*settlement)),
                Arg::Bytes(encode_bulk(ops)?),
            ],
        ),
        BrokerCall::DepositToBook { token, amount } => {
            (selector::DEPOSIT_TO_BOOK, vec![addr(*token), word(*amount)])
        }
        BrokerCall::Withdraw { token, amount } => {
            (selector::WITHDRAW, vec![addr(*token), word(*amount)])
        }
    };
    Ok(codec::encode(sel, &args))
}

fn broker_op_args(
    op: &MarketOp,
    settlement: Option<Settlement>,
) -> Result<([u8; 4], Vec<Arg>), CallError> {
    let (book_selector, mut args) = op_args(op)?;
    let takes_one = matches!(
        op,
        MarketOp::Cancel { .. } | MarketOp::Claim { .. } | MarketOp::Batch { .. }
    );
    if takes_one != settlement.is_some() {
        return Err(CallError::Settlement {
            entry: entry_name(book_selector),
        });
    }
    if let Some(s) = settlement {
        args.push(small(settlement_code(s)));
    }
    let sel = match op {
        MarketOp::Place { .. } => selector::PLACE,
        MarketOp::Modify { .. } => selector::AMEND,
        MarketOp::Take { .. } => selector::TAKE,
        MarketOp::TakeThenRest { .. } => selector::TAKE_THEN_REST,
        MarketOp::Cancel { .. } => selector::BROKER_CANCEL,
        MarketOp::Claim { .. } => selector::BROKER_CLAIM,
        MarketOp::Batch { .. } => selector::MANAGE_BATCH,
    };
    Ok((sel, args))
}

fn entry_name(sel: [u8; 4]) -> &'static str {
    match sel {
        selector::PLACE => "place",
        selector::MODIFY => "amend",
        selector::CANCEL => "cancel",
        selector::CLAIM => "claim",
        selector::TAKE => "take",
        selector::TAKE_THEN_REST => "takeThenRest",
        _ => "manageBatch",
    }
}

mod decode;
pub use decode::decode_call;

#[cfg(test)]
mod tests;
