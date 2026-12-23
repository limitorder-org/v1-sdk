//! An amend of a Flip to Make leg (TRANSACTIONS 2, 3 "Amending a leg"; BACKEND_API 1.5, 3.6), on market 1 of the
//! derived fixtures (P1 is P = 1, P2 is P = 2, minQuote 1 unless a test says otherwise) with pair 1 of the clone of
//! `owner()`: its bid leg at P1 in position 1 and its ask leg at P2 in position 2, each of 2,000,000, so that an amount
//! of the examples in "Amending a leg" is worked by hand from the strategy's `amendPair` (BROKER_HOSTING
//! "FlipStrategy"): the fills of a leg first go into the other one at its own tick, then the amended leg rests what is
//! asked.

use super::*;
use crate::derived::balances::leg_at;
use crate::derived::fixtures::*;
use crate::engine::error::TakeRefusal;
use crate::engine::flip::CannotAct;
use crate::protocol::calls::AmendPair;
use crate::state::test_support::periphery_logs::*;

/// Every action a strategy uses: place (1), amend (2), cancel (4), claim (8).
pub(super) const ALL: u16 = 15;
/// The clone's account first, then the wallet: AUTO (0x04), with the 7 probes of a leg placed again in bits 4-7.
const AUTO: u8 = 0x74;

const LEGS: [(u32, u64, u32); 2] = [(P1, 2_000_000, 1), (P2, 2_000_000, 2)];

pub(super) fn hosted_on(
    chain: Chain,
    policy: Ev,
    actions: u16,
    legs: [(u32, u64, u32); 2],
) -> Chain {
    hosted_pair(chain, (policy, seat(u64::MAX, actions, true)), legs)
}

fn hosted() -> Chain {
    hosted_on(listed(), policy_set(true, 0), ALL, LEGS)
}

/// Bob fills `units` of the leg in `pos`, the bid at P = 1 or the ask at P = 2, of the pair's version 1.
fn filled(chain: &mut Chain, is_bid: bool, units: u32) {
    let quote = u64::from(units) * if is_bid { 1 } else { 2 };
    let pos = if is_bid { 1 } else { 2 };
    let fee = quote * 300 / 1_000_000;
    take(chain, bob(), !is_bid, pos, units, quote, fee);
}

/// `owner()`'s amend through the clone of the order in `pos`, paid from the clone's account, then the wallet.
pub(super) fn amend_of(pos: u32, tick: u32, quantity: U256) -> Intent {
    let order = OrderRef::Pool {
        version: VersionNo(1),
        pos: Pos(pos),
    };
    Intent {
        funding: Funding::BookThenWallet,
        ..through_the_clone(Action::Amend {
            order,
            new_tick: Tick(tick),
            new_quantity: quantity,
        })
    }
}

pub(super) fn built(chain: &Chain, intent: &Intent) -> Result<Build, BuildError> {
    let bounds = ConfirmedBounds {
        max_in: Some(U256::MAX),
        ..ConfirmedBounds::default()
    };
    build(&Overlay::new(&chain.state), intent, &bounds, &ctx())
}

/// The build of an amend of the leg in `pos` to `tick` with `quantity`.
fn moved(chain: &Chain, pos: u32, tick: u32, quantity: u64) -> Result<Build, BuildError> {
    built(chain, &amend_of(pos, tick, u(quantity)))
}

/// The pair as a build expects it: each leg's position, tick and quantity, the bid's then the ask's.
fn expected(build: &Build) -> [(u32, u32, U256); 2] {
    let pair = build.expected_pair.unwrap();
    assert_eq!((pair.clone, pair.pair_id), (clone(), 1));
    [pair.bid, pair.ask].map(|leg| (leg.pos.0, leg.tick.0, leg.quantity))
}

/// Whether the order is amended by the clone's own `amend`, as an order that is no leg is.
fn is_the_clones(build: &Build) -> bool {
    matches!(
        build.main,
        Call::Broker(BrokerCall::Op {
            op: MarketOp::Modify { .. },
            settlement: None
        })
    ) && build.to == clone()
        && build.expected_pair.is_none()
}

/// Spec: TRANSACTIONS 2 ("Through a Broker clone": a leg's amend is the FlipStrategy's `amendPair`, the order's side
/// with its new tick and amount, the other side with the pair's own tick and amount 0; its flags AUTO at most), 3
/// ("Amending a leg", example A: nothing pending; its probes 7), 4 (the approval's spender is the clone, never the
/// strategy, its amount the entry's maxIn), 2 ("Bounds": the amended side's whole new escrow); BACKEND_API 3.6
/// (`expectedPair`)
#[test]
fn a_leg_is_amended_in_its_pair() {
    let chain = hosted();
    let c = Overlay::new(&chain.state)
        .config_word((MarketId(1), VersionNo(1)))
        .unwrap();
    let call = AmendPair {
        c,
        pair_id: 1,
        bid_tick: Tick(P1),
        bid_amount: U256::ZERO,
        ask_tick: Tick(P25),
        ask_amount: u(2_000_000),
        flags: AUTO,
    };
    let ask = moved(&chain, 2, P25, 2_000_000).unwrap();
    assert_eq!((&ask.main, ask.to), (&Call::Strategy(call), strategy()));
    // An ask's escrow is its base.
    let need = |token: u32, amount: u64| {
        vec![Need {
            token: TokenId(token),
            spender: clone(),
            amount: u(amount),
        }]
    };
    assert_eq!(ask.needs, need(1, 2_000_000));
    assert_eq!(
        (ask.enforced.max_in, ask.enforced.limit_tick, ask.value),
        (Some(u(2_000_000)), Some(Tick(P25)), U256::ZERO)
    );
    assert_eq!(
        expected(&ask),
        [(1, P1, u(2_000_000)), (2, P25, u(2_000_000))]
    );
    // The bid, moved to P = 0.99 with 3,000,001: its escrow quoteUp(3,000,001, 0.99) = 2,970,001.
    let bid = moved(&chain, 1, P099, 3_000_001).unwrap();
    let call = AmendPair {
        bid_tick: Tick(P099),
        bid_amount: u(3_000_001),
        ask_tick: Tick(P2),
        ask_amount: U256::ZERO,
        ..call
    };
    assert_eq!((&bid.main, bid.to), (&Call::Strategy(call), strategy()));
    assert_eq!(bid.needs, need(2, 2_970_001));
    assert_eq!(bid.enforced.max_in, Some(u(2_970_001)));
    assert_eq!(
        expected(&bid),
        [(1, P099, u(3_000_001)), (2, P2, u(2_000_000))]
    );
    // From the clone's account alone: no settle flag, and nothing to approve.
    let account = Intent {
        funding: Funding::BookOnly,
        ..amend_of(2, P25, u(2_000_000))
    };
    let account = built(&chain, &account).unwrap();
    let Call::Strategy(call) = account.main else {
        panic!("the strategy's amendPair")
    };
    assert_eq!((call.flags, account.needs.len()), (0x70, 0));
    // The same tick with another amount goes through the pair too.
    let amount = moved(&chain, 2, P2, 1_500_000).unwrap();
    assert_eq!(
        expected(&amount),
        [(1, P1, u(2_000_000)), (2, P2, u(1_500_000))]
    );
}

/// Spec: BACKEND_API 3.6 ("What rests is rounded down": the leg rests its quantity as the book stores it, the first 9 or
/// 10 significant digits of 2^30 base wei or more, and nothing is taken for the rest); TRANSACTIONS 2 ("Bounds": an
/// ask's stored base, a bid's `quoteUp(stored, tick)`); OLO_INDEXING 1.2
#[test]
fn a_leg_rests_its_quantity_as_the_book_stores_it() {
    let chain = hosted();
    for (pos, tick) in [(1, P1), (2, P2)] {
        let build = moved(&chain, pos, tick, 12_345_678_901).unwrap();
        let Call::Strategy(call) = &build.main else {
            panic!("the strategy's amendPair")
        };
        // The call names what was asked; a price of 1 makes the bid's escrow its stored base too.
        assert_eq!(call.side(pos == 1), (Tick(tick), u(12_345_678_901)));
        assert_eq!(expected(&build)[pos as usize - 1].2, u(12_345_678_900));
        assert_eq!(build.enforced.max_in, Some(u(12_345_678_900)));
    }
}

/// Spec: TRANSACTIONS 3 ("Amending a leg", example B: the other leg's fills flip into the amended one first, which then
/// rests the quantity asked; what they bring above it stays in the clone's account)
#[test]
fn the_other_legs_fills_flip_first() {
    // 800,000 of the bid filled: 1,200,000 left, 800,000 base for the ask, 2,800,000 with what it rests.
    let mut chain = hosted();
    filled(&mut chain, true, 800_000);
    for quantity in [2_800_000, 2_000_000, 3_500_000] {
        assert_eq!(
            expected(&moved(&chain, 2, P25, quantity).unwrap()),
            [(1, P1, u(1_200_000)), (2, P25, u(quantity))]
        );
    }
    // 800,000 of the ask filled at P = 2: 1,600,000 quote for the bid, whatever it is then asked to rest.
    let mut chain = hosted();
    filled(&mut chain, false, 800_000);
    for quantity in [3_600_000, 2_000_000] {
        assert_eq!(
            expected(&moved(&chain, 1, P099, quantity).unwrap()),
            [(1, P099, u(quantity)), (2, P2, u(1_200_000))]
        );
    }
}

/// Spec: TRANSACTIONS 3 ("Amending a leg", example C: the amended leg's own fills flip into the other leg at that leg's
/// tick, and the amended leg rests the quantity asked)
#[test]
fn a_legs_own_fills_go_to_the_other_leg() {
    // 800,000 of the ask filled at P = 2: 1,600,000 quote, 1,600,000 more of the bid at P = 1.
    let mut chain = hosted();
    filled(&mut chain, false, 800_000);
    assert_eq!(
        expected(&moved(&chain, 2, P25, 2_000_000).unwrap()),
        [(1, P1, u(3_600_000)), (2, P25, u(2_000_000))]
    );
    // 800,000 of the bid filled: 800,000 more of the ask.
    let mut chain = hosted();
    filled(&mut chain, true, 800_000);
    assert_eq!(
        expected(&moved(&chain, 1, P099, 2_000_000).unwrap()),
        [(1, P099, u(2_000_000)), (2, P2, u(2_800_000))]
    );
    // Both filled: each one's fills go to the other, then the ask rests what is asked.
    filled(&mut chain, false, 500_000);
    assert_eq!(
        expected(&moved(&chain, 2, P25, 2_000_000).unwrap()),
        [(1, P1, u(2_200_000)), (2, P25, u(2_000_000))]
    );
}

/// Spec: TRANSACTIONS 3 ("Amending a leg": a leg filled whole rests the quantity anew, paid like a new order within its
/// maxIn, in its own position; an empty other leg stays empty for amount 0)
#[test]
fn a_leg_filled_whole_rests_anew_and_an_empty_one_stays_empty() {
    // The whole ask at P = 2: 4,000,000 quote for the bid.
    let mut chain = hosted();
    filled(&mut chain, false, 2_000_000);
    let ask = moved(&chain, 2, P25, 1_000_000).unwrap();
    assert_eq!(
        expected(&ask),
        [(1, P1, u(6_000_000)), (2, P25, u(1_000_000))]
    );
    assert_eq!(ask.needs[0].amount, u(1_000_000));
    // The whole bid: 2,000,000 base for the ask.
    let mut chain = hosted();
    filled(&mut chain, true, 2_000_000);
    assert_eq!(
        expected(&moved(&chain, 1, P099, 1_000_000).unwrap()),
        [(1, P099, u(1_000_000)), (2, P2, u(4_000_000))]
    );
    // A leg hosted with nothing in it.
    let bid_only = hosted_on(listed(), policy_set(true, 0), ALL, [LEGS[0], (P2, 0, 2)]);
    assert_eq!(
        expected(&moved(&bid_only, 1, P099, 1_000_000).unwrap()),
        [(1, P099, u(1_000_000)), (2, P2, U256::ZERO)]
    );
    let ask_only = hosted_on(listed(), policy_set(true, 0), ALL, [(P1, 0, 1), LEGS[1]]);
    assert_eq!(
        expected(&moved(&ask_only, 2, P25, 1_000_000).unwrap()),
        [(1, P1, U256::ZERO), (2, P25, u(1_000_000))]
    );
}

/// Spec: TRANSACTIONS 3 ("Amending a leg": the fills flip whatever the policy's `minEligibleFilled`, and also when the
/// policy is disabled: it stops flips by others alone)
#[test]
fn an_amend_flips_any_fill_under_any_policy() {
    for policy in [
        policy_set(true, 800_001),
        policy_set(false, 0),
        policy_set(false, 800_001),
    ] {
        let mut chain = hosted_on(listed(), policy, ALL, LEGS);
        filled(&mut chain, true, 800_000);
        assert_eq!(
            expected(&moved(&chain, 1, P099, 2_000_000).unwrap()),
            [(1, P099, u(2_000_000)), (2, P2, u(2_800_000))]
        );
    }
}

/// Spec: TRANSACTIONS 3 ("Amending a leg", "Refused at the view": the pair's bid at or above its ask, a tick that is no
/// maker tick, a quantity worth less than minQuote or above 2^112 − 1, an older version's order); BACKEND_API 1.5
#[test]
fn a_leg_the_strategy_would_not_amend_is_refused() {
    let chain = hosted();
    let leg = |refusal: LegRefusal| BuildError::Leg(refusal);
    let no_maker_tick = || BuildError::Engine(TakeRefusal::TickOutOfRange.into());
    // The ask down to the bid's tick, the bid up to the ask's; one tick short of either is a pair.
    for (pos, tick, inside) in [(2, P1, P1 + 1), (1, P2, P2 - 1)] {
        assert_eq!(
            moved(&chain, pos, tick, 2_000_000),
            Err(leg(LegRefusal::BidNotBelowAsk))
        );
        assert!(moved(&chain, pos, inside, 2_000_000).is_ok());
    }
    assert_eq!(
        moved(&chain, 2, P099, 2_000_000),
        Err(leg(LegRefusal::BidNotBelowAsk))
    );
    // The maker grid's ends are ticks 3,600,000 and 66,599,999 (OLO_INDEXING 1.2).
    for (pos, tick) in [(1, 3_599_999), (2, 66_600_000)] {
        assert_eq!(moved(&chain, pos, tick, 2_000_000), Err(no_maker_tick()));
    }
    assert!(moved(&chain, 2, 66_599_999, 2_000_000).is_ok());
    // 2^112 − 1 is the most an order's amount field holds.
    let most = (U256::from(1u8) << 112) - U256::from(1u8);
    assert_eq!(
        built(&chain, &amend_of(2, P25, most + U256::from(1u8))),
        Err(leg(LegRefusal::AmountTooLarge))
    );
    assert!(built(&chain, &amend_of(2, P25, most)).is_ok());
    // minQuote 1,000,000: 400,000 at P = 2.5 is worth it, 399,999 is not.
    let listed = listed_as(Config {
        min_quote: 1_000_000,
        ..market_config(1, 1, 2, 300)
    });
    let dear = hosted_on(listed, policy_set(true, 0), ALL, LEGS);
    assert!(moved(&dear, 2, P25, 400_000).is_ok());
    assert_eq!(
        moved(&dear, 2, P25, 399_999),
        Err(BuildError::Engine(EngineError::BelowMinQuote))
    );
    // An amount of 0 is the strategy's word for what rests: never built, whatever the market's minQuote.
    let free = listed_as(Config {
        min_quote: 0,
        ..market_config(1, 1, 2, 300)
    });
    let free = hosted_on(free, policy_set(true, 0), ALL, LEGS);
    assert!(moved(&free, 2, P25, 1).is_ok());
    assert_eq!(
        moved(&free, 2, P25, 0),
        Err(BuildError::Engine(EngineError::BelowMinQuote))
    );
    // A spacing of 10: P25 is on it, the next tick is not.
    let coarse = listed_as(Config {
        spacing: 10,
        ..market_config(1, 1, 2, 300)
    });
    let coarse = hosted_on(coarse, policy_set(true, 0), ALL, LEGS);
    assert!(moved(&coarse, 2, P25, 2_000_000).is_ok());
    assert_eq!(moved(&coarse, 2, P25 + 1, 2_000_000), Err(no_maker_tick()));
    let mut older = hosted();
    fee_changed(&mut older);
    assert_eq!(
        moved(&older, 2, P25, 2_000_000),
        Err(BuildError::Engine(EngineError::MarketFrozen))
    );
}

/// Spec: TRANSACTIONS 3 ("Amending a leg", "Refused at the view": the clone paused; the strategy's seat missing, expired,
/// or without the action or the market: each named, and the clone's `amend` never built instead); BROKER_HOSTING
/// "Operators"; BACKEND_API 1.5 (`via`)
#[test]
fn a_strategy_that_cannot_act_is_named() {
    let refused = |chain: &Chain, why: CannotAct| {
        assert_eq!(
            moved(chain, 2, P25, 2_000_000),
            Err(BuildError::Leg(LegRefusal::CannotAct(why)))
        );
    };
    let with_seat = |seat: Ev| hosted_pair(listed(), (policy_set(true, 0), seat), LEGS);
    let mut paused = hosted();
    paused
        .block_from(&[vec![by(clone(), paused_set(true))]])
        .unwrap();
    refused(&paused, CannotAct::Paused);
    // Also where the call would change nothing.
    assert_eq!(
        moved(&paused, 2, P2, 2_000_000),
        Err(BuildError::Leg(LegRefusal::CannotAct(CannotAct::Paused)))
    );
    let mut retired = hosted();
    retired
        .block_from(&[vec![by(clone(), delegate_retired(strategy(), 1))]])
        .unwrap();
    refused(&retired, CannotAct::NoSeat);
    let now = hosted().state.book().cursor().time;
    refused(&with_seat(seat(now, ALL, true)), CannotAct::Expired);
    assert!(moved(&with_seat(seat(now + 1, ALL, true)), 2, P25, 2_000_000).is_ok());
    refused(&with_seat(seat(u64::MAX, ALL, false)), CannotAct::Market);
    // Every action but amend.
    refused(
        &with_seat(seat(u64::MAX, 1 | 4 | 8, true)),
        CannotAct::Action,
    );
    // Amend alone moves a leg that rests; one filled whole also needs claim and place.
    let mut amend_only = with_seat(seat(u64::MAX, 2, true));
    assert!(moved(&amend_only, 2, P25, 2_000_000).is_ok());
    filled(&mut amend_only, false, 2_000_000);
    refused(&amend_only, CannotAct::Action);
    let mut no_place = with_seat(seat(u64::MAX, 2 | 8, true));
    filled(&mut no_place, false, 2_000_000);
    refused(&no_place, CannotAct::Action);
}

/// Spec: TRANSACTIONS 3 ("Amending a leg": a leg to rest again goes back to its own position, or past a busy one by up to
/// 7 probes; with every one busy the build is refused); BACKEND_API 1.5 (-1001)
#[test]
fn a_leg_placed_again_goes_past_seven_busy_positions() {
    // The ask filled whole and claimed, others resting in its position 2 and the next ones; then 800,000 of the bid.
    let after = |last_busy: u32| {
        let mut chain = hosted();
        filled(&mut chain, false, 2_000_000);
        // 2,000,000 base at P = 2.
        let gone = Word::new(P2, false, 2_000_000, 2);
        chain.ok(&[vec![claimed(clone(), gone.word(), u(4_000_000))]]);
        for pos in 2..=last_busy {
            place(&mut chain, bob(), P25, false, 1_000, pos);
        }
        filled(&mut chain, true, 800_000);
        moved(&chain, 1, P099, 2_000_000)
    };
    assert_eq!(
        expected(&after(8).unwrap()),
        [(1, P099, u(2_000_000)), (9, P2, u(800_000))]
    );
    assert_eq!(
        after(9),
        Err(BuildError::Engine(EngineError::NoFreePosition))
    );
}

/// Spec: TRANSACTIONS 3 ("Amending a leg": a leg the call has to rest again goes past a busy position, never into the
/// other leg's, which its probes start past: BROKER_HOSTING "FlipStrategy")
#[test]
fn a_bid_placed_again_is_read_where_its_flip_left_it() {
    // The bid filled whole and claimed, another order resting in its position 1; then 800,000 of the ask at P = 2,
    // whose 1,600,000 quote the flip rests as a bid at P = 1 in position 3, past the ask's.
    let mut chain = hosted();
    filled(&mut chain, true, 2_000_000);
    let gone = Word::new(P1, true, 2_000_000, 1);
    chain.ok(&[vec![claimed(clone(), gone.word(), u(2_000_000))]]);
    place(&mut chain, bob(), P25, false, 1_000, 1);
    filled(&mut chain, false, 800_000);
    assert_eq!(
        expected(&moved(&chain, 2, P25, 2_000_000).unwrap()),
        [(3, P1, u(1_600_000)), (2, P25, u(2_000_000))]
    );
}

/// Spec: TRANSACTIONS 3 ("Amending a leg": an order is a leg when its position is bound to a live pair that names the
/// position, the side and the tick; what it was placed as does not count, and any other order gets the clone's `amend`)
#[test]
fn an_order_that_is_no_leg_gets_the_clones_amend() {
    let gone = |mut chain: Chain, is_bid: bool| {
        let (tick, pos) = if is_bid { (P1, 1) } else { (P2, 2) };
        let word = Word::new(tick, is_bid, 2_000_000, pos);
        chain.ok(&[vec![cancelled(clone(), word.word())]]);
        chain
    };
    let clones = |mut chain: Chain, tick: u32, is_bid: bool, pos: u32, to: u32| {
        place(&mut chain, clone(), tick, is_bid, 500_000, pos);
        moved(&chain, pos, to, 700_000).unwrap()
    };
    // The clone's own order in the place the ask had rested in and left: the leg, for the strategy.
    let there = clones(gone(hosted(), false), P2, false, 2, P25);
    assert_eq!(
        expected(&there),
        [(1, P1, u(2_000_000)), (2, P25, u(700_000))]
    );
    // There at another tick, or on the other side at the leg's own tick; in a position no leg rested in, at the leg's
    // tick on its side.
    assert!(is_the_clones(&clones(
        gone(hosted(), false),
        P2 + 1,
        false,
        2,
        P25
    )));
    assert!(is_the_clones(&clones(
        gone(hosted(), false),
        P2,
        true,
        2,
        P15
    )));
    assert!(is_the_clones(&clones(
        gone(hosted(), false),
        P2,
        false,
        7,
        P25
    )));
    // The bid's place likewise.
    let there = clones(gone(hosted(), true), P1, true, 1, P099);
    assert_eq!(
        expected(&there),
        [(1, P099, u(700_000)), (2, P2, u(2_000_000))]
    );
    assert!(is_the_clones(&clones(
        gone(hosted(), true),
        P1 - 1,
        true,
        1,
        P099
    )));
    // A leg hosted empty has never rested: an order where the pair names it is no leg.
    let bid_only = hosted_on(listed(), policy_set(true, 0), ALL, [LEGS[0], (P2, 0, 2)]);
    assert!(is_the_clones(&clones(bid_only, P2, false, 2, P25)));
    // The pair cancelled, both its legs with it: the same place at the same tick is no leg any more.
    let mut ended = gone(gone(hosted(), false), true);
    let pair = Pair {
        bid_pos: 1,
        ask_pos: 2,
        bid_tick: P1,
        ask_tick: P2,
        market: 1,
        version: 1,
    };
    ended
        .block_from(&[vec![by(strategy(), pair_cancelled(1, pair))]])
        .unwrap();
    assert!(is_the_clones(&clones(ended, P2, false, 2, P25)));
}

/// Spec: TRANSACTIONS 3 ("Amending a leg": a leg is an order of the clone's in the market's current version, at the
/// position of its pair)
#[test]
fn a_leg_is_the_clones_in_the_current_version() {
    let mut chain = hosted();
    let leg = |chain: &Chain, clone: Address, pos: u32| {
        let key = (MarketId(1), VersionNo(1), Pos(pos));
        leg_at(&chain.state, clone, key).map(|(pair, is_bid)| (pair.pair_id, is_bid))
    };
    assert_eq!(leg(&chain, clone(), 1), Some((1, true)));
    assert_eq!(leg(&chain, clone(), 2), Some((1, false)));
    assert_eq!(leg(&chain, clone(), 3), None);
    assert_eq!(leg(&chain, owner(), 2), None);
    // The pair stays in version 1 when the market moves to version 2.
    fee_changed(&mut chain);
    assert_eq!(leg(&chain, clone(), 1), None);
    assert_eq!(leg(&chain, clone(), 2), None);
}

/// Spec: TRANSACTIONS 3 ("Amending a leg": the leg is the pair's whose leg last rested in the position); EVENTS 5.6 (the
/// binding of a position)
#[test]
fn a_position_names_the_pair_that_rested_there_last() {
    // Pair 1's ask cancelled; pair 2 hosted with its ask in the same position at P = 2.5.
    let mut chain = hosted();
    let old = Word::new(P2, false, 2_000_000, 2);
    chain.ok(&[vec![cancelled(clone(), old.word())]]);
    let pair = Pair {
        bid_pos: 5,
        ask_pos: 2,
        bid_tick: P1,
        ask_tick: P25,
        market: 1,
        version: 1,
    };
    let (bid, ask) = (
        Word::new(P1, true, 300_000, 5),
        Word::new(P25, false, 400_000, 2),
    );
    chain
        .block_from(&[vec![
            by(book(), placed(clone(), bid.word())),
            by(book(), placed(clone(), ask.word())),
            by(strategy(), pair_set(2, pair)),
        ]])
        .unwrap();
    let build = moved(&chain, 2, P2, 600_000).unwrap();
    let pair = build.expected_pair.unwrap();
    assert_eq!(
        (pair.pair_id, pair.bid.quantity, pair.ask.quantity),
        (2, u(300_000), u(600_000))
    );
}

/// Spec: TRANSACTIONS 2 ("Payouts": `amendPair` takes no `Settlement`, so a release asked to the wallet through a clone
/// is refused), 1 (an amend's maxIn is required, and held to the amended side's whole new escrow)
#[test]
fn a_legs_amend_is_held_to_what_was_asked() {
    let chain = hosted();
    let wallet = Intent {
        release: Some(Release::Wallet),
        ..amend_of(2, P25, u(2_000_000))
    };
    assert_eq!(
        built(&chain, &wallet),
        Err(BuildError::Illegal(Illegal {
            parameter: "release"
        }))
    );
    let with = |max_in: Option<U256>| {
        let bounds = ConfirmedBounds {
            max_in,
            ..ConfirmedBounds::default()
        };
        let view = Overlay::new(&chain.state);
        build(&view, &amend_of(1, P099, u(3_000_001)), &bounds, &ctx())
    };
    // quoteUp(3,000,001, 0.99) = 2,970,001.
    assert!(with(Some(u(2_970_001))).is_ok());
    assert!(matches!(
        with(Some(u(2_970_000))),
        Err(BuildError::Unenforceable {
            constraint: "maxIn"
        })
    ));
    assert!(matches!(with(None), Err(BuildError::MissingBounds { .. })));
}
