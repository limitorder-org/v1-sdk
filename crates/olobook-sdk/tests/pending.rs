//! A mined transaction's result per entry (BACKEND_API 4.2), read from receipts that carry real book logs of devnet-full
//! (testdata/README.md), a takeThenRest that rested among them, and from a Take written by hand as OLO_ROUTER's
//! quote-mode recipe logs it. Only the user's logs count.

#![cfg(test)]

use alloy_primitives::{Address, B256, U256};
use olobook_conformance::{blocks, meta};
use olobook_core::protocol::calls::{Call, RouterCall};
use olobook_core::protocol::events::{BookEvent, RawLog, decode_book};
use olobook_core::protocol::ids::{MarketId, Pos, Tick, TokenId, VersionNo};
use olobook_core::protocol::intent::{Action, ApprovalMode, Funding, Intent, OrderRef};
use olobook_core::protocol::params::{Tag, TakeParams};
use olobook_core::protocol::router_words::{Amounts, Dest, Flip, Hop};
use olobook_core::protocol::take_list::{PoolEntry, TakeList};
use olobook_core::protocol::topics;
use olobook_core::protocol::verify::TxKind;
use olobook_sdk::pending::{
    Entry, Order, OrderStatus, Outcome, PendingTx, TakeAmount, deposit_ids, outcome, outcome_with,
};
use olobook_sdk::rpc::Receipt;
use std::collections::BTreeMap;

const ROUTER: Address = Address::repeat_byte(0x77);

/// devnet-full's book logs, decoded, by transaction in chain order.
fn transactions() -> Vec<Vec<(RawLog, BookEvent)>> {
    let book = meta("devnet-full").unwrap().book;
    let mut order: Vec<B256> = Vec::new();
    let mut by_tx: BTreeMap<B256, Vec<(RawLog, BookEvent)>> = BTreeMap::new();
    for block in blocks("devnet-full", "blocks.jsonl").unwrap() {
        for log in block.logs {
            if log.address != book {
                continue;
            }
            if let Ok(event) = decode_book(&log) {
                if !by_tx.contains_key(&log.tx_hash) {
                    order.push(log.tx_hash);
                }
                by_tx.entry(log.tx_hash).or_default().push((log, event));
            }
        }
    }
    order.into_iter().filter_map(|h| by_tx.remove(&h)).collect()
}

/// The first transaction whose logs `pick` accepts.
fn first_tx(pick: impl Fn(&[(RawLog, BookEvent)]) -> bool) -> Vec<(RawLog, BookEvent)> {
    transactions()
        .into_iter()
        .find(|tx| pick(tx))
        .expect("such a transaction in devnet-full")
}

fn receipt(logs: Vec<RawLog>) -> Receipt {
    Receipt {
        success: true,
        block_number: 1,
        block_hash: B256::ZERO,
        logs,
    }
}

fn sent(from: Address, entry: Entry) -> PendingTx {
    let intent = Intent {
        chain_id: 31_337,
        from,
        market: MarketId(1),
        action: Action::Cancel {
            order: OrderRef::Pool {
                version: VersionNo(1),
                pos: Pos(0),
            },
        },
        funding: Funding::Wallet,
        via: None,
        release: None,
        approval: ApprovalMode::Exact,
        native_in: false,
        native_out: false,
        recipient: None,
        max_flips: None,
    };
    PendingTx {
        hash: B256::ZERO,
        from,
        nonce: 0,
        kind: TxKind::Main,
        entry,
        intent,
        value: U256::ZERO,
    }
}

fn one_entry_list(pos: u32, tick: u32) -> TakeList {
    TakeList::pool([PoolEntry {
        pos: Pos(pos),
        tick,
    }])
    .unwrap()
}

/// What is read of an order that rests: its market, version and position, its tick, its side and its amount.
type Rest = (MarketId, VersionNo, Pos, Tick, bool, U256);

fn read_of(o: Order) -> Rest {
    let id = o.id;
    (id.market, id.version, id.pos, o.tick, o.is_bid, o.amount)
}

/// A takeThenRest of devnet-full that filled and rested: its taker, its logs, its Take's base and its rest.
fn a_rest_that_rested() -> (Address, Vec<RawLog>, U256, Rest) {
    let tx = first_tx(|tx| {
        tx.iter().any(|(_, e)| match e {
            BookEvent::Take(t) => tx
                .iter()
                .any(|(_, p)| matches!(p, BookEvent::Placed(m) if m.maker == t.taker)),
            _ => false,
        })
    });
    let (taker, base) = tx
        .iter()
        .find_map(|(_, e)| match e {
            BookEvent::Take(t) => Some((t.taker, t.base_amount)),
            _ => None,
        })
        .unwrap();
    let rest = tx
        .iter()
        .find_map(|(_, e)| match e {
            BookEvent::Placed(m) if m.maker == taker => Some(m.word),
            _ => None,
        })
        .unwrap();
    let logs = tx.into_iter().map(|(l, _)| l).collect();
    let order = (
        rest.market_id,
        rest.version,
        rest.pos,
        rest.tick,
        rest.is_bid,
        rest.amount,
    );
    (taker, logs, base, order)
}

/// Spec: BACKEND_API 4.2 (`takeThenRest`: PARTIALLY_FILLED with the rest's order id when a Placed follows its Take;
/// FILLED with no Placed when its fills are its amount; EXPIRED with no Placed when a remainder stayed with the user);
/// EVENTS 3.1.1 (the Placed word's version and position as landed)
#[test]
fn a_take_then_rests_result() {
    let book = meta("devnet-full").unwrap().book;
    let (taker, logs, base, rest) = a_rest_that_rested();
    let entry = |amount: U256| Entry::TakeThenRest { amount };
    let rested = outcome(
        &sent(taker, entry(base)),
        book,
        ROUTER,
        &receipt(logs.clone()),
    );
    let Outcome::PartiallyFilled { fills, rest: got } = rested else {
        panic!("partially filled: {rested:?}")
    };
    assert_eq!((fills.len(), fills[0].base), (1, base));
    assert_eq!(read_of(got), rest);
    let placed = |l: &RawLog| matches!(decode_book(l), Ok(BookEvent::Placed(_)));
    let only_take: Vec<RawLog> = logs.iter().filter(|l| !placed(l)).cloned().collect();
    let filled = outcome(
        &sent(taker, entry(base)),
        book,
        ROUTER,
        &receipt(only_take.clone()),
    );
    assert!(matches!(filled, Outcome::Filled { .. }), "{filled:?}");
    let one = U256::from(1u8);
    let stayed = outcome(
        &sent(taker, entry(base + one)),
        book,
        ROUTER,
        &receipt(only_take),
    );
    assert!(
        matches!(stayed, Outcome::Expired { ref fills } if fills.len() == 1),
        "{stayed:?}"
    );
    let nothing = outcome(&sent(taker, entry(base)), book, ROUTER, &receipt(vec![]));
    assert_eq!(nothing, Outcome::Expired { fills: vec![] });
    let only_rest: Vec<RawLog> = logs.iter().filter(|l| placed(l)).cloned().collect();
    let new = outcome(&sent(taker, entry(base)), book, ROUTER, &receipt(only_rest));
    let Outcome::New { order } = new else {
        panic!("new: {new:?}")
    };
    assert_eq!(read_of(order), rest);
}

/// Spec: BACKEND_API 4.2 ("The SDK parses its own receipt with the user's logs of that transaction": another actor's
/// Take and Placed in it are not the user's)
#[test]
fn only_the_users_logs_count() {
    let book = meta("devnet-full").unwrap().book;
    let (_, logs, base, _) = a_rest_that_rested();
    let someone = Address::repeat_byte(0x99);
    let mine = outcome(
        &sent(someone, Entry::TakeThenRest { amount: base }),
        book,
        ROUTER,
        &receipt(logs.clone()),
    );
    assert_eq!(mine, Outcome::Expired { fills: vec![] });
    let place = outcome(&sent(someone, Entry::Place), book, ROUTER, &receipt(logs));
    assert_eq!(place, Outcome::UnknownResult);
}

fn base_take(amount: U256, fok: bool, max_left: U256) -> Entry {
    Entry::Take(Some(TakeAmount {
        amount,
        buy: true,
        quote_mode: false,
        fok,
        max_left,
        fee_ppm: 0,
        list: one_entry_list(1, 1),
        routed: false,
    }))
}

/// Spec: BACKEND_API 4.2 (book `take`: FILLED when the amount is filled to its unit, else EXPIRED with the fills; none
/// filled: EXPIRED); OLO_INDEXING 3 (a FOK take that left more than maxLeft reverts, so one that mined is filled)
#[test]
fn a_base_takes_result() {
    let book = meta("devnet-full").unwrap().book;
    let (taker, logs, base, _) = a_rest_that_rested();
    let take_only: Vec<RawLog> = logs
        .into_iter()
        .filter(|l| matches!(decode_book(l), Ok(BookEvent::Take(_))))
        .collect();
    let r = receipt(take_only);
    let one = U256::from(1u8);
    let read = |entry: Entry| outcome(&sent(taker, entry), book, ROUTER, &r);
    assert!(matches!(
        read(base_take(base, false, U256::ZERO)),
        Outcome::Filled { .. }
    ));
    assert!(matches!(
        read(base_take(base + one, false, U256::ZERO)),
        Outcome::Expired { .. }
    ));
    assert!(matches!(
        read(base_take(base + one, true, one)),
        Outcome::Filled { .. }
    ));
    let nothing = outcome(
        &sent(taker, base_take(base, false, U256::ZERO)),
        book,
        ROUTER,
        &receipt(vec![]),
    );
    assert_eq!(nothing, Outcome::Expired { fills: vec![] });
}

/// The Take OLO_ROUTER's quote-mode recipe logs (EVENTS 3.1, 3.1.4): market 1 version 1, a buy of 47 units of 10^4 at
/// position 1, base 470,000, quote ceil(1,102,464.9) = 1,102,465, fee ceil(55.12) = 56.
fn recipe_take(book: Address, taker: Address) -> RawLog {
    let key = (U256::from(1u8) << 16usize) | U256::from(1u8);
    let packed = U256::from(1u8) | (U256::from(1u8) << 8usize);
    let mut record = 1u32.to_be_bytes().to_vec();
    record.push(4);
    record.extend_from_slice(&47u32.to_be_bytes());
    let len = u32::try_from(record.len()).unwrap().to_be_bytes();
    let fills = [&[0, len[1], len[2], len[3]][..], &record].concat();
    let mut data = Vec::new();
    for w in [
        packed,
        U256::from(470_000u32),
        U256::from(1_102_465u32),
        U256::from(56u8),
        U256::from(160u8),
    ] {
        data.extend_from_slice(&w.to_be_bytes::<32>());
    }
    data.extend_from_slice(&U256::from(fills.len()).to_be_bytes::<32>());
    data.extend_from_slice(&fills);
    data.resize(data.len().div_ceil(32) * 32, 0);
    RawLog {
        address: book,
        topics: vec![
            topics::TAKE,
            B256::from(key.to_be_bytes::<32>()),
            taker.into_word(),
        ],
        data,
        log_index: 0,
        tx_hash: B256::ZERO,
        tx_index: 0,
    }
}

/// Spec: BACKEND_API 4.2 (a take FILLED when its amount is filled to its unit, else EXPIRED; a quote-mode take without
/// FOK is filled when the next unit of the order it stopped in would pass the budget); OLO_ROUTER "How an SDK builds a
/// swap" (the recipe: 1,111,000 Q spends 1,102,521, and one more unit costs 23,456.7 and its fee, past the 8,479 left;
/// 1,200,000 Q leaves 97,479, enough for it)
#[test]
fn a_quote_take_without_fok_is_filled_where_its_next_unit_would_pass_the_budget() {
    let book = Address::repeat_byte(0xb0);
    let user = Address::repeat_byte(0xaa);
    let ask = 34_334_567;
    let r = receipt(vec![recipe_take(book, user)]);
    let quote_take = |amount: u64, list: TakeList| {
        Entry::Take(Some(TakeAmount {
            amount: U256::from(amount),
            buy: true,
            quote_mode: true,
            fok: false,
            max_left: U256::ZERO,
            fee_ppm: 50,
            list,
            routed: false,
        }))
    };
    let read = |entry: Entry| outcome(&sent(user, entry), book, ROUTER, &r);
    assert!(matches!(
        read(quote_take(1_111_000, one_entry_list(1, ask))),
        Outcome::Filled { .. }
    ));
    assert!(matches!(
        read(quote_take(1_200_000, one_entry_list(1, ask))),
        Outcome::Expired { .. }
    ));
    assert_eq!(
        read(quote_take(1_111_000, one_entry_list(2, ask))),
        Outcome::UnknownResult
    );
}

/// A router `swapRoute` of `hops` hops on market 1's version 1, each a buy of `amount` base from position 1 that runs
/// one flip first, IOC (TRANSACTIONS 2's router row; OLO_ROUTER).
fn route(hops: usize, amount: u64) -> Call {
    let hop = Hop {
        // OLO_INDEXING 1.1: marketId 1 << 224, version 1 << 208; the rest of the word is no part of a result.
        c: (U256::from(1u8) << 224) | (U256::from(1u8) << 208),
        take: TakeParams {
            buy_base: true,
            amount: U256::from(amount),
            mode: 0,
            max_left: U256::ZERO,
            router: 0,
            tag: Tag::default(),
        },
        keep: U256::ZERO,
        list: one_entry_list(1, 34_334_567),
        flips: vec![Flip {
            strategy: Address::repeat_byte(0xf0),
            pair_id: 1,
            rest_pos: Pos(0),
            probes: 0,
            entry: 0,
            version_tag: 0,
        }],
    };
    Call::Router(RouterCall::SwapRoute {
        amounts: Amounts {
            amount_in: U256::from(2_700_000u32),
            amount_out: U256::from(1u8),
        },
        dest: Dest {
            recipient: Address::ZERO,
            deadline: 0,
            unwrap: false,
        },
        hops: vec![hop; hops],
    })
}

/// Spec: BACKEND_API 4.2 (router `swapRoute` of one hop, a take that carries flips (3.3): FILLED when the amount is
/// filled to its unit, else EXPIRED, with the fills, as a `swap`'s); OLO_ROUTER (the router is the Take's taker)
#[test]
fn a_one_hop_routes_result_is_its_takes() {
    let book = Address::repeat_byte(0xb0);
    let user = Address::repeat_byte(0xaa);
    let r = receipt(vec![recipe_take(book, ROUTER)]);
    let read = |call: &Call| outcome(&sent(user, Entry::of(call)), book, ROUTER, &r);
    // The Take's 470,000 base: all of it, and one unit of 10^4 short of 480,000.
    let Outcome::Filled { fills } = read(&route(1, 470_000)) else {
        panic!("filled")
    };
    assert_eq!(fills[0].base, U256::from(470_000u32));
    let Outcome::Expired { fills } = read(&route(1, 480_000)) else {
        panic!("filled in part")
    };
    assert_eq!(fills[0].base, U256::from(470_000u32));
    // A route of two hops, which v1 never signs, is judged by no amount.
    assert_eq!(Entry::of(&route(2, 470_000)), Entry::Take(None));
}

/// Spec: BACKEND_API 4.2 (`modify`: NEW or PARTIALLY_FILLED, the order as modified, PARTIALLY_FILLED when the call paid
/// fills (its Claimed); `cancel`: CANCELED; `manageBatchSubs`: each sub-order by its index; a successful receipt
/// without its entry's logs: UNKNOWN_RESULT)
#[test]
fn a_makers_results() {
    let book = meta("devnet-full").unwrap().book;
    let has = |tx: &[(RawLog, BookEvent)], f: fn(&BookEvent) -> bool| tx.iter().any(|(_, e)| f(e));
    let modify = first_tx(|tx| has(tx, |e| matches!(e, BookEvent::Modified(_))));
    let (maker, word, paid) = modify
        .iter()
        .find_map(|(_, e)| match e {
            BookEvent::Modified(m) => Some((
                m.maker,
                m.word,
                has(&modify, |e| matches!(e, BookEvent::Claimed(_))),
            )),
            _ => None,
        })
        .unwrap();
    let logs: Vec<RawLog> = modify.iter().map(|(l, _)| l.clone()).collect();
    let Outcome::Modified { status, order } =
        outcome(&sent(maker, Entry::Modify), book, ROUTER, &receipt(logs))
    else {
        panic!("modified")
    };
    let want = if paid {
        OrderStatus::PartiallyFilled
    } else {
        OrderStatus::New
    };
    assert_eq!(
        (status, order.id.pos, order.tick, order.amount),
        (want, word.pos, word.tick, word.amount)
    );
    let cancel = first_tx(|tx| has(tx, |e| matches!(e, BookEvent::Cancelled(_))));
    let canceller = cancel
        .iter()
        .find_map(|(_, e)| {
            if let BookEvent::Cancelled(m) = e {
                Some(m.maker)
            } else {
                None
            }
        })
        .unwrap();
    let logs: Vec<RawLog> = cancel.iter().map(|(l, _)| l.clone()).collect();
    let got = outcome(
        &sent(canceller, Entry::Cancel),
        book,
        ROUTER,
        &receipt(logs.clone()),
    );
    assert!(matches!(got, Outcome::Canceled { .. }), "{got:?}");
    assert_eq!(
        outcome(&sent(canceller, Entry::Batch), book, ROUTER, &receipt(logs)),
        Outcome::UnknownResult
    );
    let batch = first_tx(|tx| has(tx, |e| matches!(e, BookEvent::BatchUpdated(_))));
    let b = batch
        .iter()
        .find_map(|(_, e)| {
            if let BookEvent::BatchUpdated(b) = e {
                Some(*b)
            } else {
                None
            }
        })
        .unwrap();
    let logs: Vec<RawLog> = batch.iter().map(|(l, _)| l.clone()).collect();
    let Outcome::Batch {
        kind, slot, subs, ..
    } = outcome(&sent(b.maker, Entry::Batch), book, ROUTER, &receipt(logs))
    else {
        panic!("batch")
    };
    let acted: Vec<u8> = subs.iter().map(|s| s.index).collect();
    let want: Vec<u8> = (0u8..4).filter(|i| b.packed.acted >> i & 1 == 1).collect();
    assert_eq!((kind, slot, acted), (b.packed.kind, b.packed.slot, want));
}

/// A book log of EVENTS.md 3.1: its topic 0, its indexed addresses, its data.
fn book_log(book: Address, topic0: B256, indexed: &[Address], data: Vec<u8>) -> RawLog {
    let mut topics = vec![topic0];
    topics.extend(indexed.iter().map(|a| a.into_word()));
    RawLog {
        address: book,
        topics,
        data,
        log_index: 0,
        tx_hash: B256::ZERO,
        tx_index: 0,
    }
}

fn words(values: &[U256]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_be_bytes::<32>()).collect()
}

/// `Ops(maker, bytes ops)` with the stream a clone's `depositToBook` sends: no header word, then DEPOSIT 0x05 `tokenId
/// u32 | amount u128` (EVENTS.md 3.1.3; v1-periphery `Broker.depositToBook`).
fn deposit_op_log(book: Address, maker: Address, token_id: u32, amount: u128) -> RawLog {
    let mut stream = vec![0u8, 0x05];
    stream.extend_from_slice(&token_id.to_be_bytes());
    stream.extend_from_slice(&amount.to_be_bytes());
    let mut data = words(&[U256::from(32u8), U256::from(stream.len())]);
    data.extend_from_slice(&stream);
    data.resize(data.len().div_ceil(32) * 32, 0);
    book_log(book, topics::OPS, &[maker], data)
}

const BOOK: Address = Address::repeat_byte(0xb0);
const OWNER: Address = Address::repeat_byte(0xaa);
const CLONE: Address = Address::repeat_byte(0xc1);
const OTHER: Address = Address::repeat_byte(0xbb);
const TOKEN: Address = Address::repeat_byte(0x7e);

/// The book's `Deposit(user, token, amount)` (EVENTS.md 3.1).
fn deposit_log(user: Address, token: Address, amount: u64) -> RawLog {
    book_log(
        BOOK,
        topics::DEPOSIT,
        &[user, token],
        words(&[U256::from(amount)]),
    )
}

/// The book's `Withdraw(user, token, to, amount)` (EVENTS.md 3.1).
fn withdraw_log(user: Address, token: Address, to: Address, amount: u64) -> RawLog {
    let data = words(&[U256::from_be_slice(to.as_slice()), U256::from(amount)]);
    book_log(BOOK, topics::WITHDRAW, &[user, token], data)
}

/// The owner's entry, sent through its clone.
fn via_clone(mut tx: PendingTx) -> PendingTx {
    tx.intent.via = Some(CLONE);
    tx
}

fn result_of(tx: &PendingTx, logs: Vec<RawLog>) -> Outcome {
    outcome(tx, BOOK, ROUTER, &receipt(logs))
}

/// Spec: BACKEND_API 4.2 (book `deposit`: `Deposit(user = from)`, `DEPOSITED { token, amount }`, the event's; only the
/// user's own logs count); EVENTS 3.1 (`Deposit(user, token, amount)`), 3.1.3 (DEPOSIT 0x05)
#[test]
fn a_book_deposits_result() {
    let deposit = sent(OWNER, Entry::Deposit { token: TOKEN });
    assert_eq!(
        result_of(&deposit, vec![deposit_log(OWNER, TOKEN, 1_000_000)]),
        Outcome::Deposited {
            token: TOKEN,
            amount: U256::from(1_000_000u32)
        }
    );
    // Someone else's, another token's, a DEPOSIT op of the wallet's own, or none: no result.
    let elsewhere = Address::repeat_byte(0x7f);
    for logs in [
        vec![deposit_log(OTHER, TOKEN, 1_000_000)],
        vec![deposit_log(OWNER, elsewhere, 1_000_000)],
        vec![deposit_op_log(BOOK, OWNER, 2, 1_000_000)],
        Vec::new(),
    ] {
        assert_eq!(result_of(&deposit, logs), Outcome::UnknownResult);
    }
    let own_op = receipt(vec![deposit_op_log(BOOK, OWNER, 2, 1)]);
    assert_eq!(deposit_ids(&deposit, BOOK, &own_op), Vec::new());
}

/// Spec: BACKEND_API 4.2 (clone `depositToBook`: `Ops(maker = clone)`, its `DEPOSIT` op; `DEPOSITED { token, amount }`:
/// the op's amount, and the request's token, whose registry id the SDK checks the op names; a receipt without that log
/// is UNKNOWN_RESULT); TRANSACTIONS 5 ("Facts read on the chain": `tokenAddr(id)`, on the SDK's own provider);
/// EVENTS 3.1 (`Ops(maker, ops)`), 3.1.3 (DEPOSIT 0x05 `tokenId u32 | amount u128`), 7.4 (a clone's `depositToBook` is
/// a multicall DEPOSIT)
#[test]
fn a_clones_deposits_result_needs_its_token_id_proven() {
    let deposit = via_clone(sent(OWNER, Entry::Deposit { token: TOKEN }));
    let ops = || vec![deposit_op_log(BOOK, CLONE, 2, 2_500_000)];
    assert_eq!(
        deposit_ids(&deposit, BOOK, &receipt(ops())),
        vec![TokenId(2)]
    );
    let proven = BTreeMap::from([(TokenId(2), TOKEN)]);
    let with = |logs, tokens: &BTreeMap<TokenId, Address>| {
        outcome_with(&deposit, BOOK, ROUTER, &receipt(logs), tokens)
    };
    assert_eq!(
        with(ops(), &proven),
        Outcome::Deposited {
            token: TOKEN,
            amount: U256::from(2_500_000u32)
        }
    );
    // The id unproven, or another token's; the op the owner's own, not the clone's; the clone's Deposit: no result.
    let elsewhere = BTreeMap::from([(TokenId(2), Address::repeat_byte(0x7f))]);
    assert_eq!(result_of(&deposit, ops()), Outcome::UnknownResult);
    assert_eq!(with(ops(), &elsewhere), Outcome::UnknownResult);
    let owners = vec![deposit_op_log(BOOK, OWNER, 2, 2_500_000)];
    assert_eq!(
        deposit_ids(&deposit, BOOK, &receipt(owners.clone())),
        Vec::new()
    );
    assert_eq!(with(owners, &proven), Outcome::UnknownResult);
    let logged = vec![deposit_log(CLONE, TOKEN, 2_500_000)];
    assert_eq!(with(logged, &proven), Outcome::UnknownResult);
}

/// Spec: BACKEND_API 4.2 (a withdrawal's entry: the book's `withdraw`, `Withdraw(user = from, to = from)`, or a clone's
/// `withdraw`, `Withdraw(user = clone, to = the clone's owner)`, is WITHDRAWN with `{ token, amount }`, the event's;
/// only the user's own or its clone's logs count); EVENTS 3.1 (`Withdraw(user, token, to, amount)`), 7.4 (a clone's `withdraw` is the book's
/// `withdrawTo`, logged `Withdraw(user = clone, to = owner)`)
#[test]
fn a_withdrawals_result() {
    let withdraw = sent(OWNER, Entry::Withdraw { token: TOKEN });
    let withdrawn = |amount: u32| Outcome::Withdrawn {
        token: TOKEN,
        amount: U256::from(amount),
    };
    // Both withdrawals: the account's Withdraw, the wallet's own or the clone's paying its owner.
    assert_eq!(
        result_of(&withdraw, vec![withdraw_log(OWNER, TOKEN, OWNER, 700_000)]),
        withdrawn(700_000)
    );
    let clones = withdraw_log(CLONE, TOKEN, OWNER, 300_000);
    assert_eq!(
        result_of(&via_clone(withdraw.clone()), vec![clones]),
        withdrawn(300_000)
    );
    // Someone else's, another token's, the other account's of the two, or none: no result.
    let elsewhere = Address::repeat_byte(0x7f);
    for logs in [
        vec![withdraw_log(OTHER, TOKEN, OWNER, 700_000)],
        vec![withdraw_log(OWNER, elsewhere, OWNER, 700_000)],
        vec![withdraw_log(CLONE, TOKEN, OWNER, 700_000)],
        vec![withdraw_log(OWNER, TOKEN, OTHER, 700_000)],
        Vec::new(),
    ] {
        assert_eq!(result_of(&withdraw, logs), Outcome::UnknownResult);
    }
    // A clone's paid to another than its owner, the user: no result.
    let elsewhere_paid = vec![withdraw_log(CLONE, TOKEN, OTHER, 300_000)];
    assert_eq!(
        result_of(&via_clone(withdraw.clone()), elsewhere_paid),
        Outcome::UnknownResult
    );
    let owners = vec![withdraw_log(OWNER, TOKEN, OWNER, 300_000)];
    assert_eq!(
        result_of(&via_clone(withdraw), owners),
        Outcome::UnknownResult
    );
}

/// Spec: BACKEND_API 4.2 (`multicall`, a clone's `runBulk`: not read in v1, which builds neither and signs neither,
/// TRANSACTIONS 2 "Not built in v1")
#[test]
fn a_multicall_or_a_clones_bulk_is_read_as_no_entry() {
    use olobook_core::protocol::calls::{BookCall, BrokerCall, Call, Settlement};
    use olobook_core::protocol::ops_stream::OpsStream;
    let multicall = Call::Book(BookCall::Multicall {
        settle: 0,
        stream: OpsStream {
            header: Vec::new(),
            ops: Vec::new(),
        },
    });
    let bulk = Call::Broker(BrokerCall::RunBulk {
        settlement: Settlement::Internal,
        ops: Vec::new(),
    });
    assert_eq!(
        (Entry::of(&multicall), Entry::of(&bulk)),
        (Entry::Other, Entry::Other)
    );
}
