//! ACCEPTANCE.md 2, scenario A, the rest of what its steps write, worked by hand. Market 1 charges 300 ppm with a
//! 5,000 bps share, P1 is P = 1 and P2 is P = 2, so quoteUp and quoteDown are the amounts themselves:
//!
//! - A7 claims the 1,500,000 bought at A6: fee ceil(1,500,000 × 300 / 10^6) = 450, the maker's part
//!   floor(450 × 5,000 / 10,000) = 225; with A5's 75 of A4's 150 fee, the pot holds 75 + 225 = 300;
//! - A11 posts bids of 2,000,000 and 1,000,000 at P1: two new records, seq 1, escrows 3,000,000 quote;
//! - A12 sells 500,000 into index 0 (fee 150); A13 modifies it to an ask of 1,000,000 at P2: one row, seq 0, paying
//!   500,000 base and the part floor(150 / 2) = 75 quote, refunding 1,500,000 quote, escrowing 1,000,000 base;
//! - A14 sets the strategy's policy and seats it on C;
//! - A15 fills C's bid b of 2,000,000 at P1 (fee 600), C's record and fill attributed to O (EVENTS.md 1.4);
//! - A16's claim of b pays C 2,000,000 base and the part 300 quote.

use alloy_primitives::{Address, U256};

use super::logs::*;
use super::pool::P1;
use super::scenario_a::played;
use crate::protocol::ids::{MarketId, Pos, Slot, TokenId, VersionNo};
use crate::state::Flow;
use crate::state::rows::OrderEventKind;
use crate::state::types::Delegate;

fn owner() -> Address {
    Address::repeat_byte(0x0a)
}
fn clone() -> Address {
    Address::repeat_byte(0xc1)
}
fn strategy() -> Address {
    Address::repeat_byte(0x5a)
}

fn u(n: u64) -> U256 {
    U256::from(n)
}

/// Spec: ACCEPTANCE 2 (A7, A11, A13: the rows' seq and amounts; index 0's totals); EVENTS 4.7, 4.12, 4.13; OI 5.5
/// (the pot: the fee less the maker's part)
#[test]
fn scenario_a_rows_and_totals() {
    let chain = played();
    let a7: Vec<_> = (chain.output(106).rows.order_events.iter())
        .map(|r| (r.kind, r.seq, r.filled_paid, r.fee, r.maker_part))
        .collect();
    assert_eq!(
        a7,
        vec![
            (OrderEventKind::Claim, 0, u(1_500_000), u(450), u(225)),
            (
                OrderEventKind::Cancel,
                0,
                U256::ZERO,
                U256::ZERO,
                U256::ZERO
            )
        ]
    );
    let mut at_a7 = chain.state.clone();
    at_a7.rollback_to(106).unwrap();
    assert_eq!(at_a7.book().fee_pot(TokenId(2)), u(300));

    let a11: Vec<_> = (chain.output(110).rows.order_events.iter())
        .map(|r| (r.sub_index, r.seq, r.owner, r.escrow))
        .collect();
    assert_eq!(
        a11,
        vec![(0, 1, owner(), u(2_000_000)), (1, 1, owner(), u(1_000_000))]
    );
    let a13: Vec<_> = (chain.output(112).rows.order_events.iter())
        .map(|r| {
            (
                r.sub_index,
                r.seq,
                r.proceeds,
                r.maker_part,
                r.refund,
                r.escrow,
            )
        })
        .collect();
    assert_eq!(
        a13,
        vec![(0, 0, u(500_000), u(75), u(1_500_000), u(1_000_000))]
    );
    let slot = (MarketId(1), VersionNo(1), clone(), Slot(7));
    let orders = &chain.state.book().slot(slot).unwrap().orders;
    let index0 = orders[0].as_ref().unwrap();
    assert_eq!(
        (index0.maker_part_total, index0.claimed_total, index0.owner),
        (u(75), u(500_000), owner())
    );
    assert_eq!(orders[1].as_ref().unwrap().owner, owner());
}

/// Spec: SYNC 5.4 (A11: G − 3,000,000 quote of the escrows; A13: G + 500,000 base and + 1,500,075 quote, − 1,000,000
/// base; A16: C's quote is the claim's maker part, 300)
#[test]
fn scenario_a_flows() {
    let chain = played();
    let flow = |block, token| {
        chain
            .output(block)
            .flows
            .get(&(clone(), TokenId(token)))
            .copied()
    };
    let gross = |gross_in: u64, gross_out: u64| {
        Some(Flow {
            gross_in: u(gross_in),
            gross_out: u(gross_out),
            ..Flow::default()
        })
    };
    assert_eq!(flow(110, 2), gross(0, 3_000_000));
    assert_eq!(flow(110, 1), None);
    assert_eq!(flow(112, 1), gross(500_000, 1_000_000));
    assert_eq!(flow(112, 2), gross(1_500_075, 0));
    assert_eq!(flow(115, 2), gross(300, 0));
}

/// Spec: EVENTS 5.6 (A14: PolicySet writes the policy: enabled, minEligibleFilled), 5.4 (DelegateAdded seats the strategy: generation,
/// expiry, actions and all_markets as logged, not retired, no permission or inflow)
#[test]
fn scenario_a_policy_and_seat() {
    let chain = played();
    let s = chain.state.book().strategy(strategy()).unwrap();
    assert_eq!((s.enabled, s.min_eligible_filled), (true, U256::ZERO));
    assert_eq!(
        chain.state.book().delegate((clone(), strategy())),
        Some(&Delegate {
            generation: 1,
            expiry: u64::MAX,
            actions: 9,
            all_markets: true,
            retired: false,
            market_permissions: Default::default(),
            inflow: Default::default(),
        })
    );
}

/// Spec: EVENTS 1.4 (a clone's orders and fills are attributed to its owner: A15's record at position 2 and its fill
/// row, maker C, owner O), 4.6, 4.11 (`self_trade`: the taker's owner is the order's: C takes O's own ask)
#[test]
fn a_clones_orders_and_takes_are_its_owners() {
    let mut chain = played();
    let mut at_a15 = chain.state.clone();
    at_a15.rollback_to(114).unwrap();
    let b = at_a15
        .book()
        .position((MarketId(1), VersionNo(1), Pos(2)))
        .unwrap();
    assert_eq!((b.maker, b.owner), (clone(), owner()));
    let fills: Vec<_> = (chain.output(114).rows.fills.iter())
        .map(|f| (f.maker, f.owner, f.self_trade))
        .collect();
    assert_eq!(fills, vec![(clone(), owner(), false)]);

    // O rests an ask of its own at position 3; C takes it: the taker's owner is O, the order's owner too.
    chain.ok(&[vec![placed(
        owner(),
        Word::new(P1, false, 1_000_000, 3).word(),
    )]]);
    let take = TakeEv {
        key: market_key(1, 1),
        taker: clone(),
        buy: true,
        count: 1,
        base: 1_000_000,
        quote: 1_000_000,
        fee: 300,
        fills: pool_fills(&[(3, 0, 1_000_000)]),
    };
    let out = chain.ok(&[vec![take.ev()]]);
    let fills: Vec<_> = (out.rows.fills.iter())
        .map(|f| (f.maker, f.owner, f.self_trade))
        .collect();
    assert_eq!(fills, vec![(owner(), owner(), true)]);
    assert_eq!(out.rows.takes[0].owner, owner());
}
