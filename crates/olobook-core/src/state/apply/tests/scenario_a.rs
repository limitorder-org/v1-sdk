//! A scenario of the core in the style of ACCEPTANCE.md 2's scenario A: steps A1 to A17 (A2 creates C and S without a
//! seat, A11 posts two bids, A14 seats S, A17 withdraws QUOTE), one transaction a block unless a step says otherwise,
//! with that section's expected structure (the prologue, position p's two records, batch index 0's four totals, A7's
//! call_log_index, the router take's flows, the broker transfers and when they are valued). Market 1 charges 300 ppm
//! with a 5,000 bps share; P1 is P = 1, P2 is P = 2, so every amount is worked by hand. Rules ACCEPTANCE.md's scenario
//! A exercises beyond these steps are tested on their own: `createWith`'s log order (periphery), equal ticks that never
//! cross (crossing), a reference's `exp` across decades (ALGORITHMS 8.2) and a split's remainder (ALGORITHMS 6.1). Its
//! flip follows the pair model of EVENTS 5.6: A15's bid `b` is the bid leg of pair 1, set in its transaction with an
//! empty ask leg at position 5, and A16's flip rests the ask leg there (`claimToPlace`).

use alloy_primitives::{Address, U256};

use super::logs::*;
use super::market::config;
use super::periphery_logs::*;
use super::pool::{P1, P2};
use crate::protocol::ids::{MarketId, Ordinal, Pos, Slot, Tick, TokenId, VersionNo};
use crate::state::apply::BlockOutput;
use crate::state::rows::{OrderEventKind, TransferDirection};
use crate::state::types::{BatchOrder, PoolOrder, PoolStatus};
use crate::state::{DeploymentConfig, Flow};

pub(super) fn owner() -> Address {
    Address::repeat_byte(0x0a)
}
pub(super) fn clone() -> Address {
    Address::repeat_byte(0xc1)
}
pub(super) fn strategy() -> Address {
    Address::repeat_byte(0x5a)
}
pub(super) fn factory() -> Address {
    Address::repeat_byte(0xf1)
}
pub(super) fn flip_factory() -> Address {
    Address::repeat_byte(0xf2)
}
pub(super) fn router() -> Address {
    Address::repeat_byte(0x77)
}

/// A2's clone and strategy, created through the factories in one transaction (EVENTS.md 2.1).
pub(super) fn created() -> Vec<(Address, Ev)> {
    vec![
        by(clone(), clone_initialized(owner())),
        by(factory(), broker_created(owner(), clone())),
        by(strategy(), strategy_initialized(owner(), clone())),
        by(
            flip_factory(),
            strategy_created(owner(), clone(), strategy()),
        ),
    ]
}

/// A take of pool position `pos`: `units` at P (1 or 2), by `taker`.
fn take_pool(taker: Address, buy: bool, pos: u32, units: u64, p: u64) -> Ev {
    let quote = units * p;
    TakeEv {
        key: market_key(1, 1),
        taker,
        buy,
        count: 1,
        base: units,
        quote,
        fee: (quote * 300).div_ceil(1_000_000),
        fills: pool_fills(&[(pos, 0, u32::try_from(units).unwrap())]),
    }
    .ev()
}

fn position(chain: &Chain, pos: u32) -> PoolOrder {
    chain
        .state
        .book()
        .position((MarketId(1), VersionNo(1), Pos(pos)))
        .unwrap()
        .clone()
}

fn sub_order(chain: &Chain, idx: usize) -> BatchOrder {
    let key = (MarketId(1), VersionNo(1), clone(), Slot(7));
    chain.state.book().slot(key).unwrap().orders[idx]
        .clone()
        .unwrap()
}

/// Applies a block of one transaction, which must write no anomaly (ACCEPTANCE.md 2: "No anomaly row exists").
pub(super) fn step(chain: &mut Chain, logs: Vec<(Address, Ev)>) -> BlockOutput {
    let out = chain
        .block_from(&[logs])
        .unwrap_or_else(|error| panic!("block {}: {error}", chain.number + 1));
    assert_eq!(out.rows.anomalies, vec![], "block {}", chain.number);
    out
}

pub(super) fn book_logs(evs: Vec<Ev>) -> Vec<(Address, Ev)> {
    evs.into_iter().map(|ev| by(book(), ev)).collect()
}

fn at(block: u64, log_index: u32) -> Ordinal {
    Ordinal {
        block,
        log_index,
        sub_index: 0,
    }
}

/// Spec: ACCEPTANCE 2 (scenario A: the prologue, position p, batch index 0, order_events, the router, the broker);
/// EVENTS 2.1, 1.8, 4.8, 4.12, 4.13, 7.2, 7.3, 7.4, 7.5; ALGORITHMS 11.2; SYNC 5.4 (the flows of A10, A15 to A17)
#[test]
fn scenario_a() {
    let chain = played();
    assert_eq!(chain.number, 116);
}

/// A1 and A2: market 1 listed (300 ppm, 5,000 bps), then clone C of owner O and its strategy registered.
pub(super) fn listed_with_clone() -> Chain {
    let mut chain = Chain::with(DeploymentConfig {
        chain_id: 56,
        book: book(),
        router: Some(router()),
        broker_factory: Some(factory()),
        flip_factory: Some(flip_factory()),
    });
    // A1 (block 100), A2 (101): the clone and its strategy are registered before their own Initialized.
    step(
        &mut chain,
        book_logs(vec![
            global_fee_floor_set(50),
            global_maker_share_set(5_000),
            listing_fee_set(10_000_000_000_000_000),
            market_listed(1, base_token(), quote_token(), config(1, 1).word()),
        ]),
    );
    step(&mut chain, created());
    chain
}

/// Scenario A played to its end, each step checked as it goes.
pub(super) fn played() -> Chain {
    let mut chain = listed_with_clone();
    let registered = chain.state.book().broker(clone()).unwrap();
    assert_eq!(
        (registered.owner, registered.strategy),
        (owner(), Some(strategy()))
    );
    let s = chain.state.book().strategy(strategy()).unwrap();
    assert_eq!((s.broker, s.owner), (clone(), owner()));
    order_lifecycles(&mut chain);
    hosted_deposit(&mut chain);
    batch_steps(&mut chain);
    // A14 (113): the strategy's policy and its seat on C.
    step(
        &mut chain,
        vec![
            by(strategy(), policy_set(true, 0)),
            by(clone(), delegate_added(strategy(), u64::MAX, 1, 9, true)),
        ],
    );
    hosting_steps(&mut chain);
    chain
}

/// A3 to A9 (102 to 108): position p's two records; A7's claim and cancel rows share its call (ACCEPTANCE.md 2;
/// EVENTS.md 1.8, 4.8, 4.13).
fn order_lifecycles(chain: &mut Chain) {
    // A3 to A7 (102 to 106): ask a at p = 1, taken in two parts, claimed, then a cancel of the fully filled order.
    let ask = |amount| Word::new(P1, false, amount, 1).word();
    step(chain, book_logs(vec![placed(alice(), ask(2_000_000))]));
    step(
        chain,
        book_logs(vec![take_pool(bob(), true, 1, 500_000, 1)]),
    );
    step(
        chain,
        book_logs(vec![claimed(alice(), ask(500_000), U256::from(500_000u32))]),
    );
    step(
        chain,
        book_logs(vec![take_pool(bob(), true, 1, 1_500_000, 1)]),
    );
    let a7 = step(
        chain,
        book_logs(vec![
            claimed(alice(), ask(1_500_000), U256::from(1_500_000u32)),
            cancelled(alice(), ask(0)),
        ]),
    );
    let first = position(chain, 1);
    assert_eq!(
        (first.incarnation, first.status),
        (1, PoolStatus::Cancelled)
    );
    assert_eq!(first.closed.map(|(ordinal, _)| ordinal), Some(at(106, 1)));
    assert_eq!(first.last_fill.map(|fill| fill.ordinal), Some(at(105, 0)));
    let rows: Vec<_> = a7
        .rows
        .order_events
        .iter()
        .map(|r| (r.kind, r.log_index, r.call_log_index))
        .collect();
    assert_eq!(
        rows,
        vec![
            (OrderEventKind::Claim, 0, 0),
            (OrderEventKind::Cancel, 1, 0)
        ]
    );
    // A8, A9 (107, 108): a' at p, modified to another tick.
    step(chain, book_logs(vec![placed(alice(), ask(2_000_000))]));
    let moved = Word {
        old_tick: P1,
        ..Word::new(P2, false, 1_000_000, 1)
    };
    step(chain, book_logs(vec![modified(alice(), moved.word())]));
    let second = position(chain, 1);
    assert_eq!(
        (
            second.incarnation,
            second.status,
            second.modifications,
            second.last_fill
        ),
        (2, PoolStatus::Open, 1, None)
    );
}

/// A10 (109): O's deposit through C, one attributed row, not valued before C has a home market (EVENTS.md 7.4;
/// ALGORITHMS.md 11.2).
fn hosted_deposit(chain: &mut Chain) {
    // A10 (109): O deposits 5,000,000 QUOTE through C: the Ops logs before the Transfer moves its tokens.
    let deposit_op = [
        &[0u8, 5][..],
        &2u32.to_be_bytes(),
        &U256::from(5_000_000u32).to_be_bytes::<32>()[16..],
    ]
    .concat();
    let a10 = step(
        chain,
        vec![
            by(book(), ops(clone(), &deposit_op)),
            by(quote_token(), transfer(owner(), book(), 5_000_000)),
        ],
    );
    let [deposit] = a10.rows.broker_transfers.as_slice() else {
        panic!("one broker transfer");
    };
    assert_eq!(
        (
            deposit.clone,
            deposit.owner,
            deposit.token_id,
            deposit.direction
        ),
        (clone(), owner(), TokenId(2), TransferDirection::Deposit)
    );
    assert_eq!(
        (deposit.amount, deposit.attributed, deposit.value_quote),
        (U256::from(5_000_000u32), true, None)
    );
    // SYNC.md 5.4: the Ops DEPOSIT adds nothing to G; the attributed deposit is C's X in quote.
    let flow = Flow {
        external_in: U256::from(5_000_000u32),
        ..Flow::default()
    };
    assert_eq!(a10.flows, [((clone(), TokenId(2)), flow)].into());
}

/// A11 to A13 (110 to 112): C posts two bids, index 0 is sold 500,000, then modified to an ask: one incarnation, its
/// settle's proceeds as a bid (500,000 base) and its refund as a bid (quoteDown(1,500,000) = 1,500,000 quote), the
/// other two totals 0 (EVENTS.md 1.7, 4.12).
fn batch_steps(chain: &mut Chain) {
    let posted = main_word(&[(0, P1, 0, 2_000_000, true), (1, P1, 0, 1_000_000, true)]);
    let packed = |kind, acted| batch_packed(kind, acted, 7, 1, 1);
    step(
        chain,
        book_logs(vec![batch_updated(
            clone(),
            packed(0, 0b11),
            posted,
            settlement_word(&[(0, 2_000_000), (1, 1_000_000)]),
        )]),
    );
    let sold = TakeEv {
        key: market_key(1, 1),
        taker: bob(),
        buy: false,
        count: 1,
        base: 500_000,
        quote: 500_000,
        fee: 150,
        fills: batch_fills(clone(), 7, &[(0, 0, 500_000)]),
    };
    step(chain, book_logs(vec![sold.ev()]));
    let asked = main_word(&[(0, P2, 0, 1_000_000, false), (1, P1, 0, 1_000_000, true)]);
    step(
        chain,
        book_logs(vec![batch_updated(
            clone(),
            packed(2, 0b01),
            asked,
            settlement_word(&[(0, 1_000_000), (1, 1_000_000)]),
        )]),
    );
    let index0 = sub_order(chain, 0);
    assert_eq!(
        (index0.incarnation, index0.is_bid, index0.tick),
        (1, false, Tick(P2))
    );
    let u = U256::from;
    assert_eq!(
        (
            index0.proceeds_base_total,
            index0.refunded_quote_total,
            index0.proceeds_quote_total,
            index0.refunded_base_total
        ),
        (u(500_000u32), u(1_500_000u32), U256::ZERO, U256::ZERO)
    );
}

/// A15 to A17 (114 to 116): C's bid b at q = 2 sets its home market (the A10 deposit valued then); the router's
/// FLIPS swap: the flip's rest at q, bought by the router take, whose flows are W2's both ways; O's withdrawal
/// (EVENTS.md 5.6, 7.3, 7.4, 7.5; ALGORITHMS.md 11.2).
fn hosting_steps(chain: &mut Chain) {
    homed(chain);
    flip_swap(chain);
    withdrawal(chain);
}

/// Pair 1 of S: its bid leg at position 2 at P1, its ask leg at position 5 at P2, in version 1.
fn pair_1() -> Pair {
    Pair {
        bid_pos: 2,
        ask_pos: 5,
        bid_tick: P1,
        ask_tick: P2,
        market: 1,
        version: 1,
    }
}

/// A15: C's first pool order, the bid leg of pair 1, sets its home market, and the A10 deposit is valued then.
fn homed(chain: &mut Chain) {
    let bid = Word::new(P1, true, 2_000_000, 2);
    let a15 = chain
        .block_from(&[
            vec![
                by(book(), placed(clone(), bid.word())),
                by(strategy(), pair_set(1, pair_1())),
            ],
            book_logs(vec![take_pool(bob(), false, 2, 2_000_000, 1)]),
        ])
        .unwrap();
    assert_eq!(a15.rows.anomalies, vec![]);
    // EVENTS.md 5.6: the PairSet binds the bid's position, whose record a Placed of its transaction created; the ask
    // leg's position holds nothing.
    let bound = |chain: &Chain, pos| {
        (chain.state.book()).binding((strategy(), MarketId(1), VersionNo(1), Pos(pos)))
    };
    assert_eq!((bound(chain, 2), bound(chain, 5)), (Some(1), None));
    // SYNC.md 5.4: C's bid escrows quoteUp(2,000,000, P = 1) = 2,000,000 quote; bob, the taker, is not checked.
    let escrow = Flow {
        gross_out: U256::from(2_000_000u32),
        ..Flow::default()
    };
    assert_eq!(a15.flows, [((clone(), TokenId(2)), escrow)].into());
    let homed = chain.state.book().broker(clone()).unwrap();
    assert_eq!(
        (homed.home_market_id, homed.home_tick),
        (Some(MarketId(1)), Some(Tick(P1)))
    );
    let total = *chain
        .state
        .book()
        .hosting_total((clone(), TokenId(2)))
        .unwrap();
    assert_eq!(
        (total.deposited, total.deposited_value),
        (U256::from(5_000_000u32), Some(U256::from(5_000_000u32)))
    );
}

/// A16: the router's FLIPS swap.
fn flip_swap(chain: &mut Chain) {
    let bid = Word::new(P1, true, 2_000_000, 2);
    // A16: the flip claims b's 2,000,000 base and rests pair 1's empty ask leg with it, an ask of 2,000,000 at P2 in
    // position 5; then the router's buy of it: Q = 4,000,000, fee ceil(1,200), paid 4,001,200 QUOTE, got 2,000,000 BASE.
    chain.senders.insert(Chain::tx(chain.number + 1, 0), bob());
    let rest = Word::new(P2, false, 2_000_000, 5);
    let leg = Leg {
        tick: P2,
        is_bid: false,
        stored: 2_000_000,
        pos: 5,
        market: 1,
        version: 1,
        from_version: 1,
    };
    let a16 = step(
        chain,
        vec![
            by(
                book(),
                claimed(clone(), bid.word(), U256::from(2_000_000u32)),
            ),
            by(book(), placed(clone(), rest.word())),
            by(strategy(), flipped(router(), 1, leg)),
            by(quote_token(), transfer(bob(), book(), 4_001_200)),
            by(base_token(), transfer(book(), bob(), 2_000_000)),
            by(book(), take_pool(router(), true, 5, 2_000_000, 2)),
        ],
    );
    let [take] = a16.rows.takes.as_slice() else {
        panic!("one take");
    };
    assert_eq!(
        (take.owner, take.flows_known, take.in_from, take.out_to),
        (bob(), Some(true), Some(bob()), Some(bob()))
    );
    // EVENTS.md 5.6: the ask leg grew from nothing (no ask leg when the transaction started) to 2,000,000; the pair's
    // min(bid flips, ask flips) stays 0, so no round trip. The Flipped binds position 5, which its Placed created.
    let [flip] = a16.rows.flips.as_slice() else {
        panic!("one flip");
    };
    assert_eq!(
        (
            flip.pair_id,
            flip.leg_pos,
            flip.leg_incarnation,
            flip.leg_amount,
            flip.grown_by,
            flip.round_trip
        ),
        (
            1,
            Pos(5),
            1,
            U256::from(2_000_000u32),
            U256::from(2_000_000u32),
            false
        )
    );
    let pair = chain.state.book().flip_pair((strategy(), 1)).unwrap();
    assert_eq!((pair.bid_flips, pair.ask_flips), (0, 1));
    assert_eq!(
        (chain.state.book()).binding((strategy(), MarketId(1), VersionNo(1), Pos(5))),
        Some(1)
    );
    assert_eq!(a16.rows.broker_transfers, vec![]);
    // SYNC.md 5.4: the router pays 4,001,200 quote and gets 2,000,000 base (G), both moved by the swap's
    // Transfers (X): its balance does not move. C's claim pays it b's 2,000,000 base, and the rest escrows them.
    let u = |n: u32| U256::from(n);
    let router_in = Flow {
        gross_out: u(4_001_200),
        external_in: u(4_001_200),
        ..Flow::default()
    };
    let router_out = Flow {
        gross_in: u(2_000_000),
        external_out: u(2_000_000),
        ..Flow::default()
    };
    assert_eq!(a16.flows.get(&(router(), TokenId(2))), Some(&router_in));
    assert_eq!(a16.flows.get(&(router(), TokenId(1))), Some(&router_out));
    let base = a16.flows.get(&(clone(), TokenId(1))).unwrap();
    assert_eq!(
        (base.gross_in, base.gross_out),
        (u(2_000_000), u(2_000_000))
    );
}

/// A17: O's withdrawal.
fn withdrawal(chain: &mut Chain) {
    // A17: O withdraws 1,000,000 QUOTE from C: one attributed row, valued in the home market's quote.
    let a17 = step(
        chain,
        vec![
            by(quote_token(), transfer(book(), owner(), 1_000_000)),
            by(book(), withdraw(clone(), quote_token(), owner(), 1_000_000)),
            by(clone(), withdrew(owner(), quote_token(), 1_000_000)),
        ],
    );
    let [withdrawal] = a17.rows.broker_transfers.as_slice() else {
        panic!("one broker transfer");
    };
    assert_eq!(
        (
            withdrawal.direction,
            withdrawal.attributed,
            withdrawal.value_quote
        ),
        (
            TransferDirection::Withdrawal,
            true,
            Some(U256::from(1_000_000u32))
        )
    );
    // SYNC.md 5.4: the attributed withdrawal is C's X; the book's Withdraw by C adds nothing to G.
    let flow = Flow {
        external_out: U256::from(1_000_000u32),
        ..Flow::default()
    };
    assert_eq!(a17.flows, [((clone(), TokenId(2)), flow)].into());
    let total = *chain
        .state
        .book()
        .hosting_total((clone(), TokenId(2)))
        .unwrap();
    assert_eq!(
        (total.withdrawn, total.withdrawn_value),
        (U256::from(1_000_000u32), Some(U256::from(1_000_000u32)))
    );
    assert_eq!(
        chain
            .state
            .book()
            .broker(clone())
            .unwrap()
            .unknown_transfers,
        0
    );
}
