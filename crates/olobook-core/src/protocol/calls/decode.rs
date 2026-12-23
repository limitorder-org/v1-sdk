//! Reading calldata as a call to one kind of contract (TRANSACTIONS 5, check 4: the selector is an entry of the target,
//! with that entry's exact ABI): the canonical encoding of its arguments, every argument within its type and every
//! packed word and stream read strictly.

use alloy_primitives::{Address, B256, U256};

use super::codec::{self, Arg, Kind};
use super::{
    AmendPair, BookCall, BrokerCall, Call, CallError, Permit, RouterCall, Settlement, Swap, Target,
    selector,
};
use crate::protocol::broker_ops::decode_bulk;
use crate::protocol::ids::Tick;
use crate::protocol::market_op::MarketOp;
use crate::protocol::ops_stream::parse_ops;
use crate::protocol::params::{
    BatchParams, ModifyParams, PlaceParams, RestParams, SettleParams, TakeParams, amounts_of,
};
use crate::protocol::router_words::{Amounts, Dest, decode_hops};
use crate::protocol::take_list::TakeList;

use Kind::{Bytes as B, Word as W};

/// The arguments of an entry, read in order.
struct Args {
    args: std::vec::IntoIter<Arg>,
    entry: &'static str,
}

impl Args {
    fn read(
        sel: [u8; 4],
        data: &[u8],
        kinds: &[Kind],
        entry: &'static str,
    ) -> Result<Self, CallError> {
        let args = codec::decode(sel, data, kinds).ok_or(CallError::Abi { entry })?;
        Ok(Self {
            args: args.into_iter(),
            entry,
        })
    }

    fn word(&mut self) -> Result<U256, CallError> {
        match self.args.next() {
            Some(Arg::Word(word)) => Ok(word),
            Some(Arg::Bytes(_)) | None => Err(CallError::Abi { entry: self.entry }),
        }
    }

    fn bytes(&mut self) -> Result<Vec<u8>, CallError> {
        match self.args.next() {
            Some(Arg::Bytes(bytes)) => Ok(bytes),
            Some(Arg::Word(_)) | None => Err(CallError::Abi { entry: self.entry }),
        }
    }

    fn address(&mut self, field: &'static str) -> Result<Address, CallError> {
        let bytes = self.word()?.to_be_bytes::<32>();
        match (bytes.get(..12), bytes.get(12..)) {
            (Some(high), Some(low)) if high.iter().all(|b| *b == 0) => Ok(Address::from_slice(low)),
            _ => Err(CallError::Field { field }),
        }
    }

    fn small(&mut self, field: &'static str) -> Result<u8, CallError> {
        u8::try_from(self.word()?).map_err(|_| CallError::Field { field })
    }

    /// A `uint32`, or a tick, which fits one.
    fn uint32(&mut self, field: &'static str) -> Result<u32, CallError> {
        u32::try_from(self.word()?).map_err(|_| CallError::Field { field })
    }

    fn settlement(&mut self) -> Result<Settlement, CallError> {
        match self.small("settlement")? {
            0 => Ok(Settlement::Internal),
            1 => Ok(Settlement::OwnerWallet),
            _ => Err(CallError::Field {
                field: "settlement",
            }),
        }
    }

    fn list(&mut self) -> Result<TakeList, CallError> {
        Ok(TakeList::decode(&self.bytes()?)?)
    }

    fn permit(&mut self) -> Result<Permit, CallError> {
        Ok(Permit {
            token: self.address("permit.token")?,
            value: self.word()?,
            deadline: self.word()?,
            v: self.small("permit.v")?,
            r: B256::from(self.word()?.to_be_bytes::<32>()),
            s: B256::from(self.word()?.to_be_bytes::<32>()),
        })
    }
}

/// `data` read as a call to a contract of kind `target`.
pub fn decode_call(target: Target, data: &[u8]) -> Result<Call, CallError> {
    let sel: [u8; 4] =
        data.get(..4)
            .and_then(|s| s.try_into().ok())
            .ok_or(CallError::Selector {
                target,
                selector: [0; 4],
            })?;
    let unknown = CallError::Selector {
        target,
        selector: sel,
    };
    match target {
        Target::Book => book(sel, data).map(|c| c.map(Call::Book)),
        Target::Router => router(sel, data).map(|c| c.map(Call::Router)),
        Target::Broker => broker(sel, data).map(|c| c.map(Call::Broker)),
        Target::Strategy => strategy(sel, data).map(|c| c.map(Call::Strategy)),
        Target::Token => token(sel, data),
    }?
    .ok_or(unknown)
}

/// A book operation's entry: `place`, `modify`, `cancel`, `claim`, `take`, `takeThenRest`, `manageBatchSubs` (`None`
/// for another selector). A clone's `amend` reads as `modify`.
fn market_op(
    sel: [u8; 4],
    data: &[u8],
    entry_of: &dyn Fn([u8; 4]) -> Option<&'static str>,
) -> Result<Option<MarketOp>, CallError> {
    let Some(entry) = entry_of(sel) else {
        return Ok(None);
    };
    let op = match entry {
        "place" | "modify" | "amend" | "cancel" | "claim" => {
            let mut a = Args::read(sel, data, &[W, W], entry)?;
            let (k, p) = (a.word()?, a.word()?);
            match entry {
                "place" => MarketOp::Place {
                    k,
                    p: PlaceParams::decode(p)?,
                },
                "cancel" => MarketOp::Cancel {
                    k,
                    p: SettleParams::decode(p)?,
                },
                "claim" => MarketOp::Claim {
                    k,
                    p: SettleParams::decode(p)?,
                },
                _ => MarketOp::Modify {
                    k,
                    p: ModifyParams::decode(p)?,
                },
            }
        }
        "take" | "takeThenRest" => {
            let mut a = Args::read(sel, data, &[W, B, W], entry)?;
            let (k, list, p) = (a.word()?, a.list()?, a.word()?);
            if entry == "take" {
                MarketOp::Take {
                    k,
                    list,
                    p: TakeParams::decode(p)?,
                }
            } else {
                MarketOp::TakeThenRest {
                    k,
                    list,
                    p: RestParams::decode(p)?,
                }
            }
        }
        _ => {
            let mut a = Args::read(sel, data, &[W, W, W, W], entry)?;
            let (k, p) = (a.word()?, a.word()?);
            let amounts = amounts_of([a.word()?, a.word()?])?;
            MarketOp::Batch {
                k,
                p: BatchParams::decode(p)?,
                amounts,
            }
        }
    };
    Ok(Some(op))
}

fn book_op_entry(sel: [u8; 4]) -> Option<&'static str> {
    match sel {
        selector::PLACE => Some("place"),
        selector::MODIFY => Some("modify"),
        selector::CANCEL => Some("cancel"),
        selector::CLAIM => Some("claim"),
        selector::TAKE => Some("take"),
        selector::TAKE_THEN_REST => Some("takeThenRest"),
        selector::MANAGE_BATCH_SUBS => Some("manageBatchSubs"),
        _ => None,
    }
}

fn book(sel: [u8; 4], data: &[u8]) -> Result<Option<BookCall>, CallError> {
    if let Some(op) = market_op(sel, data, &book_op_entry)? {
        return Ok(Some(BookCall::Op(op)));
    }
    Ok(Some(match sel {
        selector::TAKE_AND_PAY => {
            let mut a = Args::read(sel, data, &[W, B, W, W], "takeAndPay")?;
            BookCall::TakeAndPay {
                k: a.word()?,
                list: a.list()?,
                p: TakeParams::decode(a.word()?)?,
                to: a.address("to")?,
            }
        }
        selector::MULTICALL => {
            let mut a = Args::read(sel, data, &[W, B], "multicall")?;
            let settle = a.small("settle")?;
            let stream = parse_ops(&a.bytes()?)?;
            BookCall::Multicall { settle, stream }
        }
        selector::DEPOSIT | selector::WITHDRAW => {
            let mut a = Args::read(sel, data, &[W, W], "deposit or withdraw")?;
            let (token, amount) = (a.address("token")?, a.word()?);
            if sel == selector::DEPOSIT {
                BookCall::Deposit { token, amount }
            } else {
                BookCall::Withdraw { token, amount }
            }
        }
        selector::WITHDRAW_TO => {
            let mut a = Args::read(sel, data, &[W, W, W], "withdrawTo")?;
            BookCall::WithdrawTo {
                token: a.address("token")?,
                amount: a.word()?,
                to: a.address("to")?,
            }
        }
        _ => return Ok(None),
    }))
}

fn swap(a: &mut Args) -> Result<Swap, CallError> {
    Ok(Swap {
        c: a.word()?,
        take: TakeParams::decode(a.word()?)?,
        amounts: Amounts::decode(a.word()?),
        dest: Dest::decode(a.word()?)?,
        list: a.list()?,
    })
}

fn router(sel: [u8; 4], data: &[u8]) -> Result<Option<RouterCall>, CallError> {
    const PERMIT: [Kind; 6] = [W, W, W, W, W, W];
    Ok(Some(match sel {
        selector::SWAP => {
            RouterCall::Swap(swap(&mut Args::read(sel, data, &[W, W, W, W, B], "swap")?)?)
        }
        selector::SWAP_WITH_PERMIT => {
            let kinds = [&[W, W, W, W, B][..], &PERMIT[..]].concat();
            let mut a = Args::read(sel, data, &kinds, "swapWithPermit")?;
            let swap = swap(&mut a)?;
            RouterCall::SwapWithPermit(swap, a.permit()?)
        }
        selector::SWAP_ROUTE => {
            let mut a = Args::read(sel, data, &[W, W, B], "swapRoute")?;
            RouterCall::SwapRoute {
                amounts: Amounts::decode(a.word()?),
                dest: Dest::decode(a.word()?)?,
                hops: decode_hops(&a.bytes()?)?,
            }
        }
        selector::SWAP_ROUTE_WITH_PERMIT => {
            let kinds = [&[W, W, B][..], &PERMIT[..]].concat();
            let mut a = Args::read(sel, data, &kinds, "swapRouteWithPermit")?;
            RouterCall::SwapRouteWithPermit {
                amounts: Amounts::decode(a.word()?),
                dest: Dest::decode(a.word()?)?,
                hops: decode_hops(&a.bytes()?)?,
                permit: a.permit()?,
            }
        }
        _ => return Ok(None),
    }))
}

fn broker_op_entry(sel: [u8; 4]) -> Option<&'static str> {
    match sel {
        selector::PLACE => Some("place"),
        selector::AMEND => Some("amend"),
        selector::TAKE => Some("take"),
        selector::TAKE_THEN_REST => Some("takeThenRest"),
        _ => None,
    }
}

/// A clone's `cancel`, `claim` or `manageBatch`: the book's arguments and a `Settlement` last.
fn settled_op(sel: [u8; 4], data: &[u8]) -> Result<Option<BrokerCall>, CallError> {
    let (entry, kinds): (&'static str, &[Kind]) = match sel {
        selector::BROKER_CANCEL => ("cancel", &[W, W, W]),
        selector::BROKER_CLAIM => ("claim", &[W, W, W]),
        selector::MANAGE_BATCH => ("manageBatch", &[W, W, W, W, W]),
        _ => return Ok(None),
    };
    let mut a = Args::read(sel, data, kinds, entry)?;
    let (k, p) = (a.word()?, a.word()?);
    let op = match entry {
        "cancel" => MarketOp::Cancel {
            k,
            p: SettleParams::decode(p)?,
        },
        "claim" => MarketOp::Claim {
            k,
            p: SettleParams::decode(p)?,
        },
        _ => MarketOp::Batch {
            k,
            p: BatchParams::decode(p)?,
            amounts: amounts_of([a.word()?, a.word()?])?,
        },
    };
    Ok(Some(BrokerCall::Op {
        op,
        settlement: Some(a.settlement()?),
    }))
}

fn broker(sel: [u8; 4], data: &[u8]) -> Result<Option<BrokerCall>, CallError> {
    if let Some(op) = market_op(sel, data, &broker_op_entry)? {
        return Ok(Some(BrokerCall::Op {
            op,
            settlement: None,
        }));
    }
    if let Some(call) = settled_op(sel, data)? {
        return Ok(Some(call));
    }
    Ok(Some(match sel {
        selector::CLAIM_TO_PLACE => {
            let mut a = Args::read(sel, data, &[W, W, W], "claimToPlace")?;
            BrokerCall::ClaimToPlace {
                k: a.word()?,
                claim: SettleParams::decode(a.word()?)?,
                place: PlaceParams::decode(a.word()?)?,
            }
        }
        selector::RUN_BULK => {
            let mut a = Args::read(sel, data, &[W, B], "runBulk")?;
            let settlement = a.settlement()?;
            BrokerCall::RunBulk {
                settlement,
                ops: decode_bulk(&a.bytes()?)?,
            }
        }
        selector::DEPOSIT_TO_BOOK | selector::WITHDRAW => {
            let mut a = Args::read(sel, data, &[W, W], "depositToBook or withdraw")?;
            let (token, amount) = (a.address("token")?, a.word()?);
            if sel == selector::WITHDRAW {
                BrokerCall::Withdraw { token, amount }
            } else {
                BrokerCall::DepositToBook { token, amount }
            }
        }
        _ => return Ok(None),
    }))
}

fn strategy(sel: [u8; 4], data: &[u8]) -> Result<Option<AmendPair>, CallError> {
    if sel != selector::AMEND_PAIR {
        return Ok(None);
    }
    let mut a = Args::read(sel, data, &[W, W, W, W, W, W, W], "amendPair")?;
    Ok(Some(AmendPair {
        c: a.word()?,
        pair_id: a.uint32("pairId")?,
        bid_tick: Tick(a.uint32("bidTick")?),
        bid_amount: a.word()?,
        ask_tick: Tick(a.uint32("askTick")?),
        ask_amount: a.word()?,
        flags: a.small("flags")?,
    }))
}

fn token(sel: [u8; 4], data: &[u8]) -> Result<Option<Call>, CallError> {
    if sel != selector::APPROVE {
        return Ok(None);
    }
    let mut a = Args::read(sel, data, &[W, W], "approve")?;
    Ok(Some(Call::Approve {
        spender: a.address("spender")?,
        amount: a.word()?,
    }))
}
