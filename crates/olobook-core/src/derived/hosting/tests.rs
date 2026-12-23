//! Hosting numbers (ALGORITHMS.md 11), worked out by hand on market 1 (300 ppm, a 5,000 bps share; P1 is P = 1, P2
//! is P = 2): the clone of `owner()` holds a bid of 1,000,000 at 1 and an ask of 500,000 at 2.

use alloy_primitives::{Address, U256};
use num_bigint::BigInt;

use super::*;
use crate::derived::fixtures::*;
use crate::protocol::ids::TokenId;
use crate::state::BalanceRead;
use crate::state::test_support::logs::*;
use crate::state::test_support::periphery_logs::*;

fn u(v: u64) -> U256 {
    U256::from(v)
}

/// The owner deposits `amount` of `token` (id `id`) through the clone: the clone's Ops DEPOSIT, then the Transfer
/// that moves the tokens (EVENTS.md 7.4).
fn deposit_through_clone(chain: &mut Chain, token: Address, id: u32, amount: u64) {
    let op = [
        &[0u8, 5][..],
        &id.to_be_bytes(),
        &U256::from(amount).to_be_bytes::<32>()[16..],
    ]
    .concat();
    chain
        .block_from(&[vec![
            by(book(), ops(clone(), &op)),
            by(token, transfer(owner(), book(), amount)),
        ]])
        .unwrap();
}

/// A clone with a quote deposit of 5,000,000 made before its home market, then its bid (setting market 1 as home,
/// which values the deposit: 11.2), its ask, and bob's sale of 400,000 into the bid at P = 1 (quote 400,000, fee
/// ceil(120) = 120).
fn hosted() -> Chain {
    let mut chain = listed();
    with_clone(&mut chain);
    deposit_through_clone(&mut chain, quote_token(), 2, 5_000_000);
    place(&mut chain, clone(), P1, true, 1_000_000, 1);
    place(&mut chain, clone(), P2, false, 500_000, 2);
    take(&mut chain, bob(), false, 1, 400_000, 400_000, 120);
    chain
}

fn read_all(chain: &mut Chain, balance: impl Fn(TokenId) -> u64) {
    let reads: Vec<_> = chain
        .state
        .accounts()
        .filter(|((who, _), _)| *who == clone())
        .map(|((who, token), _)| BalanceRead {
            owner: *who,
            token_id: *token,
            balance: u(balance(*token)),
        })
        .collect();
    chain.state.set_balances(&reads).unwrap();
}

/// Spec: ALGORITHMS 11.1 (value = balance(quote) + floor(balance(base) × M) + claimable in quote + floor(claimable in
/// base × M) + Σ asks floor(open × M) + Σ bids quoteDown(open, tick); unknown without a current balance row), 2 (M,
/// the mid), 7.1, EVENTS 7.5 (the home market is the clone's first order's)
#[test]
fn a_hostings_value_in_its_home_markets_quote() {
    let mut chain = hosted();
    // The clone's rows were never read.
    assert_eq!(hosting_value(&chain.state, clone()).unwrap(), None);
    read_all(
        &mut chain,
        |token| if token == TokenId(1) { 2_000 } else { 1_000 },
    );
    // M = (1 + 2) / 2 = 1.5. Quote 1,000; base floor(2,000 × 1.5) = 3,000; the bid's claim: proceeds 400,000 base →
    // floor(400,000 × 1.5) = 600,000, part floor(feeDown(400,000, P1, 300) × 0.5) = floor(120 / 2) = 60 quote; the
    // ask floor(500,000 × 1.5) = 750,000; the bid's open quoteDown(600,000, 1) = 600,000.
    let value = 1_000 + 3_000 + 60 + 600_000 + 750_000 + 600_000;
    assert_eq!(
        hosting_value(&chain.state, clone()).unwrap(),
        Some(u(value))
    );
    assert_eq!(hosting_value(&chain.state, owner()).unwrap(), None);
}

/// Spec: ALGORITHMS 11.3 (PnL = value + Σ withdrawn_value − Σ deposited_value; unknown when the value is, when a
/// totals row with a non-zero amount has a null value, or when the clone's money failed to add up), 11.2 (a deposit
/// before the home market is valued when it is set: quote at its amount; a token of neither side stays null)
#[test]
fn a_hostings_pnl() {
    let mut chain = hosted();
    read_all(
        &mut chain,
        |token| if token == TokenId(1) { 2_000 } else { 1_000 },
    );
    let value = hosting_value(&chain.state, clone()).unwrap();
    // 1,954,060 − 5,000,000 deposited (valued 5,000,000 at the home-setting placement).
    let expected = BigInt::from(1_954_060) - BigInt::from(5_000_000);
    assert_eq!(
        hosting_pnl(&chain.state, clone(), value, false).unwrap(),
        Some(expected)
    );
    assert_eq!(
        hosting_pnl(&chain.state, clone(), value, true).unwrap(),
        None
    );
    assert_eq!(
        hosting_pnl(&chain.state, clone(), None, false).unwrap(),
        None
    );
    // A deposit of token 3, of neither side of market 1: its totals row keeps a null value, so the PnL is unknown.
    let y = Address::repeat_byte(0xc3);
    chain.ok(&[vec![market_listed(
        2,
        y,
        quote_token(),
        market_config(2, 3, 2, 300).word(),
    )]]);
    deposit_through_clone(&mut chain, y, 3, 7);
    assert_eq!(
        hosting_pnl(&chain.state, clone(), value, false).unwrap(),
        None
    );
}

/// The strategy's pair `pair_id` of market 1 version 1: its bid at P1 in `bid_pos`, its ask at P2 in `ask_pos`.
fn pair_of(bid_pos: u32, ask_pos: u32) -> Pair {
    Pair {
        bid_pos,
        ask_pos,
        bid_tick: P1,
        ask_tick: P2,
        market: 1,
        version: 1,
    }
}

/// A `Flipped` of market 1 version 1 by the router: the leg on `is_bid`'s side (P1 or P2) grown to `stored` in `pos`.
fn flip(pair_id: u32, is_bid: bool, stored: u64, pos: u32) -> (Address, Ev) {
    let leg = Leg {
        tick: if is_bid { P1 } else { P2 },
        is_bid,
        stored,
        pos,
        market: 1,
        version: 1,
        from_version: 1,
    };
    by(strategy(), flipped(router(), pair_id, leg))
}

/// Spec: ALGORITHMS 11.4 (flips = the strategy's `retired_flips` + Σ over its live pairs of bid flips + ask flips;
/// roundTrips = `retired_round_trips` + Σ min(bid flips, ask flips)); EVENTS 5.6 (each Flipped counts on its side; a
/// PairCancelled retires the pair's counts)
#[test]
fn flips_and_round_trips_add_the_retired_counts() {
    let mut chain = listed();
    with_clone(&mut chain);
    assert_eq!(flip_counts(&chain.state, strategy()).unwrap(), Some((0, 0)));
    assert_eq!(flip_counts(&chain.state, bob()).unwrap(), None);
    let leg = |tick, is_bid, amount, pos| {
        by(
            book(),
            placed(clone(), Word::new(tick, is_bid, amount, pos).word()),
        )
    };
    chain
        .block_from(&[vec![
            leg(P1, true, 2_000_000, 1),
            leg(P2, false, 2_000_000, 2),
            leg(P1, true, 1_000_000, 3),
            leg(P2, false, 1_000_000, 4),
            by(strategy(), pair_set(1, pair_of(1, 2))),
            by(strategy(), pair_set(2, pair_of(3, 4))),
        ]])
        .unwrap();
    // Pair 1: its bid sold into whole, the ask grown by 2,000,000; then the ask bought whole (quote 8,000,000), a
    // bid rested again: bid flips 1, ask flips 1.
    take(&mut chain, bob(), false, 1, 2_000_000, 2_000_000, 600);
    let claim =
        |word: Word, proceeds: u64| by(book(), claimed(clone(), word.word(), U256::from(proceeds)));
    let modify = |word: Word| by(book(), modified(clone(), word.same_tick().word()));
    chain
        .block_from(&[vec![
            claim(Word::new(P1, true, 2_000_000, 1), 2_000_000),
            modify(Word::new(P2, false, 4_000_000, 2)),
            flip(1, false, 4_000_000, 2),
        ]])
        .unwrap();
    take(&mut chain, bob(), true, 2, 4_000_000, 8_000_000, 2_400);
    chain
        .block_from(&[vec![
            claim(Word::new(P2, false, 4_000_000, 2), 8_000_000),
            leg(P1, true, 3_000_000, 1),
            flip(1, true, 3_000_000, 1),
        ]])
        .unwrap();
    // Pair 2: its bid sold into whole, the ask grown by 1,000,000: ask flips 1.
    take(&mut chain, bob(), false, 3, 1_000_000, 1_000_000, 300);
    chain
        .block_from(&[vec![
            claim(Word::new(P1, true, 1_000_000, 3), 1_000_000),
            modify(Word::new(P2, false, 2_000_000, 4)),
            flip(2, false, 2_000_000, 4),
        ]])
        .unwrap();
    // Flips (1 + 1) + (0 + 1) = 3; round trips min(1, 1) + min(0, 1) = 1.
    assert_eq!(flip_counts(&chain.state, strategy()).unwrap(), Some((3, 1)));
    // Pair 1 cancelled: retired flips 2 and round trips 1, pair 2's still live; the same totals.
    chain
        .block_from(&[vec![by(strategy(), pair_cancelled(1, pair_of(1, 2)))]])
        .unwrap();
    let s = chain.state.book().strategy(strategy()).unwrap();
    assert_eq!((s.retired_flips, s.retired_round_trips), (2, 1));
    assert_eq!(flip_counts(&chain.state, strategy()).unwrap(), Some((3, 1)));
}

/// Spec: ALGORITHMS 11.3 (PnL adds Σ withdrawn_value), 11.2 (a withdrawal of the home market's quote is valued at its
/// amount); EVENTS 7.4
#[test]
fn a_withdrawal_adds_its_value_to_the_pnl() {
    let mut chain = hosted();
    // The owner withdraws 1,000,000 quote from the clone: the Transfer, the book's Withdraw, the clone's Withdrew.
    chain
        .block_from(&[vec![
            by(quote_token(), transfer(book(), owner(), 1_000_000)),
            by(book(), withdraw(clone(), quote_token(), owner(), 1_000_000)),
            by(clone(), withdrew(owner(), quote_token(), 1_000_000)),
        ]])
        .unwrap();
    read_all(
        &mut chain,
        |token| if token == TokenId(1) { 2_000 } else { 1_000 },
    );
    let value = hosting_value(&chain.state, clone()).unwrap();
    assert_eq!(value, Some(u(1_954_060)));
    // 1,954,060 + 1,000,000 withdrawn − 5,000,000 deposited.
    let expected = BigInt::from(1_954_060 + 1_000_000) - BigInt::from(5_000_000);
    assert_eq!(
        hosting_pnl(&chain.state, clone(), value, false).unwrap(),
        Some(expected)
    );
}

/// Spec: ALGORITHMS 11.3 (PnL is unknown when `brokers.unknown_transfers > 0`); EVENTS 7.4 (a Transfer that may or may
/// not be the clone's: the clone's DEPOSIT of 5 and a Transfer of 2,000,000 that the owner's own bid also explains)
#[test]
fn an_unknown_transfer_makes_the_pnl_unknown() {
    let mut chain = hosted();
    let op = [
        &[0u8, 5][..],
        &2u32.to_be_bytes(),
        &U256::from(5u8).to_be_bytes::<32>()[16..],
    ]
    .concat();
    chain
        .block_from(&[vec![
            by(book(), ops(clone(), &op)),
            by(quote_token(), transfer(owner(), book(), 2_000_000)),
            by(
                book(),
                placed(owner(), Word::new(P1, true, 2_000_000, 9).word()),
            ),
        ]])
        .unwrap();
    assert_eq!(
        chain
            .state
            .book()
            .broker(clone())
            .unwrap()
            .unknown_transfers,
        1
    );
    read_all(
        &mut chain,
        |token| if token == TokenId(1) { 2_000 } else { 1_000 },
    );
    let value = hosting_value(&chain.state, clone()).unwrap();
    assert!(value.is_some());
    assert_eq!(
        hosting_pnl(&chain.state, clone(), value, false).unwrap(),
        None
    );
}

/// Spec: ALGORITHMS 11.1 (over the clone's own address and its records in the home market, not the owner's other
/// accounts; flip-pending records' claimables included), 7.3
#[test]
fn a_hostings_value_counts_the_clones_records_alone_flip_pending_ones_included() {
    // The clone of `hosted()`, its bid and ask placed in one transaction as pair 1's legs (EVENTS.md 5.6), its strategy
    // enabled and seated with claim and amend.
    let mut chain = listed();
    with_clone(&mut chain);
    deposit_through_clone(&mut chain, quote_token(), 2, 5_000_000);
    let leg = |tick, is_bid, amount, pos| {
        by(
            book(),
            placed(clone(), Word::new(tick, is_bid, amount, pos).word()),
        )
    };
    chain
        .block_from(&[vec![
            leg(P1, true, 1_000_000, 1),
            leg(P2, false, 500_000, 2),
            by(strategy(), pair_set(1, pair_of(1, 2))),
            by(strategy(), policy_set(true, 10_000)),
            by(clone(), delegate_added(strategy(), u64::MAX, 1, 10, true)),
        ]])
        .unwrap();
    take(&mut chain, bob(), false, 1, 400_000, 400_000, 120);
    // The owner's own ask in market 1.
    place(&mut chain, owner(), P2, false, 300_000, 7);
    read_all(
        &mut chain,
        |token| if token == TokenId(1) { 2_000 } else { 1_000 },
    );
    // The bid: 400,000 filled (at least 10,000), 600,000 open; it grows the ask from 500,000 to 900,000.
    let bid = (
        crate::protocol::ids::MarketId(1),
        crate::protocol::ids::VersionNo(1),
        crate::protocol::ids::Pos(1),
    );
    let jit = crate::derived::balances::flip_pending(&chain.state, bid).unwrap();
    assert_eq!(
        jit.map(|j| (j.open, j.stored)),
        Some((u(500_000), u(900_000)))
    );
    // The same 1,954,060 as `hosted()`'s: the owner's ask is not the clone's, and the flip-pending claim still counts.
    assert_eq!(
        hosting_value(&chain.state, clone()).unwrap(),
        Some(u(1_954_060))
    );
}

/// Spec: ALGORITHMS 11.1 (with an ask of 1 at the grid's top alone, M = 999,999 × 10^30: a base balance of 2^136 makes
/// a value of (2^136 + 1) × M, one of 2^137 a value past 256 bits, unknown), 11.2, 11.3 (a deposit worth more than 256
/// bits has no value, so the PnL is unknown; one of 2^136 has: 2^136 × M)
#[test]
fn a_value_past_256_bits_is_unknown() {
    let m = U256::from(999_999u32) * U256::from(10u8).pow(U256::from(30u8));
    for (exp, fits) in [(136, true), (137, false)] {
        let amount = U256::from(1u8) << exp;
        let mut chain = listed();
        with_clone(&mut chain);
        place(&mut chain, clone(), 66_599_999, false, 1, 1);
        let deposit = [&[0u8, 5, 0, 0, 0, 1][..], &[0; 16]].concat();
        let tx = vec![
            by(book(), ops(clone(), &deposit)),
            by(base_token(), transfer_of(owner(), book(), amount)),
        ];
        chain.block_from(&[tx]).unwrap();
        let read = |token, balance| BalanceRead {
            owner: clone(),
            token_id: TokenId(token),
            balance,
        };
        chain
            .state
            .set_balances(&[read(1, amount), read(2, U256::ZERO)])
            .unwrap();
        let value = hosting_value(&chain.state, clone()).unwrap();
        assert_eq!(value, fits.then(|| (amount + u(1)) * m));
        let pnl = hosting_pnl(&chain.state, clone(), Some(u(5)), false).unwrap();
        let deposited = BigInt::from(big(amount)) * BigInt::from(big(m));
        assert_eq!(pnl, fits.then(|| BigInt::from(5) - deposited));
    }
}

/// Spec: ALGORITHMS 11.1 (`floor(claimable in base × M)` once over the clone's claims: two bids at P1 sold 3 each, with
/// an ask at P2 making M = 1.5, claim floor(6 × 1.5) = 9, not 2 × floor(4.5); each claim's part of its fee, 0, the bids'
/// open 97 each at P1 and the ask's floor(10 × 1.5) = 15: 9 + 194 + 15)
#[test]
fn the_base_claims_are_valued_together() {
    let mut chain = listed();
    with_clone(&mut chain);
    place(&mut chain, clone(), P1, true, 100, 1);
    place(&mut chain, clone(), P1, true, 100, 2);
    place(&mut chain, clone(), P2, false, 10, 3);
    // A sell of 3 at P = 1: quote 3, fee ceil(0.0009) = 1.
    take(&mut chain, bob(), false, 1, 3, 3, 1);
    take(&mut chain, bob(), false, 2, 3, 3, 1);
    read_all(&mut chain, |_| 0);
    assert_eq!(
        hosting_value(&chain.state, clone()).unwrap(),
        Some(u(9 + 194 + 15))
    );
}
