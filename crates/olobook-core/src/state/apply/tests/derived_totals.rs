//! Totals and counts no contract holds, past their bound (EVENTS.md 1.5): a clone's Hosting totals and their values
//! (EVENTS.md 7.4; ALGORITHMS.md 11.2), an order's lifetime totals (EVENTS.md 1.7), an account's flows (SYNC.md 5.4) and
//! the counts; and a state that holds such amounts undone, hashed, written and read again (STATE.md 6.3, 7, 8.3, 9.1). At
//! TOP, the grid's top tick, P = 999,999 × 10^30; P1 is P = 1.

use alloy_primitives::{Address, U256};
use proptest::prelude::*;

use super::batch::{call, key};
use super::derived_amounts::{TOP, e, sold_past_256_bits};
use super::logs::*;
use super::ops::{deposit as deposit_op, stream};
use super::periphery_logs::*;
use super::pool::{P1, P2, buy};
use super::scenario_a::{book_logs, clone, listed_with_clone, owner, step};
use crate::protocol::ids::{MarketId, Pos, TokenId, VersionNo};
use crate::state::apply::BlockOutput;
use crate::state::deployment::{Brokers, Entity, Positions, Slots};
use crate::state::snapshot::Carries;
use crate::state::types::{HostingTotal, PoolOrder};
use crate::state::{DeploymentState, Flow};

const MAX: U256 = U256::MAX;

fn pow2(exp: usize) -> U256 {
    U256::from(1u8) << exp
}

/// A transaction of C's that moves `amount` of the base (id 1) or the quote (id 2) from its owner's wallet: C's Ops
/// log, then the token's Transfer.
fn deposited(token: u32, amount: U256) -> Vec<(Address, Ev)> {
    let emitter = if token == 1 {
        base_token()
    } else {
        quote_token()
    };
    vec![
        by(book(), ops(clone(), &stream(&[], &[deposit_op(token, 1)]))),
        by(emitter, transfer_of(owner(), book(), amount)),
    ]
}

/// Applies a block of these transactions, which must write no anomaly.
fn block(chain: &mut Chain, txs: &[Vec<(Address, Ev)>]) -> BlockOutput {
    let out = chain.block_from(txs).unwrap();
    assert_eq!(out.rows.anomalies, vec![]);
    out
}

fn total(chain: &Chain, token: u32) -> HostingTotal {
    let key = (clone(), TokenId(token));
    *chain.state.book().hosting_total(key).unwrap()
}

/// C with its first order, an ask of 1 at TOP: its home market is market 1, and V = P(TOP).
fn home_at_top() -> Chain {
    let mut chain = listed_with_clone();
    let ask = placed(clone(), Word::new(TOP, false, 1, 1).word());
    step(&mut chain, book_logs(vec![ask]));
    chain
}

/// Spec: ALGORITHMS 11.2 (V = P(TOP): each deposit of 2^128 − 1 is worth v = (2^128 − 1) × 999,999 × 10^30, and 340 v
/// is the last sum of 256 bits; the next is null, as a value past them is, and stays null; the amounts go on), EVENTS
/// 7.4 (the totals)
#[test]
fn a_hosting_value_past_256_bits_is_null() {
    let mut chain = home_at_top();
    let amount = U256::from(u128::MAX);
    let v = amount * e(999_999, 30);
    let txs = vec![deposited(1, amount); 340];
    let out = block(&mut chain, &txs);
    let valued = |row: &crate::state::rows::BrokerTransferRow| row.value_quote == Some(v);
    assert!(out.rows.broker_transfers.iter().all(valued));
    let of = |n: u32, deposited_value| HostingTotal {
        deposited: amount * U256::from(n),
        withdrawn: U256::ZERO,
        deposited_value,
        withdrawn_value: Some(U256::ZERO),
    };
    assert_eq!(total(&chain, 1), of(340, Some(v * U256::from(340u32))));
    for n in [341, 342] {
        let out = block(&mut chain, &txs[..1]);
        assert_eq!(out.rows.broker_transfers[0].value_quote, Some(v));
        assert_eq!(total(&chain, 1), of(n, None));
    }
}

/// Spec: ALGORITHMS 11.2 (at V = P(TOP) 2^136 of the base fits 256 bits and 2^137 does not: null, on the transfer's row
/// and on its total; and so when the total of earlier transfers is valued as the home market is set)
#[test]
fn a_transfers_value_past_256_bits_is_null() {
    let mut chain = home_at_top();
    let fits = pow2(136) * e(999_999, 30);
    let out = block(
        &mut chain,
        &[deposited(1, pow2(136)), deposited(1, pow2(137))],
    );
    let values: Vec<_> = (out.rows.broker_transfers.iter())
        .map(|row| row.value_quote)
        .collect();
    assert_eq!(values, vec![Some(fits), None]);
    assert_eq!(total(&chain, 1).deposited_value, None);

    for (exp, value) in [(136, Some(fits)), (137, None)] {
        let mut chain = listed_with_clone();
        block(&mut chain, &[deposited(1, pow2(exp))]);
        assert_eq!(total(&chain, 1).deposited_value, None);
        let ask = placed(clone(), Word::new(TOP, false, 1, 1).word());
        step(&mut chain, book_logs(vec![ask]));
        let valued = total(&chain, 1);
        let values = (valued.deposited_value, valued.withdrawn_value);
        assert_eq!(values, (value, Some(U256::ZERO)));
    }
}

/// Spec: ALGORITHMS 11.2 (the total of earlier transfers is valued as it stands when the home market is set: one of
/// exactly 2^256 − 1 in the quote is worth that, though a sum past it is held there too), EVENTS 1.5
#[test]
fn a_total_at_the_bound_is_valued_as_it_is() {
    let mut chain = listed_with_clone();
    block(&mut chain, &[deposited(2, MAX)]);
    let ask = placed(clone(), Word::new(P1, false, 1_000_000, 1).word());
    step(&mut chain, book_logs(vec![ask]));
    let expected = HostingTotal {
        deposited: MAX,
        withdrawn: U256::ZERO,
        deposited_value: Some(MAX),
        withdrawn_value: Some(U256::ZERO),
    };
    assert_eq!(total(&chain, 2), expected);
}

/// C's flow of the quote over a block.
fn quote_flow(out: &BlockOutput) -> Flow {
    out.flows[&(clone(), TokenId(2))]
}

/// Spec: EVENTS 1.5, 7.4 (a total past 256 bits is held at 2^256 − 1, over one block's transfers and over the next's,
/// deposits and withdrawals apart; its value, the same sum of the quote, is null, ALGORITHMS 11.2), SYNC 5.4 (a flow
/// past 256 bits is held, and the pair's X is not determined; one that fits is exact)
#[test]
fn a_hosting_total_past_256_bits_is_held() {
    let mut chain = home_at_top();
    let out = block(
        &mut chain,
        &[
            deposited(2, pow2(255)),
            deposited(2, pow2(255) - U256::from(1u8)),
        ],
    );
    let exact = Flow {
        external_in: MAX,
        ..Flow::default()
    };
    assert_eq!(quote_flow(&out), exact);
    let mut expected = HostingTotal {
        deposited: MAX,
        withdrawn: U256::ZERO,
        deposited_value: Some(MAX),
        withdrawn_value: Some(U256::ZERO),
    };
    assert_eq!(total(&chain, 2), expected);

    let out = block(
        &mut chain,
        &[deposited(2, MAX), deposited(2, U256::from(1u8))],
    );
    let held = Flow {
        unknown: true,
        ..exact
    };
    assert_eq!(quote_flow(&out), held);
    expected.deposited_value = None;
    assert_eq!(total(&chain, 2), expected);

    // Two withdrawals to the owner's wallet after one call of C's.
    let paid = |amount| by(quote_token(), transfer_of(book(), owner(), amount));
    let call = by(book(), ops(clone(), &stream(&[], &[deposit_op(2, 1)])));
    let out = block(&mut chain, &[vec![call, paid(MAX), paid(pow2(200))]]);
    let held = Flow {
        external_out: MAX,
        unknown: true,
        ..Flow::default()
    };
    assert_eq!(quote_flow(&out), held);
    expected.withdrawn = MAX;
    expected.withdrawn_value = None;
    assert_eq!(total(&chain, 2), expected);
}

/// Market 1 with Alice's order at P1 in position 1, its lifetime totals put at `totals`: proceeds in quote, refunds in
/// base and in quote, maker parts.
fn aged(is_bid: bool, totals: U256) -> Chain {
    let mut chain = super::market::listed();
    chain.ok(&[vec![placed(
        alice(),
        Word::new(P1, is_bid, 2_000_000, 1).word(),
    )]]);
    let record = PoolOrder {
        proceeds_quote_total: totals,
        refunded_base_total: totals,
        refunded_quote_total: totals,
        maker_part_total: totals,
        ..order(&chain)
    };
    put::<Positions>(&mut chain, (MarketId(1), VersionNo(1), Pos(1)), record);
    chain
}

fn order(chain: &Chain) -> PoolOrder {
    let key = (MarketId(1), VersionNo(1), Pos(1));
    chain.state.book().position(key).unwrap().clone()
}

/// Spec: EVENTS 1.5, 1.7 (an order's lifetime totals past 256 bits are held at 2^256 − 1), 4.7 (a claim of an ask's
/// 1,000,000 at P1 pays 1,000,000 quote and floor(300 × 5,000 / 10^4) = 150 of its fee), 4.8 (its cancel returns the
/// 1,000,000 base left), 4.9 (a bid of 2,000,000 modified from P1 to P2 returns 2,000,000 quote); each row holds what
/// its log paid; STATE 2 (claimed_total + unclaimed = filled_total stays exact)
#[test]
fn an_orders_totals_past_256_bits_are_held() {
    for (totals, held) in [
        (MAX - U256::from(100u8), MAX),
        (U256::from(7u8), U256::from(7u8)),
    ] {
        let sum = |x: u64| {
            if held == MAX {
                MAX
            } else {
                held + U256::from(x)
            }
        };
        let mut chain = aged(false, totals);
        chain.ok(&[vec![buy(1, 1_000_000)]]);
        let half = Word::new(P1, false, 1_000_000, 1).word();
        let claim = chain.ok(&[vec![claimed(alice(), half, U256::from(1_000_000u32))]]);
        let cancel = chain.ok(&[vec![cancelled(alice(), half)]]);
        let (claim, cancel) = (&claim.rows.order_events[0], &cancel.rows.order_events[0]);
        assert_eq!(
            (claim.proceeds, claim.maker_part),
            (U256::from(1_000_000u32), U256::from(150u8))
        );
        assert_eq!(cancel.refund, U256::from(1_000_000u32));
        let ask = order(&chain);
        assert_eq!(
            (
                ask.proceeds_quote_total,
                ask.maker_part_total,
                ask.refunded_base_total
            ),
            (sum(1_000_000), sum(150), sum(1_000_000))
        );
        assert_eq!(
            (ask.filled_total, ask.claimed_total),
            (U256::from(1_000_000u32), U256::from(1_000_000u32))
        );

        let mut chain = aged(true, totals);
        let moved = Word {
            old_tick: P1,
            ..Word::new(P2, true, 2_000_000, 1)
        };
        let row = chain.ok(&[vec![modified(alice(), moved.word())]]);
        assert_eq!(row.rows.order_events[0].refund, U256::from(2_000_000u32));
        assert_eq!(order(&chain).refunded_quote_total, sum(2_000_000));
    }
}

/// Puts an entity in the state as a block of its own, its old terms replaced (STATE.md 9.1).
fn put<E: Entity>(chain: &mut Chain, key: E::Key, value: E::Value) {
    let (number, time) = chain.next();
    chain.state.begin_block(number);
    chain.state.set::<E>(key, Some(value)).unwrap();
    chain.state.end_block(number, Default::default(), time);
    chain.number = number;
}

/// Spec: EVENTS 1.5 (a count only the service keeps is held at 2^31 − 1 = 2,147,483,647: from two below it, one more is
/// exact twice and then held), 4.9 (an order's `modifications`), 4.12 (a sub-order's, and its slot's `update_count`),
/// 7.4 (a clone's `unknown_transfers`: C's Ops and its owner's own Placed can each have moved the Transfer between
/// them)
#[test]
fn a_count_is_held() {
    let (start, counted) = (2_147_483_645, [2_147_483_646, 2_147_483_647, 2_147_483_647]);

    let mut chain = aged(true, U256::ZERO);
    let modifications = start;
    let record = PoolOrder {
        modifications,
        ..order(&chain)
    };
    put::<Positions>(&mut chain, (MarketId(1), VersionNo(1), Pos(1)), record);
    for (amount, count) in [1_000_000, 2_000_000, 1_000_000].into_iter().zip(counted) {
        let word = Word::new(P1, true, amount, 1).same_tick().word();
        chain.ok(&[vec![modified(alice(), word)]]);
        assert_eq!(order(&chain).modifications, count);
    }

    let asks = |units| {
        (
            main_word(&[(0, P1, 0, units, false)]),
            settlement_word(&[(0, units)]),
        )
    };
    let (word, set) = asks(2_000_000);
    chain.ok(&[vec![call(0, 0b0001, word, set)]]);
    let slot_of = |chain: &Chain| chain.state.book().slot(key()).unwrap().clone();
    let mut slot = slot_of(&chain);
    slot.update_count = start;
    slot.orders[0].as_mut().unwrap().modifications = start;
    put::<Slots>(&mut chain, key(), slot);
    for (units, count) in [1_000_000, 2_000_000, 1_000_000].into_iter().zip(counted) {
        let (word, set) = asks(units);
        chain.ok(&[vec![call(2, 0b0001, word, set)]]);
        let slot = slot_of(&chain);
        let sub_order = slot.orders[0].as_ref().unwrap();
        assert_eq!((slot.update_count, sub_order.modifications), (count, count));
    }

    let mut chain = listed_with_clone();
    let mut broker = chain.state.book().broker(clone()).unwrap().clone();
    broker.unknown_transfers = start;
    put::<Brokers>(&mut chain, clone(), broker);
    for (pos, count) in (1..).zip(counted) {
        let mut tx = deposited(1, U256::from(1_000_000u32));
        let own = placed(owner(), Word::new(P1, false, 1_000_000, pos).word());
        tx.push(by(book(), own));
        let out = block(&mut chain, &[tx]);
        assert!(!out.rows.broker_transfers[0].attributed);
        let broker = chain.state.book().broker(clone()).unwrap();
        assert_eq!(broker.unknown_transfers, count);
    }
}

/// Spec: STATE 6.3 (each block rolled back leaves the state as it was, and applied again reaches the same), 9.1 (the
/// hashes kept are the recomputed ones), 7 and 8.3 (the state through its rows and through its snapshot is the same)
#[test]
fn a_state_with_held_amounts_is_undone_and_read_again() {
    let mut chain = sold_past_256_bits();
    let txs: [Vec<Vec<(Address, Ev)>>; 4] = [
        vec![deposited(2, MAX), deposited(2, MAX)],
        vec![deposited(1, pow2(137))],
        vec![deposited(1, MAX)],
        vec![],
    ];
    for (i, txs) in txs.iter().enumerate() {
        // The last block passes the hour, whose value counts the flip.
        chain.waited += if i == 3 { 3_600 } else { 0 };
        let number = chain.number;
        let (book, hashes) = (chain.state.book().clone(), chain.state.hashes());
        let first = chain.block_from(txs).unwrap();
        assert_eq!(chain.state.recompute_hashes(), Ok(first.hashes));
        assert_ne!(first.hashes, hashes);
        chain.state.rollback_to(number).unwrap();
        assert_eq!((chain.state.book(), chain.state.hashes()), (&book, hashes));
        chain.number = number;
        assert_eq!(chain.block_from(txs).unwrap(), first);
    }
    let state = &chain.state;
    assert_eq!(total(&chain, 1).deposited, MAX);
    assert_eq!(total(&chain, 2).deposited, MAX);
    assert_eq!(state.hourly().count(), 1);

    let bytes = state.export_snapshot(&Carries::default()).unwrap();
    let (imported, carries) = DeploymentState::import_snapshot(*state.config(), &bytes).unwrap();
    assert_eq!(imported.hashes(), state.hashes());
    assert_eq!(imported.export_snapshot(&carries).unwrap(), bytes);
    let windows = state
        .book()
        .windows()
        .map(|(m, w)| (*m, w.clone()))
        .collect();
    let cursor = *state.book().cursor();
    let loaded =
        DeploymentState::from_rows(*state.config(), cursor, &state.to_rows(), windows).unwrap();
    assert_eq!(loaded.hashes(), state.hashes());
}

/// Amounts of any size, half of them within a few bits of 2^256.
fn amount() -> impl Strategy<Value = U256> {
    let shift = prop_oneof![0usize..4, 0usize..=255];
    (any::<[u64; 4]>(), shift).prop_map(|(limbs, shift)| U256::from_limbs(limbs) >> shift)
}

proptest! {
    /// Spec: EVENTS 1.5, SYNC 5.4 (each of a flow's sums does not depend on the order of its terms: exact while it fits
    /// 256 bits, else held; the pair's X is not determined when any is held)
    #[test]
    fn a_flows_sums_do_not_depend_on_their_order(
        terms in proptest::collection::vec([amount(), amount(), amount(), amount()], 1..4),
        turn in any::<usize>(),
    ) {
        let flow_of = |[gross_in, gross_out, external_in, external_out]: [U256; 4]| Flow {
            gross_in,
            gross_out,
            external_in,
            external_out,
            ..Flow::default()
        };
        let exact = [0, 1, 2, 3].map(|i| {
            terms.iter().try_fold(U256::ZERO, |sum, term| sum.checked_add(term[i]))
        });
        let expected = Flow {
            unknown: exact.contains(&None),
            ..flow_of(exact.map(|sum| sum.unwrap_or(MAX)))
        };
        let mut turned = terms.clone();
        turned.rotate_left(turn % terms.len());
        for terms in [terms, turned] {
            let mut flow = Flow::default();
            for term in terms {
                flow.add(&flow_of(term));
            }
            prop_assert_eq!(flow, expected);
        }
    }
}
