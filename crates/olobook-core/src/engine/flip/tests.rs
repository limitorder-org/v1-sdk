//! A FlipStrategy's flip on the view (BROKER_HOSTING "FlipStrategy"; OLO_ROUTER "Flips"; ALGORITHMS 7.3), worked by
//! hand from v1-periphery's FlipStrategy (`flip`, `_flipPair`, `_movePair`, `_restMoved`, `_placeAt`,
//! `_bidAmount`) on market 1 of the derived fixtures (300 ppm, minQuote 1; P1 is P = 1, P15 is P = 1.5, P2 is P = 2):
//! pair 1 of the clone of `owner()`, its bid leg at P1 in position 1 and its ask leg at P2 in position 2, each of
//! 2,000,000, unless a test says otherwise.

use alloy_primitives::{Address, U256};

use super::amend::{LegAfter, PROBE_SHIFT, amend_pair};
use super::*;
use crate::derived::fixtures::*;
use crate::protocol::calls::AmendPair;
use crate::protocol::ids::VersionNo;
use crate::state::test_support::logs::*;
use crate::state::test_support::periphery_logs::*;

fn u(v: u64) -> U256 {
    U256::from(v)
}

/// Every action: place (1), amend (2), cancel (4), claim (8).
const ALL: u16 = 15;

fn v(version: u16) -> VersionKey {
    (MarketId(1), VersionNo(version))
}

fn at(version: u16, pos: u32) -> PositionKey {
    (MarketId(1), VersionNo(version), Pos(pos))
}

/// Pair 1 hosted with legs `(tick, amount, pos)`, its policy enabled with `min_eligible` and its seat holding
/// `actions` on every market.
fn hosted_with(min_eligible: u64, actions: u16, legs: [(u32, u64, u32); 2]) -> Chain {
    hosted_pair(
        listed(),
        (
            policy_set(true, min_eligible),
            seat(u64::MAX, actions, true),
        ),
        legs,
    )
}

fn hosted(actions: u16) -> Chain {
    hosted_with(0, actions, [(P1, 2_000_000, 1), (P2, 2_000_000, 2)])
}

/// Bob buys `units` of the ask at P2 in `pos` (version 1): quote 2 × units, fee 2 × units × 300 / 10^6.
fn buy_ask(chain: &mut Chain, pos: u32, units: u32) {
    let quote = 2 * u64::from(units);
    take(
        chain,
        bob(),
        true,
        pos,
        units,
        quote,
        quote * 300 / 1_000_000,
    );
}

/// Bob sells `units` into the bid at P1 in `pos` (version 1): quote units, fee units × 300 / 10^6.
fn sell_bid(chain: &mut Chain, pos: u32, units: u32) {
    let quote = u64::from(units);
    take(
        chain,
        bob(),
        false,
        pos,
        units,
        quote,
        quote * 300 / 1_000_000,
    );
}

/// Pair 1's flip with `probes` and the version tag `tag`.
fn call(tag: u64, probes: u8) -> FlipCall {
    FlipCall {
        strategy: strategy(),
        pair_id: 1,
        version_tag: tag,
        probes,
    }
}

/// The flip on a view of `chain`, `C` the config word of `version`, now the chain's time.
fn flip_on<'a>(
    chain: &'a Chain,
    version: u16,
    call: &FlipCall,
) -> (Overlay<'a>, Result<FlipOutcome, FlipRevert>) {
    let mut view = Overlay::new(&chain.state);
    let c = view.config_word(v(version)).unwrap();
    let now = chain.state.book().cursor().time;
    let out = flip(&mut view, c, call, now);
    (view, out)
}

/// The clone's order at `key` on the view: side, tick and open units (q 0 for every amount here).
fn order_at(view: &Overlay<'_>, key: PositionKey) -> Option<(Address, bool, u32, u32)> {
    view.pool(key)
        .map(|o| (o.maker, o.is_bid, o.tick.0, o.open))
}

/// Spec: BROKER_HOSTING "FlipStrategy" (FlipStrategy `_flipPair`: an ask leg with eligible fills, the
/// bid live: `amount = _bidAmount(quoteDown(bid.open, bidTick) + quoteDown(ask.filled, askTick), bidTick)`, which
/// grows the bid, so `claimToAmendRest` claims the ask and modifies the bid; the return names the bid; a pair flips
/// once on a view); ALGORITHMS 7.3 (the same `n`)
#[test]
fn a_filled_ask_grows_the_bid_by_its_proceeds() {
    let mut chain = hosted(8 | 2);
    // The ask: 1,000,000 bought, 1,000,000 open.
    buy_ask(&mut chain, 2, 1_000_000);
    let (view, out) = flip_on(&chain, 1, &call(0, 0));
    // quoteDown(2,000,000, 1) + quoteDown(1,000,000, 2) = 4,000,000 escrows a bid of 4,000,000 at P = 1.
    assert_eq!(
        out,
        Ok(FlipOutcome {
            rest: Some((Pos(1), true)),
            grown: vec![(Pos(1), true)],
        })
    );
    assert_eq!(
        order_at(&view, at(1, 1)),
        Some((clone(), true, P1, 4_000_000))
    );
    // The ask claimed, still resting with its 1,000,000 open.
    assert_eq!(
        order_at(&view, at(1, 2)),
        Some((clone(), false, P2, 1_000_000))
    );
    assert_eq!(view.pool_unclaimed(at(1, 2)), U256::ZERO);
    assert!(view.was_flipped(strategy(), 1));
    // A take of 500,000 more of the ask on the same view: a second flip of the pair flips nothing.
    let mut again = view.clone();
    let ask = again.pool(at(1, 2)).unwrap();
    again.fill_pool(at(1, 2), ask, 500_000);
    assert_eq!(again.pool_unclaimed(at(1, 2)), u(500_000));
    let c = again.config_word(v(1)).unwrap();
    assert_eq!(
        flip(&mut again, c, &call(0, 0), chain.state.book().cursor().time),
        Ok(FlipOutcome::default())
    );
    let jit = crate::derived::balances::flip_pending(&chain.state, at(1, 2))
        .unwrap()
        .unwrap();
    assert_eq!((jit.pos, jit.stored), (Pos(1), u(4_000_000)));
}

/// Spec: BROKER_HOSTING "FlipStrategy" (FlipStrategy `_flipPair`: a bid leg with eligible fills, the ask
/// live: `amount = ask.open + bid.filled`, which grows the ask, so `claimToAmendRest` claims the bid and modifies the
/// ask; the bid keeps its open part; the ask had no fills, so nothing flips into the bid; the return names the ask)
#[test]
fn a_filled_bid_grows_the_ask_by_its_base() {
    let mut chain = hosted(8 | 2);
    // The bid: 1,000,000 sold into it, 1,000,000 open.
    sell_bid(&mut chain, 1, 1_000_000);
    let (view, out) = flip_on(&chain, 1, &call(0, 0));
    assert_eq!(
        out,
        Ok(FlipOutcome {
            rest: Some((Pos(2), false)),
            grown: vec![(Pos(2), false)],
        })
    );
    // The ask: 2,000,000 open + the bid's 1,000,000 base.
    assert_eq!(
        order_at(&view, at(1, 2)),
        Some((clone(), false, P2, 3_000_000))
    );
    // The bid claimed, still resting with its 1,000,000 open.
    assert_eq!(
        order_at(&view, at(1, 1)),
        Some((clone(), true, P1, 1_000_000))
    );
    assert_eq!(view.pool_unclaimed(at(1, 1)), U256::ZERO);
}

/// Spec: BROKER_HOSTING "Both legs filled" (FlipStrategy `_flipPair`: the bid's base into the ask first,
/// `claimToAmendRest` growing the ask to `ask.open + bid.filled`; then the ask's proceeds into the bid with `amend`,
/// the ask's fills paid by its modify; the return names the bid, the leg grown last); BROKER_HOSTING "Operators" (each
/// call needs its actions)
#[test]
fn both_legs_filled_grow_each_other() {
    let filled = |actions: u16| {
        let mut chain = hosted(actions);
        sell_bid(&mut chain, 1, 1_000_000);
        buy_ask(&mut chain, 2, 1_000_000);
        chain
    };
    let chain = filled(8 | 2);
    let (view, out) = flip_on(&chain, 1, &call(0, 0));
    assert_eq!(
        out,
        Ok(FlipOutcome {
            rest: Some((Pos(1), true)),
            grown: vec![(Pos(2), false), (Pos(1), true)],
        })
    );
    // The ask: 1,000,000 open + the bid's 1,000,000 base. The bid: quoteDown(1,000,000, 1) + quoteDown(1,000,000, 2) =
    // 3,000,000 at P = 1.
    assert_eq!(
        order_at(&view, at(1, 2)),
        Some((clone(), false, P2, 2_000_000))
    );
    assert_eq!(
        order_at(&view, at(1, 1)),
        Some((clone(), true, P1, 3_000_000))
    );
    assert_eq!(
        (view.pool_unclaimed(at(1, 1)), view.pool_unclaimed(at(1, 2))),
        (U256::ZERO, U256::ZERO)
    );
    // Without amend the clone refuses `claimToAmendRest`: the flip reverts and the view is as it was.
    let chain = filled(8 | 1);
    let (view, out) = flip_on(&chain, 1, &call(0, 0));
    assert_eq!(out, Err(FlipRevert::NotOperator(CannotAct::Action)));
    assert_eq!(
        order_at(&view, at(1, 1)),
        Some((clone(), true, P1, 1_000_000))
    );
    assert!(!view.was_flipped(strategy(), 1));
}

/// Spec: BROKER_HOSTING "Both legs filled" (FlipStrategy `_flipPair`: the bid filled to `open` 0, its base into the
/// resting ask by `claimToAmendRest`, which claims it, then the ask's proceeds placed as a new bid); ALGORITHMS 7.3
/// (condition 5: every action the flip calls, both legs counted, so the derived flip-pending legs and their JIT orders
/// are what the flip does)
#[test]
fn a_flip_calls_the_actions_of_both_its_legs() {
    let filled = |actions: u16| {
        let mut chain = hosted(actions);
        sell_bid(&mut chain, 1, 2_000_000);
        buy_ask(&mut chain, 2, 1_000_000);
        chain
    };
    let pending = |chain: &Chain, pos: u32| {
        crate::derived::balances::flip_pending(&chain.state, at(1, pos))
            .unwrap()
            .map(|jit| (jit.is_bid, jit.open, jit.stored))
    };
    // Claim and amend: the clone refuses the place, the flip reverts, and no leg is flip-pending.
    let chain = filled(8 | 2);
    assert_eq!(
        flip_on(&chain, 1, &call(0, 0)).1,
        Err(FlipRevert::NotOperator(CannotAct::Action))
    );
    assert_eq!((pending(&chain, 1), pending(&chain, 2)), (None, None));
    // Claim and place: the clone refuses `claimToAmendRest`, the flip's first call.
    let chain = filled(8 | 1);
    assert_eq!(
        flip_on(&chain, 1, &call(0, 0)).1,
        Err(FlipRevert::NotOperator(CannotAct::Action))
    );
    assert_eq!((pending(&chain, 1), pending(&chain, 2)), (None, None));
    // With place: the ask amended to 1,000,000 + 2,000,000, the bid placed at quoteDown(1,000,000, 2) = 2,000,000 at
    // P = 1 in its own position, which the bid's claim emptied; each leg's JIT order is what the flip rests.
    let chain = filled(8 | 2 | 1);
    let (view, out) = flip_on(&chain, 1, &call(0, 0));
    assert_eq!(
        out,
        Ok(FlipOutcome {
            rest: Some((Pos(1), true)),
            grown: vec![(Pos(2), false), (Pos(1), true)],
        })
    );
    assert_eq!(
        (order_at(&view, at(1, 2)), order_at(&view, at(1, 1))),
        (
            Some((clone(), false, P2, 3_000_000)),
            Some((clone(), true, P1, 2_000_000))
        )
    );
    assert_eq!(
        (pending(&chain, 1), pending(&chain, 2)),
        (
            Some((false, u(1_000_000), u(3_000_000))),
            Some((true, U256::ZERO, u(2_000_000)))
        )
    );
}

/// Spec: BROKER_HOSTING "Both legs filled" (FlipStrategy `_flipPair`: the bid's base adds no unit to the resting ask,
/// which has fills of its own, so `claimToAmendRest` keeps the ask at its open and pays its fills, logging no `Flipped`
/// for it; then the ask's proceeds are placed as a new bid); ALGORITHMS 7.3 (condition 5)
#[test]
fn an_ask_is_amended_at_its_size_to_pay_its_fills() {
    // Claim and place: the clone refuses `claimToAmendRest`.
    let chain = hosted_with_a_coarse_ask(8 | 1);
    assert_eq!(
        flip_on(&chain, 1, &call(0, 0)).1,
        Err(FlipRevert::NotOperator(CannotAct::Action))
    );
    // With amend: the ask kept at 199,999,999 units of 10^7, its fill paid; the bid placed at quoteDown(10^7, 2) =
    // 2 × 10^7 at P = 1 in position 1, which its claim emptied.
    let chain = hosted_with_a_coarse_ask(8 | 2 | 1);
    let (view, out) = flip_on(&chain, 1, &call(0, 0));
    assert_eq!(
        out,
        Ok(FlipOutcome {
            rest: Some((Pos(1), true)),
            grown: vec![(Pos(1), true)],
        })
    );
    assert_eq!(
        view.pool(at(1, 2)).map(|o| (o.q, o.open)),
        Some((7, 199_999_999))
    );
    assert_eq!(view.pool_unclaimed(at(1, 2)), U256::ZERO);
    assert_eq!(
        order_at(&view, at(1, 1)),
        Some((clone(), true, P1, 20_000_000))
    );
}

/// Spec: BROKER_HOSTING "FlipStrategy" (FlipStrategy `_flipPair`: an empty ask leg, `claimToPlace` of
/// `ask.open + bid.filled` at the ask's position by `_placeAt`; the leg there someone else's order, so the book's probes
/// take the next free position, which the strategy binds; every probe busy reverts with the book's `SlotBusy`)
#[test]
fn an_empty_leg_is_placed_past_a_busy_position() {
    let mut chain = hosted_with(0, 8 | 1, [(P1, 2_000_000, 1), (P2, 0, 2)]);
    // Alice's bid in position 2, where the pair's ask would rest; the bid sold into for 1,000,000.
    place(&mut chain, alice(), P1, true, 1_000, 2);
    sell_bid(&mut chain, 1, 1_000_000);
    // `_placeAt`: the bid's position 1 is not within 1 .. 3 past 2, so position 2 with 3 probes: 2 busy, 3 free.
    let (view, out) = flip_on(&chain, 1, &call(0, 3));
    assert_eq!(
        out,
        Ok(FlipOutcome {
            rest: Some((Pos(3), false)),
            grown: vec![(Pos(3), false)],
        })
    );
    assert_eq!(
        order_at(&view, at(1, 3)),
        Some((clone(), false, P2, 1_000_000))
    );
    assert_eq!(view.binding(strategy(), at(1, 3)), Some(1));
    // The bid claimed, its 1,000,000 still open.
    assert_eq!(view.pool_unclaimed(at(1, 1)), U256::ZERO);
    // No probes: position 2 alone, busy.
    let (view, out) = flip_on(&chain, 1, &call(0, 0));
    assert_eq!(out, Err(FlipRevert::SlotBusy));
    assert_eq!(view.pool_unclaimed(at(1, 1)), u(1_000_000));
}

/// Spec: BROKER_HOSTING "FlipStrategy" (FlipStrategy `_placeAt`: when the other leg's position is 1 .. probes past
/// the leg's, a free position takes the leg with the probes stopping short of the other, and a busy one starts the
/// probes past the other with one probe fewer; else the word as it is; positions wrap at 2^32)
#[test]
fn a_place_never_probes_into_the_other_leg() {
    assert_eq!(place_at(Pos(2), true, Pos(3), 3), (Pos(4), 2));
    assert_eq!(place_at(Pos(2), false, Pos(3), 3), (Pos(2), 0));
    assert_eq!(place_at(Pos(2), false, Pos(5), 3), (Pos(2), 2));
    assert_eq!(place_at(Pos(2), true, Pos(5), 3), (Pos(6), 2));
    // Not within the probes: below the position, past the window, or the position itself (a gap of 0).
    assert_eq!(place_at(Pos(2), true, Pos(1), 3), (Pos(2), 3));
    assert_eq!(place_at(Pos(2), true, Pos(6), 3), (Pos(2), 3));
    assert_eq!(place_at(Pos(5), true, Pos(5), 3), (Pos(5), 3));
    // 0 is 1 past 2^32 − 1.
    assert_eq!(place_at(Pos(u32::MAX), true, Pos(0), 3), (Pos(1), 2));
}

/// Spec: BROKER_HOSTING "The pair's version, and its move" (FlipStrategy `flip` with a tag of an older version, then
/// `_movePair`: both live legs cancelled there; the ask rested in `C`'s version at `ask.open + bid.filled`, its open
/// alone when that adds no stored unit, not grown; the bid at `_bidAmount(quoteDown(bid.open, bidTick) +
/// quoteDown(ask.filled, askTick), bidTick)`, grown, and named by the return since the ask filled; `_placeNear`: the
/// bid's position free in `C`'s version); EVENTS 5.6 (the same logs, `a_move_flips_before_its_pair_set`)
#[test]
fn a_pair_of_an_older_version_moves_into_the_current_one() {
    let moving = |actions: u16| {
        let mut chain = hosted(actions);
        fee_changed(&mut chain);
        // The ask in version 1: 1,000,000 bought, 1,000,000 open.
        buy_ask(&mut chain, 2, 1_000_000);
        chain
    };
    let chain = moving(ALL);
    let tag = ConfigWord::decode(Overlay::new(&chain.state).config_word(v(1)).unwrap()).tag();
    let (view, out) = flip_on(&chain, 2, &call(tag, 3));
    assert_eq!(
        out,
        Ok(FlipOutcome {
            rest: Some((Pos(1), true)),
            grown: vec![(Pos(1), true)],
        })
    );
    assert_eq!((view.pool(at(1, 1)), view.pool(at(1, 2))), (None, None));
    // The bid: quoteDown(2,000,000, 1) + quoteDown(1,000,000, 2) = 4,000,000; the ask at its 1,000,000 open.
    assert_eq!(
        order_at(&view, at(2, 1)),
        Some((clone(), true, P1, 4_000_000))
    );
    assert_eq!(
        order_at(&view, at(2, 2)),
        Some((clone(), false, P2, 1_000_000))
    );
    assert_eq!(
        (
            view.binding(strategy(), at(2, 1)),
            view.binding(strategy(), at(2, 2))
        ),
        (Some(1), Some(1))
    );
    // Tag 0 names `C`'s version, where the pair is not; a tag no version has names no pair.
    assert_eq!(
        flip_on(&chain, 2, &call(0, 3)).1,
        Ok(FlipOutcome::default())
    );
    assert_eq!(
        flip_on(&chain, 2, &call(tag + 1, 3)).1,
        Ok(FlipOutcome::default())
    );
    // The cancels need cancel: claim, amend and place are not enough; the view is as it was.
    let chain = moving(8 | 2 | 1);
    let (view, out) = flip_on(&chain, 2, &call(tag, 3));
    assert_eq!(out, Err(FlipRevert::NotOperator(CannotAct::Action)));
    assert!(view.pool(at(1, 2)).is_some());
    assert!(!view.was_flipped(strategy(), 1));
}

/// Spec: OLO_ROUTER "Flips" (a flip that reverts is skipped: what it did before it reverted is undone, and nothing that
/// earlier flips and takes did); BROKER_HOSTING "The pair's version, and its move" (`_movePair` cancels both legs,
/// then rests them: a seat without place refuses the first rest)
#[test]
fn a_flip_that_reverts_part_way_leaves_the_view_as_it_was() {
    let mut chain = hosted(8 | 4 | 2);
    fee_changed(&mut chain);
    buy_ask(&mut chain, 2, 1_000_000);
    let mut view = Overlay::new(&chain.state);
    let tag = ConfigWord::decode(view.config_word(v(1)).unwrap()).tag();
    // What the view already holds: a rested order, filled in part, another's binding and another pair flipped.
    let order = SimOrder {
        maker: bob(),
        owner: bob(),
        is_bid: true,
        tick: Tick(P1),
        q: 0,
        open: 500,
    };
    view.rest_pool(at(2, 9), order);
    view.fill_pool(at(2, 9), order, 200);
    view.bind(strategy(), at(2, 9), 4);
    view.mark_flipped(strategy(), 4);
    let read = |view: &Overlay<'_>| {
        let keys = [at(1, 1), at(1, 2), at(2, 1), at(2, 2), at(2, 9)];
        let entries = keys.map(|k| {
            let bound = view.binding(strategy(), k);
            (view.pool(k), view.pool_unclaimed(k), bound, view.busy(k))
        });
        let flipped = [1, 4].map(|pair| view.was_flipped(strategy(), pair));
        (entries, flipped, view.rested().collect::<Vec<_>>())
    };
    let before = read(&view);
    let c = view.config_word(v(2)).unwrap();
    let now = chain.state.book().cursor().time;
    let out = flip(&mut view, c, &call(tag, 3), now);
    assert_eq!(out, Err(FlipRevert::NotOperator(CannotAct::Action)));
    assert_eq!(read(&view), before);
}

/// Spec: BROKER_HOSTING "FlipStrategy" (FlipStrategy `flip`: `FlipDisabled`, `BadProbes` past 15, `_checkCurrent`'s
/// `UnknownMarket` for a C that is not the market's current one; the clone's checks: paused, the seat expired; each
/// revert leaves the view as it was); OLO_ROUTER "Flips" (the router skips a flip that reverts)
#[test]
fn a_flip_reverts_as_the_strategy_and_the_clone_do() {
    let filled = |policy: Ev, expiry: u64| {
        let mut chain = hosted_pair(
            listed(),
            (policy, seat(expiry, ALL, true)),
            [(P1, 2_000_000, 1), (P2, 2_000_000, 2)],
        );
        buy_ask(&mut chain, 2, 1_000_000);
        chain
    };
    let chain = filled(policy_set(true, 0), u64::MAX);
    let not_a_strategy = FlipCall {
        strategy: bob(),
        ..call(0, 0)
    };
    assert_eq!(
        flip_on(&chain, 1, &not_a_strategy).1,
        Err(FlipRevert::Unknown)
    );
    assert_eq!(
        flip_on(&chain, 1, &call(0, 16)).1,
        Err(FlipRevert::BadProbes)
    );
    assert!(flip_on(&chain, 1, &call(0, MAX_PROBES)).1.is_ok());
    let disabled = filled(policy_set(false, 0), u64::MAX);
    assert_eq!(
        flip_on(&disabled, 1, &call(0, 0)).1,
        Err(FlipRevert::Disabled)
    );
    // Version 1's C once version 2 is current.
    let mut moved = filled(policy_set(true, 0), u64::MAX);
    fee_changed(&mut moved);
    assert_eq!(
        flip_on(&moved, 1, &call(0, 0)).1,
        Err(FlipRevert::UnknownMarket)
    );
    // The clone paused; the seat expiring at the chain's time.
    let mut paused = filled(policy_set(true, 0), u64::MAX);
    paused
        .block_from(&[vec![by(clone(), paused_set(true))]])
        .unwrap();
    let (view, out) = flip_on(&paused, 1, &call(0, 0));
    assert_eq!(out, Err(FlipRevert::NotOperator(CannotAct::Paused)));
    assert_eq!(view.pool_unclaimed(at(1, 2)), u(1_000_000));
    // The fill in block 104: now = T0 + 12 × (104 − 99).
    let expiring = filled(policy_set(true, 0), T0 + 60);
    assert_eq!(expiring.state.book().cursor().time, T0 + 60);
    assert_eq!(
        flip_on(&expiring, 1, &call(0, 0)).1,
        Err(FlipRevert::NotOperator(CannotAct::Expired))
    );
}

/// Spec: BROKER_HOSTING "FlipStrategy" (FlipStrategy `_flipPair`: nothing flips unless a leg goes, its fills at least
/// the policy's minimum while it is open; proceeds that grow the bid by no stored unit leave it as it is, the open
/// ask's fill waiting for more, and nothing reverts)
#[test]
fn a_flip_with_nothing_to_grow_changes_nothing() {
    let mut chain = hosted_with(1_500_000, 8 | 2, [(P1, 2_000_000, 1), (P2, 2_000_000, 2)]);
    buy_ask(&mut chain, 2, 1_000_000);
    let (view, out) = flip_on(&chain, 1, &call(0, 0));
    assert_eq!(out, Ok(FlipOutcome::default()));
    assert!(!view.was_flipped(strategy(), 1));
    assert_eq!(view.pool_unclaimed(at(1, 2)), u(1_000_000));

    // A bid of 2,000,000 at P = 1.5, an ask at P = 1.6 bought for 1 (quote ceil(1.6) = 2, fee 1): `_bidAmount(
    // quoteDown(2,000,000, 1.5) + quoteDown(1, 1.6) = 3,000,001, P15)` = floor(3,000,001 / 1.5) = 2,000,000, no more
    // than the bid's open.
    const P16: u32 = 34_260_000;
    let mut chain = hosted_with(0, 8 | 2, [(P15, 2_000_000, 1), (P16, 2_000_000, 2)]);
    take(&mut chain, bob(), true, 2, 1, 2, 1);
    let (view, out) = flip_on(&chain, 1, &call(0, 0));
    assert_eq!(out, Ok(FlipOutcome::default()));
    assert_eq!(
        order_at(&view, at(1, 1)),
        Some((clone(), true, P15, 2_000_000))
    );
    assert_eq!(view.pool_unclaimed(at(1, 2)), u(1));
}

/// `amendPair` on a view of `chain`: pair 1's legs given `bid` and `ask` (tick, amount), with `probes`.
fn amend_on<'a>(
    chain: &'a Chain,
    bid: (u32, u64),
    ask: (u32, u64),
    probes: u8,
) -> (Overlay<'a>, Result<(LegAfter, LegAfter), FlipRevert>) {
    let mut view = Overlay::new(&chain.state);
    let pair = *chain.state.book().flip_pair((strategy(), 1)).unwrap();
    let call = AmendPair {
        c: view.config_word(v(1)).unwrap(),
        pair_id: 1,
        bid_tick: Tick(bid.0),
        bid_amount: u(bid.1),
        ask_tick: Tick(ask.0),
        ask_amount: u(ask.1),
        flags: probes << PROBE_SHIFT,
    };
    let now = chain.state.book().cursor().time;
    let out = amend_pair(&mut view, &pair, &call, now);
    (view, out)
}

fn leg(pos: u32, tick: u32, open: u64) -> LegAfter {
    LegAfter {
        pos: Pos(pos),
        tick: Tick(tick),
        open: u(open),
    }
}

/// Spec: BROKER_HOSTING "FlipStrategy" (FlipStrategy `amendPair`: `_flipPair` with a minimum of 0, then `_amendLeg` for
/// the bid, then the ask: 0 keeps what a leg rests, and a leg already at its tick with its amount is not touched);
/// TRANSACTIONS 3 ("Amending a leg")
#[test]
fn an_amend_flips_first_and_then_rests_each_leg() {
    // 10,000 of the bid sold, below a minimum of 800,000: `flip` leaves it, `amendPair` flips it.
    let mut chain = hosted_with(800_000, ALL, [(P1, 2_000_000, 1), (P2, 2_000_000, 2)]);
    sell_bid(&mut chain, 1, 10_000);
    let (_, flipped) = flip_on(&chain, 1, &call(0, 0));
    assert_eq!(flipped.unwrap().grown, vec![]);
    let (view, out) = amend_on(&chain, (P1, 0), (P15, 3_000_000), 0);
    assert_eq!(out, Ok((leg(1, P1, 1_990_000), leg(2, P15, 3_000_000))));
    assert_eq!(
        order_at(&view, at(1, 2)),
        Some((clone(), false, P15, 3_000_000))
    );
    assert_eq!(
        order_at(&view, at(1, 1)),
        Some((clone(), true, P1, 1_990_000))
    );
    assert_eq!(view.pool_unclaimed(at(1, 1)), U256::ZERO);
    // 0 for both legs at their own ticks is the flip alone, 10,000 base for the ask.
    let (_, out) = amend_on(&chain, (P1, 0), (P2, 0), 0);
    assert_eq!(out, Ok((leg(1, P1, 1_990_000), leg(2, P2, 2_010_000))));
    // 0 with another tick moves what rests there.
    let (_, out) = amend_on(&chain, (P1, 0), (P15, 0), 0);
    assert_eq!(out, Ok((leg(1, P1, 1_990_000), leg(2, P15, 2_010_000))));
    // Another amount alone is a change too.
    let (view, out) = amend_on(&chain, (P1, 0), (P2, 3_000_000), 0);
    assert_eq!(out, Ok((leg(1, P1, 1_990_000), leg(2, P2, 3_000_000))));
    assert_eq!(
        order_at(&view, at(1, 2)),
        Some((clone(), false, P2, 3_000_000))
    );
}

/// Spec: BROKER_HOSTING "FlipStrategy" (FlipStrategy `_amendLeg`: an empty leg is placed by `_placeAt`, past a busy
/// position within its probes, never into the other leg's), "Operators" (amend for a leg that rests, place for an empty
/// one)
#[test]
fn an_amend_places_an_empty_leg_and_calls_only_the_actions_it_needs() {
    let bid_only = [(P1, 2_000_000, 1), (P2, 0, 2)];
    // Amend moves the bid, and place alone rests the empty ask; neither does the other's part.
    let amend = hosted_with(0, 2, bid_only);
    let place_only = hosted_with(0, 1, bid_only);
    let not_allowed = Err(FlipRevert::NotOperator(CannotAct::Action));
    let (_, out) = amend_on(&amend, (P1 - 1, 0), (P2, 0), 0);
    assert_eq!(out, Ok((leg(1, P1 - 1, 2_000_000), leg(2, P2, 0))));
    assert_eq!(amend_on(&amend, (P1, 0), (P2, 1_000_000), 0).1, not_allowed);
    let (_, out) = amend_on(&place_only, (P1, 0), (P2, 1_000_000), 0);
    assert_eq!(out, Ok((leg(1, P1, 2_000_000), leg(2, P2, 1_000_000))));
    for bid in [(P1 - 1, 0), (P1, 2_000_001)] {
        assert_eq!(amend_on(&place_only, bid, (P2, 0), 0).1, not_allowed);
    }
    // A leg already at its tick with its amount needs neither.
    let (_, out) = amend_on(&place_only, (P1, 2_000_000), (P2, 0), 0);
    assert_eq!(out, Ok((leg(1, P1, 2_000_000), leg(2, P2, 0))));
    // Another order in the ask's position: past it with a probe, not without.
    let mut busy = hosted_with(0, ALL, bid_only);
    place(&mut busy, bob(), P15, false, 1_000, 2);
    assert_eq!(
        amend_on(&busy, (P1, 0), (P2, 1_000_000), 0).1,
        Err(FlipRevert::SlotBusy)
    );
    let (_, out) = amend_on(&busy, (P1, 0), (P2, 1_000_000), 1);
    assert_eq!(out, Ok((leg(1, P1, 2_000_000), leg(3, P2, 1_000_000))));
}
