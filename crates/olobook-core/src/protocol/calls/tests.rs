//! Calldata of every entry (OLO_INDEXING 3; OLO_ROUTER Interface; IBROKER; TRANSACTIONS 5, check 4): selectors
//! against their signatures, the canonical encoding, and strict reading.

use alloy_primitives::{address, keccak256, uint};

use super::*;
use crate::protocol::batch_word::BatchKind;
use crate::protocol::ids::{Pos, Slot, Tick, TokenId, VersionNo};
use crate::protocol::ops_stream::Op;
use crate::protocol::params::{BatchParams, ModifyParams, RestParams, Tag, mode};
use crate::protocol::router_words::Flip;
use crate::protocol::take_list::PoolEntry;

const K: U256 = uint!(0x00000001000000000000000000000000000000003d0900010000000200000001_U256);
const C1: U256 = uint!(0x000000010001000c8000000000000000000000003d0900010000000200000001_U256);
const WHO: Address = address!("00000000000000000000000000000000000000aa");

fn tag1() -> Tag {
    Tag {
        maker_bps: 0,
        fee_ppm: 200,
        version: VersionNo(1),
    }
}

fn one_entry() -> TakeList {
    TakeList::pool([PoolEntry {
        pos: Pos(7),
        tick: u32::MAX,
    }])
    .unwrap()
}

fn take_p() -> TakeParams {
    TakeParams {
        buy_base: true,
        amount: U256::from(500_000u64),
        mode: mode::FOK,
        max_left: U256::ZERO,
        router: 0,
        tag: tag1(),
    }
}

fn sel(signature: &str) -> [u8; 4] {
    keccak256(signature.as_bytes())[..4].try_into().unwrap()
}

/// Spec: OLO_INDEXING 3 (the book's entries); OLO_ROUTER Interface (the router's selectors table); IBROKER (the clone's
/// entries); BROKER_HOSTING "FlipStrategy" (`amendPair`); each selector the first four bytes of keccak256 of its signature
#[test]
fn every_selector_is_its_signatures() {
    let table = [
        (selector::PLACE, "place(uint256,uint256)"),
        (selector::CANCEL, "cancel(uint256,uint256)"),
        (selector::CLAIM, "claim(uint256,uint256)"),
        (selector::MODIFY, "modify(uint256,uint256)"),
        (selector::TAKE, "take(uint256,bytes,uint256)"),
        (
            selector::TAKE_AND_PAY,
            "takeAndPay(uint256,bytes,uint256,address)",
        ),
        (
            selector::TAKE_THEN_REST,
            "takeThenRest(uint256,bytes,uint256)",
        ),
        (
            selector::MANAGE_BATCH_SUBS,
            "manageBatchSubs(uint256,uint256,uint256[2])",
        ),
        (selector::MULTICALL, "multicall(uint8,bytes)"),
        (selector::DEPOSIT, "deposit(address,uint256)"),
        (selector::WITHDRAW, "withdraw(address,uint256)"),
        (selector::WITHDRAW_TO, "withdrawTo(address,uint256,address)"),
        (
            selector::SWAP,
            "swap(uint256,uint256,uint256,uint256,bytes)",
        ),
        (selector::SWAP_ROUTE, "swapRoute(uint256,uint256,bytes)"),
        (
            selector::SWAP_WITH_PERMIT,
            "swapWithPermit(uint256,uint256,uint256,uint256,bytes,(address,uint256,uint256,uint8,bytes32,bytes32))",
        ),
        (
            selector::SWAP_ROUTE_WITH_PERMIT,
            "swapRouteWithPermit(uint256,uint256,bytes,(address,uint256,uint256,uint8,bytes32,bytes32))",
        ),
        (selector::AMEND, "amend(uint256,uint256)"),
        (selector::BROKER_CANCEL, "cancel(uint256,uint256,uint8)"),
        (selector::BROKER_CLAIM, "claim(uint256,uint256,uint8)"),
        (
            selector::CLAIM_TO_PLACE,
            "claimToPlace(uint256,uint256,uint256)",
        ),
        (
            selector::MANAGE_BATCH,
            "manageBatch(uint256,uint256,uint256[2],uint8)",
        ),
        (selector::RUN_BULK, "runBulk(uint8,bytes)"),
        (selector::DEPOSIT_TO_BOOK, "depositToBook(address,uint256)"),
        (
            selector::AMEND_PAIR,
            "amendPair(uint256,uint32,uint256,uint256,uint256,uint256,uint8)",
        ),
        (selector::APPROVE, "approve(address,uint256)"),
    ];
    for (selector, signature) in table {
        assert_eq!(selector, sel(signature), "{signature}");
    }
    // OLO_ROUTER's table, as written there.
    assert_eq!(selector::SWAP, [0x08, 0xf8, 0x2c, 0x1a]);
    assert_eq!(selector::SWAP_ROUTE, [0x5b, 0xf1, 0x1e, 0x53]);
    assert_eq!(selector::SWAP_WITH_PERMIT, [0x67, 0x62, 0x80, 0x4e]);
    assert_eq!(selector::SWAP_ROUTE_WITH_PERMIT, [0x51, 0x47, 0x98, 0x71]);
}

fn swap() -> Swap {
    Swap {
        c: C1,
        take: TakeParams {
            tag: Tag::default(),
            mode: 0,
            ..take_p()
        },
        amounts: Amounts {
            amount_in: U256::from(1_000_300u64),
            amount_out: U256::from(500_000u64),
        },
        dest: Dest {
            recipient: Address::ZERO,
            deadline: 1_800_000_000,
            unwrap: false,
        },
        list: one_entry(),
    }
}

/// Spec: OLO_ROUTER Interface ("a swap of one order is 228 bytes (the book's own take of it, 164)")
#[test]
fn a_one_order_swap_is_228_bytes_and_its_book_take_164() {
    let data = encode_call(&Call::Router(RouterCall::Swap(swap()))).unwrap();
    assert_eq!(data.len(), 228);
    let take = Call::Book(BookCall::Op(MarketOp::Take {
        k: K,
        list: one_entry(),
        p: take_p(),
    }));
    let data = encode_call(&take).unwrap();
    assert_eq!(data.len(), 164);
    // selector | k | offset 0x60 | p | length 11 | the list padded.
    assert_eq!(&data[..4], &selector::TAKE);
    assert_eq!(U256::from_be_slice(&data[36..68]), U256::from(0x60u8));
    assert_eq!(U256::from_be_slice(&data[100..132]), U256::from(11u8));
    assert_eq!(decode_call(Target::Book, &data).unwrap(), take);
}

fn book_params() -> (
    PlaceParams,
    SettleParams,
    ModifyParams,
    RestParams,
    BatchParams,
) {
    let place = PlaceParams {
        is_bid: true,
        tick: Tick(34_200_000),
        amount: U256::from(9u8),
        pos: Pos(3),
        flags: 0x26,
    };
    let settle = SettleParams {
        pos: Pos(3),
        flags: 0x02,
        tag: tag1(),
    };
    let modify = ModifyParams {
        pos: Pos(3),
        new_tick: Tick(34_200_001),
        new_amount: U256::from(10u8),
        flags: 0x04,
        tag: tag1(),
    };
    let rest = RestParams {
        buy_base: false,
        amount: U256::from(5u8),
        mode: 0x14,
        limit_tick: Tick(34_200_000),
        pos: Pos(4),
        tag: tag1(),
    };
    let batch = BatchParams {
        kind: BatchKind::Replace,
        slot: Slot(2),
        flags: 0x02,
        mask: 0,
        ticks: [Tick(34_200_000), Tick(34_100_000), Tick(0), Tick(0)],
        sides: [false, true, false, false],
        tag: tag1(),
    };
    (place, settle, modify, rest, batch)
}

fn stream() -> OpsStream {
    OpsStream {
        header: vec![K, C1],
        ops: vec![
            Op::Cancel {
                word: 1,
                pos: Pos(3),
            },
            Op::Place {
                word: 0,
                tick: Tick(34_200_000),
                is_bid: false,
                amount: U256::from(7u8),
                pos: Pos(9),
                probes: 2,
            },
            Op::Deposit {
                token_id: TokenId(2),
                amount: U256::from(1u8),
            },
        ],
    }
}

fn book_calls() -> Vec<BookCall> {
    let (place, settle, modify, rest, batch) = book_params();
    let stream = stream();
    vec![
        BookCall::Op(MarketOp::Place { k: K, p: place }),
        BookCall::Op(MarketOp::Cancel { k: K, p: settle }),
        BookCall::Op(MarketOp::Claim { k: K, p: settle }),
        BookCall::Op(MarketOp::Modify { k: K, p: modify }),
        BookCall::Op(MarketOp::Take {
            k: K,
            list: one_entry(),
            p: take_p(),
        }),
        BookCall::Op(MarketOp::TakeThenRest {
            k: K,
            list: one_entry(),
            p: rest,
        }),
        BookCall::Op(MarketOp::Batch {
            k: K,
            p: batch,
            amounts: [U256::from(1u8), U256::from(2u8), U256::ZERO, U256::ZERO],
        }),
        BookCall::TakeAndPay {
            k: K,
            list: one_entry(),
            p: take_p(),
            to: WHO,
        },
        BookCall::Multicall {
            settle: 0x06,
            stream,
        },
        BookCall::Deposit {
            token: WHO,
            amount: U256::from(5u8),
        },
        BookCall::Withdraw {
            token: WHO,
            amount: U256::from(5u8),
        },
        BookCall::WithdrawTo {
            token: WHO,
            amount: U256::from(5u8),
            to: WHO,
        },
    ]
}

/// Spec: OLO_INDEXING 3, 3.2 (the book's entries and their arguments); TRANSACTIONS 5 (check 4: the entry's exact ABI)
#[test]
fn every_book_call_reads_back() {
    for call in book_calls() {
        let call = Call::Book(call);
        let data = encode_call(&call).unwrap();
        assert_eq!(decode_call(Target::Book, &data).unwrap(), call);
    }
}

fn permit() -> Permit {
    Permit {
        token: WHO,
        value: U256::from(1_000_300u64),
        deadline: U256::from(1_800_000_000u64),
        v: 27,
        r: B256::repeat_byte(1),
        s: B256::repeat_byte(2),
    }
}

/// Spec: OLO_ROUTER Interface (swap, swapRoute, swapWithPermit, swapRouteWithPermit with a static Permit tuple)
#[test]
fn every_router_call_reads_back() {
    let hop = Hop {
        c: C1,
        take: swap().take,
        keep: U256::ZERO,
        list: one_entry(),
        flips: vec![Flip {
            strategy: WHO,
            pair_id: 7,
            rest_pos: Pos(8),
            probes: 1,
            entry: 3,
            version_tag: 0x0000_0100_04e2_0000,
        }],
    };
    let hop = Hop {
        take: TakeParams {
            router: crate::protocol::params::hop::FROM_PAYER
                | crate::protocol::params::hop::TO_RECIPIENT
                | crate::protocol::params::hop::FLIPS,
            ..hop.take
        },
        ..hop
    };
    let calls = [
        RouterCall::Swap(swap()),
        RouterCall::SwapWithPermit(swap(), permit()),
        RouterCall::SwapRoute {
            amounts: swap().amounts,
            dest: swap().dest,
            hops: vec![hop.clone()],
        },
        RouterCall::SwapRouteWithPermit {
            amounts: swap().amounts,
            dest: swap().dest,
            hops: vec![hop],
            permit: permit(),
        },
    ];
    for call in calls {
        let call = Call::Router(call);
        let data = encode_call(&call).unwrap();
        assert_eq!(decode_call(Target::Router, &data).unwrap(), call);
    }
    // swapWithPermit: 5 head words and 6 Permit words before the list, whose offset is 11 × 32.
    let data = encode_call(&Call::Router(RouterCall::SwapWithPermit(swap(), permit()))).unwrap();
    assert_eq!(
        U256::from_be_slice(&data[4 + 4 * 32..4 + 5 * 32]),
        U256::from(352u16)
    );
}

/// Spec: BACKEND_API 3.7 ("Changing the amounts at run time": the 32 bytes at `amountsOffset`, 68 in `swap` and 4 in
/// `swapRoute`, are the least output in the upper 16 and `amountIn` in the lower 16, each big-endian); OLO_ROUTER
/// "Interface" (`amounts`)
#[test]
fn a_router_calls_amounts_are_the_word_at_their_offset() {
    let route = RouterCall::SwapRoute {
        amounts: swap().amounts,
        dest: swap().dest,
        hops: Vec::new(),
    };
    for (call, offset) in [(RouterCall::Swap(swap()), 68), (route, 4)] {
        assert_eq!(
            (call.amounts(), call.amounts_offset()),
            (swap().amounts, offset)
        );
        let other = Amounts {
            amount_in: U256::from(7u8),
            amount_out: U256::from(9u8),
        };
        let mut data = encode_call(&Call::Router(call.clone())).unwrap();
        let mut word = [0u8; 32];
        (word[15], word[31]) = (9, 7);
        data[offset..offset + 32].copy_from_slice(&word);
        let written = encode_call(&Call::Router(call.with_amounts(other))).unwrap();
        assert_eq!(data, written);
    }
}

/// The book calls' market operations.
fn market_ops() -> Vec<MarketOp> {
    book_calls()
        .into_iter()
        .filter_map(|c| match c {
            BookCall::Op(op) => Some(op),
            BookCall::TakeAndPay { .. }
            | BookCall::Multicall { .. }
            | BookCall::Deposit { .. }
            | BookCall::Withdraw { .. }
            | BookCall::WithdrawTo { .. } => None,
        })
        .collect()
}

/// Spec: IBROKER (place, amend, cancel and claim with a Settlement, claimToPlace, take, takeThenRest, manageBatch with
/// a Settlement, runBulk, depositToBook, withdraw); TRANSACTIONS 2 (through a Broker clone)
#[test]
fn every_broker_call_reads_back() {
    let ops = market_ops();
    let mut calls: Vec<BrokerCall> = ops
        .iter()
        .map(|op| {
            let settlement = match op {
                MarketOp::Cancel { .. } | MarketOp::Batch { .. } => Some(Settlement::OwnerWallet),
                MarketOp::Claim { .. } => Some(Settlement::Internal),
                MarketOp::Place { .. }
                | MarketOp::Modify { .. }
                | MarketOp::Take { .. }
                | MarketOp::TakeThenRest { .. } => None,
            };
            BrokerCall::Op {
                op: op.clone(),
                settlement,
            }
        })
        .collect();
    let (MarketOp::Claim { p: claim, .. }, MarketOp::Place { p: place, .. }) = (&ops[2], &ops[0])
    else {
        panic!("the ops are listed in order");
    };
    calls.push(BrokerCall::ClaimToPlace {
        k: K,
        claim: *claim,
        place: *place,
    });
    calls.push(BrokerCall::RunBulk {
        settlement: Settlement::Internal,
        ops: ops.clone(),
    });
    calls.push(BrokerCall::DepositToBook {
        token: WHO,
        amount: U256::from(5u8),
    });
    calls.push(BrokerCall::Withdraw {
        token: WHO,
        amount: U256::from(5u8),
    });
    for call in calls {
        let call = Call::Broker(call);
        let data = encode_call(&call).unwrap();
        assert_eq!(
            decode_call(Target::Broker, &data).unwrap(),
            call,
            "{call:?}"
        );
    }
}

/// Spec: IBROKER (a clone's `place(uint256,uint256)` is the book's selector; `amend`, and `cancel` and `claim` with a
/// Settlement, are the clone's own); TRANSACTIONS 5 (check 4: the entry is read as the target's)
#[test]
fn the_target_decides_what_a_selector_names() {
    let ops = market_ops();
    // A clone's place and the book's share a selector: the target decides.
    let data = encode_call(&Call::Book(book_calls().remove(0))).unwrap();
    assert!(matches!(
        decode_call(Target::Broker, &data),
        Ok(Call::Broker(BrokerCall::Op {
            settlement: None,
            ..
        }))
    ));
    // The book has no amend; a clone has no settlement-less cancel.
    let amend = encode_call(&Call::Broker(BrokerCall::Op {
        op: ops[3].clone(),
        settlement: None,
    }))
    .unwrap();
    assert_eq!(
        decode_call(Target::Book, &amend),
        Err(CallError::Selector {
            target: Target::Book,
            selector: selector::AMEND
        })
    );
    let cancel = BrokerCall::Op {
        op: ops[1].clone(),
        settlement: None,
    };
    assert_eq!(
        encode_call(&Call::Broker(cancel)),
        Err(CallError::Settlement { entry: "cancel" })
    );
}

/// Spec: TRANSACTIONS 5 (check 4: the entry's exact ABI; a form the checks do not know is refused); EVENTS 1.5 (the
/// canonical encoding: offsets, lengths, zero padding, no trailing bytes, addresses with zero high bytes, uintN within
/// N bits)
#[test]
fn calldata_that_is_not_canonical_is_refused() {
    let take = Call::Book(BookCall::Op(MarketOp::Take {
        k: K,
        list: one_entry(),
        p: take_p(),
    }));
    let data = encode_call(&take).unwrap();
    let abi = Err(CallError::Abi { entry: "take" });
    let mut trailing = data.clone();
    trailing.push(0);
    assert_eq!(decode_call(Target::Book, &trailing), abi);
    let mut padding = data.clone();
    *padding.last_mut().unwrap() = 1;
    assert_eq!(decode_call(Target::Book, &padding), abi);
    let mut offset = data.clone();
    offset[67] = 0x80;
    assert_eq!(decode_call(Target::Book, &offset), abi);
    assert_eq!(decode_call(Target::Book, &data[..100]), abi);
    let approve = encode_call(&Call::Approve {
        spender: WHO,
        amount: U256::MAX,
    })
    .unwrap();
    assert_eq!(
        decode_call(Target::Token, &approve).unwrap(),
        Call::Approve {
            spender: WHO,
            amount: U256::MAX
        }
    );
    let mut dirty = approve.clone();
    dirty[4] = 1;
    assert_eq!(
        decode_call(Target::Token, &dirty),
        Err(CallError::Field { field: "spender" })
    );
    let bulk = encode_call(&Call::Broker(BrokerCall::RunBulk {
        settlement: Settlement::OwnerWallet,
        ops: vec![MarketOp::Take {
            k: K,
            list: one_entry(),
            p: take_p(),
        }],
    }))
    .unwrap();
    let mut two = bulk.clone();
    two[35] = 2;
    assert_eq!(
        decode_call(Target::Broker, &two),
        Err(CallError::Field {
            field: "settlement"
        })
    );
    assert_eq!(
        decode_call(Target::Router, &approve),
        Err(CallError::Selector {
            target: Target::Router,
            selector: selector::APPROVE
        })
    );
    assert!(matches!(
        decode_call(Target::Book, &[0x12]),
        Err(CallError::Selector { .. })
    ));
}

/// `amend_pair`'s calldata as v1-periphery's ABI of FlipStrategy encodes it (Foundry's `cast calldata` on the signature
/// and these arguments): the selector, then C, 12, 34,199,900, 0, 34,200,150, 10^18 and 0x74, a word each.
const AMEND_PAIR_DATA: &str = "5c6981c2\
    000000010001000c8000000000000000000000003d0900010000000200000001\
    000000000000000000000000000000000000000000000000000000000000000c\
    000000000000000000000000000000000000000000000000000000000209d95c\
    0000000000000000000000000000000000000000000000000000000000000000\
    000000000000000000000000000000000000000000000000000000000209da56\
    0000000000000000000000000000000000000000000000000de0b6b3a7640000\
    0000000000000000000000000000000000000000000000000000000000000074";

/// Spec: TRANSACTIONS 2 (`amendPair(c, pairId, bidTick, bidAmount, askTick, askAmount, flags)`), 5 (check 4: the entry's
/// exact ABI); EVENTS 1.5 (the canonical encoding: no trailing bytes, uintN within N bits)
#[test]
fn a_pairs_amend_is_the_strategys_abi() {
    let amend = AmendPair {
        c: C1,
        pair_id: 12,
        bid_tick: Tick(34_199_900),
        bid_amount: U256::ZERO,
        ask_tick: Tick(34_200_150),
        ask_amount: U256::from(1_000_000_000_000_000_000u64),
        flags: 0x74,
    };
    let data = alloy_primitives::hex::decode(AMEND_PAIR_DATA).unwrap();
    assert_eq!(encode_call(&Call::Strategy(amend)).unwrap(), data);
    assert_eq!(
        decode_call(Target::Strategy, &data),
        Ok(Call::Strategy(amend))
    );
    assert_eq!(amend.side(true), (Tick(34_199_900), U256::ZERO));
    assert_eq!(amend.side(false), (amend.ask_tick, amend.ask_amount));
    // One bit above a field's type: pairId's bit 32, a tick's, the flags' bit 8.
    for (word, field, byte) in [
        (1, "pairId", 27),
        (2, "bidTick", 27),
        (4, "askTick", 27),
        (6, "flags", 30),
    ] {
        let mut wide = data.clone();
        wide[4 + 32 * word + byte] = 1;
        assert_eq!(
            decode_call(Target::Strategy, &wide),
            Err(CallError::Field { field })
        );
    }
    let mut trailing = data.clone();
    trailing.push(0);
    let abi = Err(CallError::Abi { entry: "amendPair" });
    assert_eq!(decode_call(Target::Strategy, &trailing), abi);
    assert_eq!(decode_call(Target::Strategy, &data[..227]), abi);
    // A strategy has no other entry here, and no other target has this one.
    for target in [Target::Book, Target::Router, Target::Broker, Target::Token] {
        assert_eq!(
            decode_call(target, &data),
            Err(CallError::Selector {
                target,
                selector: selector::AMEND_PAIR
            })
        );
    }
    let amend_of_a_clone = encode_call(&Call::Broker(BrokerCall::Op {
        op: market_ops()[3].clone(),
        settlement: None,
    }))
    .unwrap();
    assert_eq!(
        decode_call(Target::Strategy, &amend_of_a_clone),
        Err(CallError::Selector {
            target: Target::Strategy,
            selector: selector::AMEND
        })
    );
}
