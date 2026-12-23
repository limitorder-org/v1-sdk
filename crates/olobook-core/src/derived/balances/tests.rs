//! Claimable, internal balance, locked and flip-pending (ALGORITHMS.md 7), worked out by hand on market 1: 300 ppm,
//! a 5,000 bps share, minQuote 1, spacing 1; P1 is P = 1, P15 is P = 1.5, P16 is P = 1.6, P2 is P = 2. Pair 1 of the
//! clone of `owner()` has its bid leg in position 1 and its ask leg in position 2.

use alloy_primitives::U256;

use super::*;
use crate::derived::fixtures::*;
use crate::protocol::ids::{MarketId, Pos, Slot, Tick, TokenId, VersionNo};
use crate::state::BalanceRead;
use crate::state::test_support::logs::*;
use crate::state::test_support::periphery_logs::*;
use crate::state::test_support::set_opens_for_test;

fn u(v: u64) -> U256 {
    U256::from(v)
}

fn read(chain: &mut Chain, owner: alloy_primitives::Address, token: u32, balance: u64) {
    let read = BalanceRead {
        owner,
        token_id: TokenId(token),
        balance: u(balance),
    };
    chain.state.set_balances(&[read]).unwrap();
}

fn balance_in(all: &[Balance], token: u32) -> Balance {
    all.iter()
        .find(|b| b.token == TokenId(token))
        .unwrap()
        .clone()
}

/// Spec: ALGORITHMS 7.1 (a pool ask's claimable `quoteDown(unclaimed, tick) + part` in quote), 7.2 (book balance
/// unknown unless every row is current, internal = book + claimable, locked: an ask's open, a bid's
/// quoteDown(open, tick)); SCHEMA 3.7; EVENTS 1.8
#[test]
fn an_owners_claimable_locked_and_internal_balance() {
    let mut chain = listed();
    place(&mut chain, alice(), P2, false, 1_000_000, 2);
    place(&mut chain, alice(), P1, true, 1_000_000, 3);
    // Bob buys 400,000 of the ask at P = 2: quote 800,000, fee 240.
    take(&mut chain, bob(), true, 2, 400_000, 800_000, 240);
    let all = balances(&chain.state, alice()).unwrap();
    let (base, quote) = (balance_in(&all, 1), balance_in(&all, 2));
    // Claimable: quoteDown(400,000, 2) = 800,000, part floor(feeDown(400,000, P2, 300) × 0.5) = floor(240 / 2) = 120.
    assert_eq!((base.claimable, quote.claimable), (U256::ZERO, u(800_120)));
    // Locked: the ask's open 600,000 base; the bid's quoteDown(1,000,000, 1) = 1,000,000 quote.
    assert_eq!((base.locked, quote.locked), (u(600_000), u(1_000_000)));
    // The rows the placements touched were never read: the book balance and the internal one are unknown.
    assert_eq!((quote.book, quote.internal), (None, None));
    let rows: Vec<_> = chain.state.accounts().map(|(key, _)| *key).collect();
    for (owner, token) in rows {
        read(&mut chain, owner, token.0, 5_000_000);
    }
    let quote = balance_in(&balances(&chain.state, alice()).unwrap(), 2);
    assert_eq!(
        (quote.book, quote.internal),
        (Some(u(5_000_000)), Some(u(5_800_120)))
    );
    // A later event touches alice's quote account: its read is older than the touch, so unknown again.
    place(&mut chain, alice(), P1, true, 1_000, 4);
    let quote = balance_in(&balances(&chain.state, alice()).unwrap(), 2);
    assert_eq!(quote.book, None);
}

/// P = 1.6: d = 38, j = 60,000.
const P16: u32 = 34_260_000;

/// Claim (8) and amend (2): a flip into a resting leg (ALGORITHMS.md 7.3 condition 5).
const CLAIM_AMEND: u16 = 10;
/// Claim (8) and place (1): a flip into an empty leg.
const CLAIM_PLACE: u16 = 9;

/// Pair 1 hosted on market 1 as listed: a bid of 2,000,000 at P1 and an ask of 2,000,000 at P2.
fn hosted(policy: Ev, seat: Ev) -> Chain {
    hosted_pair(
        listed(),
        (policy, seat),
        [(P1, 2_000_000, 1), (P2, 2_000_000, 2)],
    )
}

/// Bob buys `units` of the ask at P2 in position 2: quote 2 × units, fee 2 × units × 300 / 10^6 (whole for the amounts
/// used).
fn buy_ask(chain: &mut Chain, units: u32) {
    let quote = 2 * u64::from(units);
    take(chain, bob(), true, 2, units, quote, quote * 300 / 1_000_000);
}

/// Bob sells `units` into the bid at P1 in position 1: quote units, fee units × 300 / 10^6.
fn sell_bid(chain: &mut Chain, units: u32) {
    let quote = u64::from(units);
    take(
        chain,
        bob(),
        false,
        1,
        units,
        quote,
        quote * 300 / 1_000_000,
    );
}

fn pending(chain: &Chain, pos: u32) -> Option<FlipJit> {
    flip_pending(&chain.state, (MarketId(1), VersionNo(1), Pos(pos))).unwrap()
}

/// Pair 1's JIT order in version 1: on `is_bid`'s side at `tick` in position `pos`, growing `open` to `stored`.
fn jit(is_bid: bool, (tick, pos): (u32, u32), open: u64, stored: u64) -> FlipJit {
    FlipJit {
        clone: clone(),
        strategy: strategy(),
        pair_id: 1,
        pair_version: VersionNo(1),
        is_bid,
        tick: Tick(tick),
        pos: Pos(pos),
        open: u(open),
        stored: u(stored),
    }
}

/// Spec: ALGORITHMS 7.3 (condition 2: a leg with `unclaimed > 0`; condition 4 for a filled ask leg: `n` the stored
/// amount of the largest `x` with `quoteUp(x, O's tick) ≤ quoteDown(r.unclaimed, r's tick) + quoteDown(o, O's tick)`;
/// the JIT order on `O`'s side at `O`'s tick, of size `n − o`), 7.2 (a flip-pending record's claim counts as
/// flip-pending, as 7.1 counts claimable: an ask's `quoteDown(unclaimed, tick) + part` in quote, and is not
/// claimable); API 6.1 (`flipPending`)
#[test]
fn an_ask_legs_fill_grows_the_bid_leg_by_its_proceeds() {
    let mut chain = hosted(policy_set(true, 0), seat(u64::MAX, CLAIM_AMEND, true));
    // Nothing filled: no leg has unclaimed fills.
    assert_eq!((pending(&chain, 1), pending(&chain, 2)), (None, None));
    // Bob buys 1,000,000 of the ask: quote 2,000,000, fee 600.
    buy_ask(&mut chain, 1_000_000);
    // quoteDown(1,000,000, 2) + quoteDown(2,000,000, 1) = 4,000,000 = quoteUp(4,000,000, 1): n = 4,000,000.
    let expected = jit(true, (P1, 1), 2_000_000, 4_000_000);
    assert_eq!(pending(&chain, 2), Some(expected));
    assert_eq!(expected.size(), u(2_000_000));
    // The bid leg has no fills.
    assert_eq!(pending(&chain, 1), None);
    let key = (MarketId(1), VersionNo(1), Pos(2));
    assert_eq!(
        flip_pending_records(&chain.state, owner()).unwrap(),
        vec![(key, expected)]
    );
    // The ask's claim: quoteDown(1,000,000, 2) = 2,000,000 and part floor(feeDown(1,000,000, P2, 300) × 0.5) = 300.
    let quote = balance_in(&balances(&chain.state, owner()).unwrap(), 2);
    assert_eq!(
        (quote.claimable, quote.flip_pending),
        (U256::ZERO, u(2_000_300))
    );
}

/// Spec: ALGORITHMS 7.3 (condition 4 for a filled bid leg: `n` the stored amount of `o + r.unclaimed`), 7.2 (a bid's
/// flip-pending claim: `unclaimed` in base, the part in quote)
#[test]
fn a_bid_legs_fill_grows_the_ask_leg_by_its_base() {
    let mut chain = hosted(policy_set(true, 0), seat(u64::MAX, CLAIM_AMEND, true));
    // Bob sells 1,000,000 into the bid: quote 1,000,000, fee 300.
    sell_bid(&mut chain, 1_000_000);
    // 2,000,000 + 1,000,000.
    assert_eq!(
        pending(&chain, 1),
        Some(jit(false, (P2, 2), 2_000_000, 3_000_000))
    );
    let all = balances(&chain.state, owner()).unwrap();
    // Part floor(300 × 0.5) = 150.
    let (base, quote) = (balance_in(&all, 1), balance_in(&all, 2));
    assert_eq!(
        (base.flip_pending, quote.flip_pending),
        (u(1_000_000), u(150))
    );
    assert_eq!((base.claimable, quote.claimable), (U256::ZERO, U256::ZERO));
}

/// Spec: ALGORITHMS 7.3 (a flip-pending leg and the JIT order its flip shows: on `O`'s side at `O`'s tick, in the
/// market's current version, of size `n − o`), 7.2 (what its claim pays, counted as 7.1 counts claimable: an ask's
/// `quoteDown(unclaimed, tick)` and part in quote, a bid's `unclaimed` in base and part in quote; the part at the fee
/// of the record's version, 6)
#[test]
fn a_flip_pending_leg_shows_its_claim_and_its_jit() {
    let leg = |chain: &Chain, pos: u32| {
        flip_pending_leg(&chain.state, (MarketId(1), VersionNo(1), Pos(pos))).unwrap()
    };
    // The ask leg, 1,000,000 bought: quoteDown(1,000,000, 2) = 2,000,000 and part floor(600 × 0.5) = 300; the JIT bid
    // of `an_ask_legs_fill_grows_the_bid_leg_by_its_proceeds`.
    let mut chain = hosted(policy_set(true, 0), seat(u64::MAX, CLAIM_AMEND, true));
    assert_eq!(leg(&chain, 2), None);
    buy_ask(&mut chain, 1_000_000);
    assert_eq!(
        leg(&chain, 2),
        Some(FlipPendingLeg {
            key: (MarketId(1), VersionNo(1), Pos(2)),
            incarnation: 1,
            is_bid: false,
            unclaimed: u(1_000_000),
            base: U256::ZERO,
            quote: u(2_000_300),
            jit: jit(true, (P1, 1), 2_000_000, 4_000_000),
            jit_version: VersionNo(1),
        })
    );
    // The bid leg, 1,000,000 sold into it: base 1,000,000 and part floor(300 × 0.5) = 150; the JIT ask of
    // `a_bid_legs_fill_grows_the_ask_leg_by_its_base`.
    let mut chain = hosted(policy_set(true, 0), seat(u64::MAX, CLAIM_AMEND, true));
    sell_bid(&mut chain, 1_000_000);
    assert_eq!(
        leg(&chain, 1),
        Some(FlipPendingLeg {
            key: (MarketId(1), VersionNo(1), Pos(1)),
            incarnation: 1,
            is_bid: true,
            unclaimed: u(1_000_000),
            base: u(1_000_000),
            quote: u(150),
            jit: jit(false, (P2, 2), 2_000_000, 3_000_000),
            jit_version: VersionNo(1),
        })
    );
    // The pair in version 1 once version 2 (500 ppm) is current: the JIT in version 2; the ask's part still at version
    // 1's 300 ppm, so 2,000,000 + 300.
    let mut chain = hosted(policy_set(true, 0), seat(u64::MAX, 15, true));
    fee_changed(&mut chain);
    buy_ask(&mut chain, 1_000_000);
    assert_eq!(
        leg(&chain, 2).map(|l| (l.quote, l.jit, l.jit_version)),
        Some((
            u(2_000_300),
            jit(true, (P1, 1), 2_000_000, 4_000_000),
            VersionNo(2)
        ))
    );
}

/// Spec: ALGORITHMS 7.3 (condition 1: a strategy whose policy is enabled, the clone not paused; condition 2: a leg of a
/// live pair, at a position bound to it; condition 5: the strategy's seat, not retired, `expiry > now`, the market
/// allowed, claim and amend when `O` rests; each against the same leg with the condition met)
#[test]
fn each_condition_of_a_flip_can_refuse_it() {
    let filled = |policy: Ev, seat: Ev| {
        let mut chain = hosted(policy, seat);
        buy_ask(&mut chain, 1_000_000);
        chain
    };
    let flips = |chain: &Chain| pending(chain, 2) == Some(jit(true, (P1, 1), 2_000_000, 4_000_000));
    let enabled = || policy_set(true, 0);
    let good = || seat(u64::MAX, CLAIM_AMEND, true);
    assert!(flips(&filled(enabled(), good())));

    // 1. The policy disabled; the clone paused, then unpaused.
    assert_eq!(pending(&filled(policy_set(false, 0), good()), 2), None);
    let mut chain = filled(enabled(), good());
    chain
        .block_from(&[vec![by(clone(), paused_set(true))]])
        .unwrap();
    assert_eq!(pending(&chain, 2), None);
    chain
        .block_from(&[vec![by(clone(), paused_set(false))]])
        .unwrap();
    assert!(flips(&chain));

    // 2. A record of the clone at a position no pair log bound; the pair cancelled.
    let mut chain = filled(enabled(), good());
    place(&mut chain, clone(), P2, false, 1_000_000, 3);
    take(&mut chain, bob(), true, 3, 1_000_000, 2_000_000, 600);
    assert_eq!(pending(&chain, 3), None);
    let pair = Pair {
        bid_pos: 1,
        ask_pos: 2,
        bid_tick: P1,
        ask_tick: P2,
        market: 1,
        version: 1,
    };
    chain
        .block_from(&[vec![by(strategy(), pair_cancelled(1, pair))]])
        .unwrap();
    assert_eq!(pending(&chain, 2), None);

    // 5. No seat of the strategy (Carol's instead); the seat retired.
    let carols = delegate_added(carol(), u64::MAX, 1, CLAIM_AMEND, true);
    assert_eq!(pending(&filled(enabled(), carols), 2), None);
    let mut chain = filled(enabled(), good());
    chain
        .block_from(&[vec![by(clone(), delegate_retired(strategy(), 1))]])
        .unwrap();
    assert_eq!(pending(&chain, 2), None);
    // The fill in block 104: now = T0 + 12 × (104 − 99); a seat expiring now is expired, one expiring after is not.
    let now = T0 + 60;
    let at_now = filled(enabled(), seat(now, CLAIM_AMEND, true));
    assert_eq!(at_now.state.book().cursor().time, now);
    assert_eq!(pending(&at_now, 2), None);
    assert!(flips(&filled(enabled(), seat(now + 1, CLAIM_AMEND, true))));
    // The market not allowed, then allowed by its permission.
    let mut chain = filled(enabled(), seat(u64::MAX, CLAIM_AMEND, false));
    assert_eq!(pending(&chain, 2), None);
    chain
        .block_from(&[vec![by(clone(), market_permission(strategy(), 1, 1, true))]])
        .unwrap();
    assert!(flips(&chain));
    // Without amend, or without claim.
    for actions in [8, 2] {
        let chain = filled(enabled(), seat(u64::MAX, actions, true));
        assert_eq!(pending(&chain, 2), None, "{actions}");
    }
}

/// Spec: ALGORITHMS 7.3 (condition 3: not "nothing to flip": a leg goes on its own when its `unclaimed > 0` and its
/// `open` is 0 or its `unclaimed ≥ minEligibleFilled`; a leg passes when the other leg goes; so a pair whose two legs
/// filled has two flip-pending legs, each judged against the other as it is now)
#[test]
fn nothing_flips_until_a_leg_goes_on_its_own() {
    let policy = || policy_set(true, 1_500_000);
    let mut chain = hosted(policy(), seat(u64::MAX, CLAIM_AMEND, true));
    // The ask: 1,000,000 filled, below the minimum, and 1,000,000 open.
    buy_ask(&mut chain, 1_000_000);
    assert_eq!(pending(&chain, 2), None);
    // The bid: 1,000,000 filled, 1,000,000 open. Neither goes.
    sell_bid(&mut chain, 1_000_000);
    assert_eq!((pending(&chain, 1), pending(&chain, 2)), (None, None));
    // The bid: 1,500,000 filled, 500,000 open. It goes, and the ask with it.
    sell_bid(&mut chain, 500_000);
    // The bid's flip grows the ask from 1,000,000 by 1,500,000.
    assert_eq!(
        pending(&chain, 1),
        Some(jit(false, (P2, 2), 1_000_000, 2_500_000))
    );
    // The ask's: quoteDown(1,000,000, 2) + quoteDown(500,000, 1) = 2,500,000 for the bid.
    assert_eq!(
        pending(&chain, 2),
        Some(jit(true, (P1, 1), 500_000, 2_500_000))
    );

    // An ask filled whole goes below the minimum: its open is 0.
    let mut chain = hosted(
        policy_set(true, 3_000_000),
        seat(u64::MAX, CLAIM_AMEND, true),
    );
    buy_ask(&mut chain, 2_000_000);
    // quoteDown(2,000,000, 2) + 2,000,000.
    assert_eq!(
        pending(&chain, 2),
        Some(jit(true, (P1, 1), 2_000_000, 6_000_000))
    );
}

/// Spec: ALGORITHMS 7.3 (condition 4: `n > o`, and `n` worth the market's minQuote at `O`'s tick, OLO_INDEXING 1.2;
/// condition 5: claim and place when `O` is empty)
#[test]
fn a_flip_must_grow_the_other_leg_to_a_size_the_book_rests() {
    // A bid of 2,000,000 at P = 1.5, an ask of 2,000,000 at P = 1.6. Bob buys 1 of the ask: quote ceil(1.6) = 2, fee
    // ceil(1.6 × 300 / 10^6) = 1.
    let mut chain = hosted_pair(
        listed(),
        (policy_set(true, 0), seat(u64::MAX, CLAIM_AMEND, true)),
        [(P15, 2_000_000, 1), (P16, 2_000_000, 2)],
    );
    take(&mut chain, bob(), true, 2, 1, 2, 1);
    // quoteDown(1, 1.6) + quoteDown(2,000,000, 1.5) = 3,000,001; quoteUp(2,000,001, 1.5) = 3,000,002 is above it, so
    // n = 2,000,000 = o.
    assert_eq!(pending(&chain, 2), None);
    // Another 1: unclaimed 2, quoteDown(2, 1.6) = 3; 3,000,003 = quoteUp(2,000,002, 1.5).
    take(&mut chain, bob(), true, 2, 1, 2, 1);
    assert_eq!(
        pending(&chain, 2),
        Some(jit(true, (P15, 1), 2_000_000, 2_000_002))
    );

    // An empty ask leg: a bid of 3,000,000 at P1 alone, Bob sells 1,000,000 into it. n = 1,000,000 is worth 2,000,000
    // at P2: a minQuote of 2,000,000 rests it, one of 2,000,001 does not.
    let with_min = |min_quote: u64, actions: u16| {
        let market = Config {
            min_quote,
            ..market_config(1, 1, 2, 300)
        };
        let mut chain = hosted_pair(
            listed_as(market),
            (policy_set(true, 0), seat(u64::MAX, actions, true)),
            [(P1, 3_000_000, 1), (P2, 0, 2)],
        );
        sell_bid(&mut chain, 1_000_000);
        pending(&chain, 1)
    };
    assert_eq!(
        with_min(2_000_000, CLAIM_PLACE),
        Some(jit(false, (P2, 2), 0, 1_000_000))
    );
    assert_eq!(with_min(2_000_001, CLAIM_PLACE), None);
    // An empty leg needs place: claim and amend are not enough.
    assert_eq!(with_min(2_000_000, CLAIM_AMEND), None);
}

/// Spec: ALGORITHMS 7.3 (condition 5: every action the pair's flip calls, both legs counted; with
/// the bid filled to `open` 0, the ask resting and both legs filled, the flip amends the ask by the bid's base,
/// claiming the bid, then rests the ask's proceeds as a new bid: claim, amend and place)
#[test]
fn a_flip_needs_the_actions_of_both_its_legs() {
    let filled = |actions: u16| {
        let mut chain = hosted(policy_set(true, 0), seat(u64::MAX, actions, true));
        // The bid: all of its 2,000,000 sold into it. The ask: 1,000,000 of it bought, 1,000,000 open.
        sell_bid(&mut chain, 2_000_000);
        buy_ask(&mut chain, 1_000_000);
        chain
    };
    // Claim and amend: the flip's place of the new bid is refused, so neither leg is flip-pending.
    let chain = filled(CLAIM_AMEND);
    assert_eq!((pending(&chain, 1), pending(&chain, 2)), (None, None));
    // Claim and place: its `claimToAmendRest` of the ask is.
    let chain = filled(CLAIM_PLACE);
    assert_eq!((pending(&chain, 1), pending(&chain, 2)), (None, None));
    // With place too, both are. The bid's 2,000,000 base into the ask's 1,000,000 open: 3,000,000. The ask's proceeds,
    // quoteDown(1,000,000, 2) = 2,000,000, into the bid, whose open is 0: 2,000,000 at P = 1.
    let chain = filled(CLAIM_AMEND | 1);
    assert_eq!(
        (pending(&chain, 1), pending(&chain, 2)),
        (
            Some(jit(false, (P2, 2), 1_000_000, 3_000_000)),
            Some(jit(true, (P1, 1), 0, 2_000_000))
        )
    );
}

/// Spec: ALGORITHMS 7.3 (condition 5: amend to modify a resting ask to pay its own fills when the
/// bid's base adds no unit to it; with the bid's `open` 0 the flip then rests the ask's proceeds as a new bid: claim,
/// amend and place; condition 4: `n > o`)
#[test]
fn an_ask_amended_only_to_pay_its_fills_still_needs_amend() {
    // The bid's 1,000,000 base adds nothing to the ask's open of 1,999,999,990,000,000 in units of 10^7: n = o, so the
    // bid is not flip-pending. The ask's proceeds, quoteDown(10^7, 2) = 2 × 10^7, rest a bid of 2 × 10^7 at P = 1.
    let chain = hosted_with_a_coarse_ask(CLAIM_PLACE);
    assert_eq!((pending(&chain, 1), pending(&chain, 2)), (None, None));
    let chain = hosted_with_a_coarse_ask(CLAIM_AMEND | 1);
    assert_eq!(
        (pending(&chain, 1), pending(&chain, 2)),
        (None, Some(jit(true, (P1, 1), 0, 20_000_000)))
    );
}

/// Spec: ALGORITHMS 7.3 (a pair of an older version is flip-pending, its flip moving it into the current version,
/// which needs place, amend, cancel and claim; condition 4 with `o` the other leg's open in the older version)
#[test]
fn an_older_versions_pair_needs_every_action() {
    let moved = |actions: u16| {
        let mut chain = hosted(policy_set(true, 0), seat(u64::MAX, actions, true));
        fee_changed(&mut chain);
        buy_ask(&mut chain, 1_000_000);
        pending(&chain, 2)
    };
    assert_eq!(moved(CLAIM_AMEND), None);
    assert_eq!(moved(14), None);
    assert_eq!(moved(15), Some(jit(true, (P1, 1), 2_000_000, 4_000_000)));
}

/// Spec: ALGORITHMS 7.3 (batch sub-orders are never flip-pending: a flip takes pool orders), 7.1 (a batch sub-order's
/// claimable: proceeds and its split part), 6.1
#[test]
fn a_clones_batch_fills_are_claimable_never_flip_pending() {
    let mut chain = listed();
    with_clone(&mut chain);
    chain
        .block_from(&[vec![
            by(strategy(), policy_set(true, 10_000)),
            by(clone(), seat(u64::MAX, 9, true)),
        ]])
        .unwrap();
    let word = main_word(&[(0, P2, 0, 1_000_000, false)]);
    let set = settlement_word(&[(0, 1_000_000)]);
    chain.ok(&[vec![batch_updated(
        clone(),
        batch_packed(0, 0b0001, 3, 1, 1),
        word,
        set,
    )]]);
    let bought = TakeEv {
        key: market_key(1, 1),
        taker: bob(),
        buy: true,
        count: 1,
        base: 1_000_000,
        quote: 2_000_000,
        fee: 600,
        fills: batch_fills(clone(), 3, &[(0, 0, 1_000_000)]),
    };
    chain.ok(&[vec![bought.ev()]]);
    // Claimable: 2,000,000 + the split of part floor(600 × 0.5) = 300 over the one sub-order with fills.
    let quote = balance_in(&balances(&chain.state, owner()).unwrap(), 2);
    assert_eq!(
        (quote.claimable, quote.flip_pending),
        (u(2_000_300), U256::ZERO)
    );
}

/// Spec: ALGORITHMS 7.2 (the book balance sums the owner's and its clones' rows); 1.3 (an owner's: its own and its
/// Broker clones')
#[test]
fn an_owners_book_balance_includes_its_clones() {
    let mut chain = listed();
    with_clone(&mut chain);
    place(&mut chain, owner(), P1, true, 1_000, 1);
    chain.ok(&[vec![deposit(clone(), quote_token(), 7)]]);
    read(&mut chain, owner(), 2, 1_000);
    read(&mut chain, clone(), 2, 500);
    let quote = balance_in(&balances(&chain.state, owner()).unwrap(), 2);
    assert_eq!(quote.book, Some(u(1_500)));
}

/// The owner's figures in `token` once its own account and its clone's are read at these balances.
fn owned(chain: &mut Chain, token: u32, balances_read: [U256; 2]) -> Balance {
    let address = [base_token(), quote_token()][token as usize - 1];
    let touched = [owner(), clone()].map(|who| deposit(who, address, 1));
    chain.ok(&[touched.to_vec()]);
    let read = |owner, balance| BalanceRead {
        owner,
        token_id: TokenId(token),
        balance,
    };
    let [own, clones] = balances_read;
    let reads = [read(owner(), own), read(clone(), clones)];
    chain.state.set_balances(&reads).unwrap();
    balance_in(&balances(&chain.state, owner()).unwrap(), token)
}

/// Spec: ALGORITHMS 7, 7.2 (each part is a sum held at 2^256 − 1: the book balance over the owner's account and its
/// clone's; the internal balance, the book balance and the claimable; the locked opens), 7.1 (the claimable of an ask
/// of 400,000 sold at P = 2, 800,120 quote as `an_owners_claimable_locked_and_internal_balance` works it out); one that
/// fits is exact
#[test]
fn an_owners_sums_are_held() {
    let one = u(1);
    let mut chain = listed();
    with_clone(&mut chain);
    place(&mut chain, owner(), P2, false, 1_000_000, 2);
    take(&mut chain, bob(), true, 2, 400_000, 800_000, 240);
    let held = owned(&mut chain, 2, [U256::MAX, one]);
    assert_eq!(
        (held.book, held.internal),
        (Some(U256::MAX), Some(U256::MAX))
    );
    let book = U256::MAX - u(800_120);
    let exact = owned(&mut chain, 2, [book - one, one]);
    assert_eq!((exact.book, exact.internal), (Some(book), Some(U256::MAX)));
    let held = owned(&mut chain, 2, [book, one]);
    assert_eq!(
        (held.book, held.internal),
        (Some(book + one), Some(U256::MAX))
    );

    let mut chain = listed();
    let asks = [(0, P1, 0, 1, false), (1, P1, 0, 1, false)];
    let bases = settlement_word(&[(0, 1), (1, 1)]);
    let post = batch_updated(
        alice(),
        batch_packed(0, 0b0011, 3, 1, 1),
        main_word(&asks),
        bases,
    );
    chain.ok(&[vec![post]]);
    let slot = (MarketId(1), VersionNo(1), alice(), Slot(3));
    for (opens, locked) in [
        ([U256::MAX, u(5)], U256::MAX),
        ([U256::MAX - u(5), u(4)], U256::MAX - one),
    ] {
        let [a, b] = opens.map(Some);
        set_opens_for_test(&mut chain.state, slot, [a, b, None, None]);
        let all = balances(&chain.state, alice()).unwrap();
        assert_eq!(balance_in(&all, 1).locked, locked);
    }
}
