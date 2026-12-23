//! Flips that do nothing where a take would run them (TRANSACTIONS 3, "Flips"; BROKER_HOSTING "FlipStrategy",
//! `_placeAt`: a leg lands at its position or on one of the probes past it): the pairs that find no place at all, which
//! are not on offer, and those that keep each other from landing, of which the ones that give the taker more stay.

use super::*;
use std::collections::BTreeSet;

const BILLION: u64 = 1_000 * MILLION;

/// Spec: TRANSACTIONS 3 ("Flips": the flips picked are replayed together on the view, by strategy address, then pair
/// id; one can change where a later one's leg lands, and a flip that does nothing in it is left out); BROKER_HOSTING
/// "FlipStrategy" (`_placeAt`: a leg lands at its position or on one of the probes past it, `SlotBusy` past those)
#[test]
fn a_flip_that_finds_no_room_is_left_out() {
    // Bob's ask at P 2.39567 is too far past the legs to be a backup of theirs.
    let mut chain = hosting(50);
    rest(
        &mut chain,
        bob(),
        ASK + 5_000,
        false,
        u(5_000_000_000_000),
        1,
    );
    // Two pairs whose empty ask legs share position 50, Alice's orders in the 7 positions past it.
    for (id, tick) in [(1, ASK - 1_000), (2, ASK - 900)] {
        let bid = (BID - 1_000, u(MILLION), 10 * id);
        host(&mut chain, id, 1, bid, (tick, U256::ZERO, 50));
        fill(&mut chain, 10 * id, 1, u(MILLION));
    }
    for pos in 51..=57 {
        rest(&mut chain, alice(), ASK + 10_000, false, u(MILLION), pos);
    }
    for gas in [at(1, 1_000), None] {
        let q = buy(&chain, 2 * MILLION, gas, 64);
        // The first takes the position; the second finds none, and Bob's ask fills in for it: 2,335,670 + 2,395,670,
        // fee ceil(236.57) = 237.
        assert_eq!((pairs(&q), q.complete), (vec![1], true));
        assert_eq!(q.outcome.quote_amount, u(4_731_577));
        let filled: Vec<OrderKey> = q.outcome.fills.iter().map(|f| f.order).collect();
        let key = |pos| OrderKey::Pool((MarketId(1), VersionNo(1), crate::protocol::Pos(pos)));
        assert_eq!(filled, [key(50), key(1)]);
    }
}

/// Spec: TRANSACTIONS 3 ("Flips": a flip that does nothing in the replay is left out); BACKEND_API 1.5 (no order the
/// request could fill is not less than a unit of one)
#[test]
fn a_book_of_flips_that_do_nothing_has_nothing_on_offer() {
    let mut chain = hosting(50);
    let bid = (BID - 1_000, u(MILLION), 10);
    host(&mut chain, 1, 1, bid, (ASK, U256::ZERO, 50));
    fill(&mut chain, 10, 1, u(MILLION));
    // Alice's bids hold the leg's position and the 7 past it.
    for pos in 50..=57 {
        rest(&mut chain, alice(), BID, true, u(MILLION), pos);
    }
    for gas in [at(1, 1_000), None] {
        let req = request(Fixed::BaseOut(u(MILLION)), gas, 64);
        let refused = quote(&Overlay::new(&chain.state), &req);
        assert_eq!(refused, Err(EngineError::NothingExecutable));
    }
}

/// Pairs that wait to add `added` at ASK − 1,000 each, and find no place for it.
fn without_a_place(added: &[u64]) -> Chain {
    let mut chain = hosting(50);
    for (id, added) in (1u32..).zip(added) {
        let bid = (BID - 1_000, u(*added), 100 * id);
        host(&mut chain, id, 1, bid, (ASK - 1_000, U256::ZERO, 50));
        fill(&mut chain, 100 * id, 1, u(*added));
    }
    // Alice's bids, under every ask here, hold the legs' position and the 7 past it.
    for pos in 50..=57 {
        rest(&mut chain, alice(), BID - 5_000, true, u(MILLION), pos);
    }
    chain
}

/// Spec: TRANSACTIONS 3 ("Flips": a flip that does nothing in the replay is left out; "Picking orders": an order that
/// saves less than its gas is passed over)
#[test]
fn with_gas_counted_a_flip_that_does_nothing_leaves_its_place_to_what_rests() {
    // Twenty orders of 1,000 save 15 wei each over Bob's and cost 620 at 1/10 wei a gas. The flip, worth its gas, does
    // nothing: Bob's order alone takes its place, 72,600 and 6,200 of gas.
    let mut chain = without_a_place(&[5 * MILLION]);
    rest(&mut chain, bob(), ASK, false, u(5_000_000_000_000), 1);
    for pos in 200..220 {
        rest(&mut chain, alice(), ASK - 1_500, false, u(1_000), pos);
    }
    let q = buy(&chain, 2 * MILLION, at(1, 10), 64);
    assert_eq!((pairs(&q).len(), q.outcome.fills.len()), (0, 1));
    assert_eq!((q.complete, q.gas), (true, 78_800));
}

/// Spec: TRANSACTIONS 3 ("Flips": a flip that does nothing is left out with all the others that find no place; the take
/// by price alone goes down the prices until it fills the request)
#[test]
fn pairs_that_find_no_place_hide_no_flip_behind_them() {
    // Seven of 5e9 with no place at ASK − 1,000, alone or behind 1,024 of 1,000 that have none either; one of 5e9 with
    // a place at ASK − 900, and Bob's order at ASK + 1,000.
    let billions = 5_000_000_000;
    for dust in [0, 1_024] {
        let mut added = vec![1_000; dust];
        added.extend([billions; 7]);
        let mut chain = without_a_place(&added);
        let last = u32::try_from(dust).unwrap() + 8;
        let leg = (ASK - 900, u(billions), U256::ZERO);
        pending_ask(&mut chain, last, leg, 9_000_000);
        let five = u(5_000_000_000_000);
        rest(&mut chain, bob(), ASK + 1_000, false, five, 1);
        for gas in [at(1, 1_000), None] {
            for most in [1, 64] {
                // 11,683,350,000 and a fee of 584,168; Bob's order would cost 11,778,938,918.
                let q = buy(&chain, billions, gas, most);
                assert_eq!((pairs(&q), q.complete), (vec![last], true));
                assert_eq!(q.outcome.quote_amount, u(11_683_934_168));
            }
        }
    }
}

/// `added` base each, at ASK − 1,000, from pairs whose ask legs share position 50, the 7 past it held by Alice's bids:
/// any lands there alone, and of two the first in the call.
fn sharing_a_place(added: &[u64]) -> Chain {
    let mut chain = hosting(50);
    for (id, added) in (1u32..).zip(added) {
        let bid = (BID - 1_000, u(*added), 100 * id);
        host(&mut chain, id, 1, bid, (ASK - 1_000, U256::ZERO, 50));
        fill(&mut chain, 100 * id, 1, u(*added));
    }
    for pos in 51..=57 {
        rest(&mut chain, alice(), BID - 5_000, true, u(MILLION), pos);
    }
    chain
}

/// Spec: TRANSACTIONS 3 ("Flips": the flips picked are replayed together, by strategy address, then pair id: one can
/// change where a later one's leg lands; one that finds no place is left out, with every other that waits for the place
/// it lost, and the one that gives the taker the most has it)
#[test]
fn however_many_pairs_share_a_place_one_of_them_is_carried() {
    for colliding in [2u32, 8, 20] {
        for largest_first in [true, false] {
            // Of 39,000,000 the largest, each 1,000,000 less than the next.
            let steps = 0..u64::from(colliding);
            let mut added: Vec<u64> = steps.map(|less| (39 - less) * MILLION).collect();
            if !largest_first {
                added.reverse();
            }
            let largest = if largest_first { 1 } else { colliding };
            let mut chain = sharing_a_place(&added);
            // One more, 100 ticks dearer, has a place of its own.
            let leg = (ASK - 900, u(MILLION), U256::ZERO);
            pending_ask(&mut chain, colliding + 1, leg, 9_000_000);
            rest(&mut chain, bob(), ASK, false, u(1_000), 1);
            // What the largest and the last hold, 93,427,800 and a fee of 4,672, and a little more.
            for gas in [at(1, 1_000_000), None] {
                let budget = request(Fixed::QuoteIn(u(93_440_000)), gas, 2);
                let q = quote(&Overlay::new(&chain.state), &budget).unwrap();
                assert_eq!(pairs(&q), [largest, colliding + 1], "{colliding}");
            }
        }
    }
}

/// Spec: TRANSACTIONS 3 ("Better": of the takes picked, the one that gives more for what it pays)
#[test]
fn a_cheaper_take_picked_later_stands() {
    // Two pairs of 3e9 share a place at ASK − 1,000. A pair of 5e9 at ASK − 900 has its own, and Bob's order is at ASK
    // + 1,000. The first take is whole with his; the next one takes the other pair instead: 3e9 at 2.33567 and 2e9 at
    // 2.33667 are 11,680,350,000, and a fee of 584,018.
    let mut chain = sharing_a_place(&[3_000_000_000, 3_000_000_000]);
    let leg = (ASK - 900, u(5_000_000_000), U256::ZERO);
    pending_ask(&mut chain, 3, leg, 9_000_000);
    let five = u(5_000_000_000_000);
    rest(&mut chain, bob(), ASK + 1_000, false, five, 1);
    for gas in [at(1, 1_000), None] {
        let q = buy(&chain, 5_000_000_000, gas, 64);
        assert_eq!(pairs(&q), [1, 3]);
        assert_eq!(q.outcome.quote_amount, u(11_680_934_018));
    }
}

/// Spec: TRANSACTIONS 3 ("Flips": of the flips that wait for one place, one that the take picked has it, before a
/// larger one that it did not)
#[test]
fn a_flip_too_dear_to_be_picked_takes_no_place() {
    // Two pairs of 2,000,000 and 3,000,000 wait for position 50 at ASK − 1,000, and one of 9,000,000 at ten times the
    // price. Bob's order fills what the second leaves.
    let mut chain = sharing_a_place(&[2 * MILLION, 3 * MILLION]);
    let dear = (ASK + 900_000, U256::ZERO, 50);
    let bid = (BID - 1_000, u(9 * MILLION), 900);
    host(&mut chain, 3, 1, bid, dear);
    fill(&mut chain, 900, 1, bid.1);
    rest(&mut chain, bob(), ASK, false, u(5_000_000_000_000), 1);
    for gas in [at(1, 1_000_000), None] {
        let q = buy(&chain, 4 * MILLION, gas, 64);
        // 3,000,000 at 2.33567 and 1,000,000 at 2.34567: 9,352,680 and a fee of 468.
        assert_eq!((pairs(&q), q.outcome.quote_amount), (vec![2], u(9_353_148)));
    }
}

/// Spec: TRANSACTIONS 3 ("Flips": the places are given out in three orders, to the best priced in the last)
#[test]
fn a_better_priced_flip_has_the_place_when_the_largest_is_too_dear() {
    // Two pairs wait for position 50: one bids 13,962,922,700,000 a hundredth under the best price, and one more than
    // as much again at an eighth of it. The 7 bids past it and 17 others, of 3 × 10^11 each, pay next to nothing.
    let mut chain = hosting(50);
    let trillion = 1_000_000_000_000;
    for pos in 51..75 {
        let bid = u(trillion / 10 * 3);
        rest(&mut chain, alice(), BID - 5_000_000, true, bid, pos);
    }
    for (id, behind, filled) in [
        (1, 2_010, 13_691_400_000_000),
        (2, 798_245, 15_228_500_000_000),
    ] {
        let ask = (ASK + 2_500, u(filled), 100 * id);
        host(&mut chain, id, 1, (BID - behind, U256::ZERO, 50), ask);
        fill(&mut chain, 100 * id, 1, u(filled));
    }
    // The first with those bids fills 20 × 10^12, and gives more than the second, which has more than as much to give.
    for gas in [at(1, 1_000_000), None] {
        let sale = request(Fixed::BaseIn(u(20 * trillion)), gas, 64);
        let q = quote(&Overlay::new(&chain.state), &sale).unwrap();
        assert_eq!((pairs(&q), q.complete), (vec![1], true));
        assert!(q.outcome.quote_amount > u(32 * trillion));
    }
}

/// Spec: TRANSACTIONS 3 ("Flips": the take is picked again among the flips that have a place in the call's order, by
/// strategy address, then pair id)
#[test]
fn flips_that_land_in_another_order_alone_are_not_picked_again() {
    // Of the positions from 43 to 57, 50 and 57 are free. The first pair waits for 50 and those past it, the second,
    // larger, for 43 and those past it, where 50 alone is free: both land when the second, a tick better priced, runs
    // first, and in the call the first takes 50 from it: so the second, which gives more, has the place, and the first
    // none. A third, dearer, has its own place.
    let mut chain = hosting(50);
    let waiting = [
        (1, 50, ASK - 1_000, MILLION),
        (2, 43, ASK - 1_001, 2 * MILLION),
        (3, 1_000, ASK - 900, 5 * MILLION),
    ];
    for (id, place, tick, added) in waiting {
        let bid = (BID - 1_000, u(added), 100 * id);
        host(&mut chain, id, 1, bid, (tick, U256::ZERO, place));
        fill(&mut chain, 100 * id, 1, u(added));
    }
    for pos in (43..=57).filter(|pos| ![50, 57].contains(pos)) {
        rest(&mut chain, alice(), BID - 5_000, true, u(MILLION), pos);
    }
    for gas in [at(1, 1_000_000), None] {
        let q = buy(&chain, 3 * MILLION, gas, 64);
        assert_eq!((pairs(&q), q.outcome.base), (vec![2, 3], u(3 * MILLION)));
    }
}

/// Spec: TRANSACTIONS 3 ("Flips": the places are given out in three orders, in the second to the flip that gives the
/// most, picked or not)
#[test]
fn a_larger_flip_takes_the_place_when_the_picked_ones_fall_short() {
    // The pairs of the last test, and nothing that rests: 4,000,000 is more than the first two can give, one at a time.
    let mut chain = sharing_a_place(&[2 * MILLION, 3 * MILLION]);
    let bid = (BID - 1_000, u(9 * MILLION), 900);
    host(&mut chain, 3, 1, bid, (ASK + 1_000, U256::ZERO, 50));
    fill(&mut chain, 900, 1, bid.1);
    for gas in [at(1, 1_000_000), None] {
        let q = buy(&chain, 4 * MILLION, gas, 64);
        assert_eq!((pairs(&q), q.outcome.base), (vec![3], u(4 * MILLION)));
    }
}

/// Spec: TRANSACTIONS 3 ("Flips": the replay is by strategy address, then pair id; of flips that keep each other from
/// landing, the one that gives the taker more has the place)
#[test]
fn a_flip_that_gives_little_keeps_no_other_from_landing() {
    // Two pairs wait for position 50, the 7 past it busy, and run in order: the first gives next to nothing. To a buy
    // it sells 1,000. To a sale it bids for 23,440,000,000 base at P 1e-7, more than the second's 5,000,000, and pays
    // 2,344 for them.
    let large = 5 * MILLION;
    for is_bid in [false, true] {
        let mut chain = hosting(50);
        for (id, filled) in [(1, 1_000), (2, large)] {
            let (bid, ask) = match (is_bid, id) {
                (false, _) => (
                    (BID - 1_000, u(filled), 100 * id),
                    (ASK - 1_000, U256::ZERO, 50),
                ),
                (true, 1) => ((27_900_000, U256::ZERO, 50), (ASK, u(filled), 100)),
                (true, _) => ((BID, U256::ZERO, 50), (ASK, u(filled), 200)),
            };
            host(&mut chain, id, 1, bid, ask);
            fill(&mut chain, 100 * id, 1, u(filled));
        }
        // On the other side of the book, where the take fills none of them.
        for pos in 51..=57 {
            let tick = if is_bid { ASK + 5_000 } else { BID - 5_000 };
            rest(&mut chain, alice(), tick, !is_bid, u(MILLION), pos);
        }
        // A little more than the second gives, so that the first is picked too.
        let fixed = if is_bid {
            Fixed::QuoteOut(u(11_730_000))
        } else {
            Fixed::QuoteIn(u(11_681_000))
        };
        for gas in [at(1, 1_000_000), None] {
            let mut req = request(fixed, gas, 64);
            req.rests = true;
            req.limit_tick = is_bid.then_some(Tick(27_900_000));
            let q = quote(&Overlay::new(&chain.state), &req).unwrap();
            assert_eq!(pairs(&q), [2], "{is_bid}");
            assert!(q.outcome.base >= u(large));
        }
    }
}

/// Spec: TRANSACTIONS 3 ("Flips": the flips are replayed by strategy address, then pair id, and one can change where a
/// later one's leg lands; "Better": the take that fills more of the request)
#[test]
fn going_on_never_leaves_a_take_that_fills_less() {
    // Three empty ask legs of one position, the 7 past it taken: whichever flips first holds it, the others nothing.
    let mut chain = hosting(50);
    let legs = [
        (ASK - 800, MILLION),
        (ASK - 1_000, 5 * MILLION),
        (ASK - 1_000, 4 * MILLION),
    ];
    for (id, (tick, added)) in (1u32..).zip(legs) {
        let bid = (BID - 1_000, u(added), 100 * id);
        host(&mut chain, id, 1, bid, (tick, U256::ZERO, 50));
        fill(&mut chain, 100 * id, 1, u(added));
    }
    for pos in 51..=57 {
        rest(&mut chain, alice(), BID, true, u(MILLION), pos);
    }
    // 8,000,000 at P 2.4, more than any: the second and third, of which the second runs; without the third the first
    // and second, of which the first runs, for less.
    let req = request(Fixed::QuoteIn(u(19_200_000)), None, 2);
    let q = quote(&Overlay::new(&chain.state), &req).unwrap();
    assert_eq!((pairs(&q), q.outcome.base), (vec![2], u(5 * MILLION)));
}

/// Spec: TRANSACTIONS 3 ("Flips": only a flip whose leg took the place, or a probe past it, is in another's way)
#[test]
fn a_flip_with_a_place_of_its_own_is_in_no_others_way() {
    // The first and the second wait for position 50, the 7 past it busy; the second gives more. The third, which gives
    // the least of them, has its own place.
    let mut chain = hosting(50);
    let legs = [(2, 50), (5, 50), (1, 301)];
    for (id, (millions, place)) in (1u32..).zip(legs) {
        let added = u(millions * MILLION);
        let ask = (ASK - 1_000, U256::ZERO, place);
        host(&mut chain, id, 1, (BID - 1_000, added, 100 * id), ask);
        fill(&mut chain, 100 * id, 1, added);
    }
    for pos in 51..=57 {
        rest(&mut chain, alice(), BID - 5_000, true, u(MILLION), pos);
    }
    let all = request(Fixed::QuoteIn(u(100 * MILLION)), None, 64);
    let q = quote(&Overlay::new(&chain.state), &all).unwrap();
    assert_eq!((pairs(&q), q.outcome.base), (vec![2, 3], u(6 * MILLION)));
}

/// Spec: TRANSACTIONS 3 ("Picking orders": the take that price alone picks, whatever gas costs; "Better": a take that
/// fills more is not the better when it gives no more)
#[test]
fn the_take_by_price_is_the_same_whatever_gas_costs() {
    // Two pairs wait for position 50, the 7 past it busy: each would bid for three fifths of the sale, and one lands.
    // Behind them a bid of 100 wei for 1e16, which pays nothing for the 2e12 that are left.
    let mut chain = hosting(50);
    let billion = 1_000_000_000;
    for id in [1, 2] {
        let (bid, ask) = ((BID, U256::ZERO, 50), (ASK, u(3_000 * billion), 100 * id));
        host(&mut chain, id, 1, bid, ask);
        fill(&mut chain, 100 * id, 1, u(3_000 * billion));
    }
    for pos in 51..=57 {
        rest(&mut chain, alice(), ASK + 5_000, false, u(MILLION), pos);
    }
    let worthless = crate::protocol::grid::tick_at(100_000, -19).unwrap().0;
    rest(
        &mut chain,
        bob(),
        worthless,
        true,
        u(10_000_000 * billion),
        1,
    );
    let view = Overlay::new(&chain.state);
    // At a billion wei a gas the take costs more than it gives, and one that sells more loses less on each.
    for gas in [None, at(1, 1), at(billion, 1)] {
        let req = request(Fixed::BaseIn(u(5_000 * billion)), gas, 64);
        let take = quote_by_price(&view, &req, VersionNo(1)).unwrap();
        assert_eq!((pairs(&take), take.complete), (vec![1], false));
        assert_eq!(take.outcome.fills.len(), 1);
    }
}

/// Spec: TRANSACTIONS 3 ("Flips": of those that wait for one place, the one that gives the taker the most, quote to a
/// sale, has it)
#[test]
fn a_flip_that_fills_a_sale_for_nothing_keeps_no_other_from_landing() {
    // Two pairs wait for position 50, the 7 past it busy: the first would bid for 23.45 × 10^12 at P 1e-7, the second
    // for a little more than 5 × 10^12 at the best price. The sale is of more than that.
    let mut chain = hosting(50);
    let trillion = 1_000_000_000_000;
    for (id, tick, filled) in [(1, 27_900_000, MILLION), (2, BID, 5 * trillion)] {
        let (bid, ask) = ((tick, U256::ZERO, 50), (ASK, u(filled), 100 * id));
        host(&mut chain, id, 1, bid, ask);
        fill(&mut chain, 100 * id, 1, u(filled));
    }
    for pos in 51..=57 {
        rest(&mut chain, alice(), ASK + 5_000, false, u(MILLION), pos);
    }
    for gas in [at(1, 1_000_000), None] {
        let sale = request(Fixed::BaseIn(u(5 * trillion + trillion / 100)), gas, 64);
        let q = quote(&Overlay::new(&chain.state), &sale).unwrap();
        assert_eq!((pairs(&q), q.complete), (vec![2], false));
    }
}

/// Spec: TRANSACTIONS 3 ("Flips": the places are given out in three orders and the best take stands)
#[test]
fn a_better_priced_flip_has_its_place_though_another_would_fill_the_sale() {
    // Two pairs wait for position 50, the 7 past it busy. The first bids 5% lower for a little more than 10^9, and
    // gives more; the second at the best price for 10^9. Bob bids for the rest 10% lower.
    let billion = 1_000 * MILLION;
    let mut chain = hosting(50);
    for (id, tick, filled) in [(1, BID - 11_700, billion / 100 * 101), (2, BID, billion)] {
        let ask = (ASK + 2_500, u(filled), 100 * id);
        host(&mut chain, id, 1, (tick, U256::ZERO, 50), ask);
        fill(&mut chain, 100 * id, 1, u(filled));
    }
    for pos in 51..=57 {
        rest(&mut chain, alice(), ASK + 5_000, false, u(MILLION), pos);
    }
    rest(&mut chain, bob(), BID - 23_400, true, u(5_000 * billion), 1);
    for gas in [at(1, 1_000_000), None] {
        let sale = request(Fixed::BaseIn(u(3 * billion)), gas, 64);
        let q = quote(&Overlay::new(&chain.state), &sale).unwrap();
        assert_eq!((pairs(&q), q.complete), (vec![2], true));
    }
}

/// Pairs of the clone, each its id, the positions where its sold ask rests and where its empty bid leg waits, how far
/// its bid is under the best price, and what the ask held; and orders of Alice's in the positions `busy`.
fn waiting_bids(
    waiting: &[(u32, u32, u32, u32, u64)],
    busy: impl IntoIterator<Item = u32>,
) -> Chain {
    let mut chain = hosting(50);
    for (id, sold, waits, behind, filled) in waiting {
        let ask = (ASK + 2_500, u(*filled), *sold);
        host(&mut chain, *id, 1, (BID - behind, U256::ZERO, *waits), ask);
        fill(&mut chain, *sold, 1, u(*filled));
    }
    for pos in busy {
        rest(&mut chain, alice(), ASK + 5_000, false, u(1_000), pos);
    }
    chain
}

/// Spec: TRANSACTIONS 3 ("Flips": a flip that finds no place has one once a flip given its place later frees one)
#[test]
fn a_flip_turned_away_has_the_place_that_a_later_one_frees() {
    // Pairs 2 and 4, the largest, wait at 50; pair 1's sold ask holds 51 and its bid waits at 101. In every order 2 has
    // 50 and 4 none before pair 1 has its place: then 4 has 51. The sale needs all three.
    let waiting = [
        (1, 51, 101, 2_000, 70 * BILLION),
        (2, 200, 50, 0, 100 * BILLION),
        (3, 300, 50, 0, 37_683),
        (4, 400, 50, 0, 100 * BILLION),
    ];
    let chain = waiting_bids(&waiting, 52..=57);
    for gas in [at(1, 1_000_000), None] {
        let sale = request(Fixed::BaseIn(u(250 * BILLION)), gas, 64);
        let q = quote(&Overlay::new(&chain.state), &sale).unwrap();
        assert_eq!((pairs(&q), q.complete), (vec![1, 2, 4], true));
    }
}

/// Spec: TRANSACTIONS 3 ("Flips": as above, as often as a flip that has its place frees one)
#[test]
fn places_freed_one_after_another_go_down_the_line() {
    // Pair 1's sold ask holds 50, where pair 2 waits; pair 2's holds 60, where pairs 3 and 4 wait; the probes past them
    // are busy. In the call pair 3, next to nothing, takes 60 before 4, which does nothing then. In every order 4 comes
    // first, then 2, then pair 1, the smallest of the others and the worst priced, which has its own place: then 2 has
    // 50, after it 4 has 60, and 3 none.
    let waiting = [
        (1, 50, 101, 2_000, 10 * BILLION),
        (2, 60, 50, 10, 90 * BILLION),
        (3, 300, 60, 20, 1_000),
        (4, 400, 60, 0, 100 * BILLION),
    ];
    let chain = waiting_bids(&waiting, (51..=57).chain(61..=67));
    for gas in [at(1, 1_000_000), None] {
        let sale = request(Fixed::BaseIn(u(195 * BILLION)), gas, 64);
        let q = quote(&Overlay::new(&chain.state), &sale).unwrap();
        assert_eq!((pairs(&q), q.complete), (vec![1, 2, 4], true));
    }
}

/// Spec: TRANSACTIONS 3 ("Flips": a place that a flip frees is given out to the flips given theirs after it, which find
/// it only when the take carries both, as well as to none); BROKER_HOSTING "FlipStrategy" (a leg that a flip claims
/// leaves its position)
#[test]
fn a_place_that_a_flip_frees_goes_to_one_carried_with_it() {
    // Pair 1's sold ask holds 51, the one place that pairs 2 and 3 may take once pair 1, first in the call, has 50. The
    // take that carries 1 and 3 meets the request: with 2 in its place, or with 3 alone, it does not.
    let waiting = [
        (1, 51, 50, 800, 100 * MILLION),
        (2, 200, 50, 0, 1_000),
        (3, 300, 50, 0, 17 * MILLION),
    ];
    let chain = waiting_bids(&waiting, 52..=57);
    for gas in [at(1, 1_000_000), None] {
        let sale = request(Fixed::BaseIn(u(116 * MILLION)), gas, 64);
        let q = quote(&Overlay::new(&chain.state), &sale).unwrap();
        assert_eq!((pairs(&q), q.complete), (vec![1, 3], true));
    }
}

/// Spec: TRANSACTIONS 3 ("Flips": as above, when another flip that was picked finds no place)
#[test]
fn a_flip_far_from_the_place_it_frees_is_run_with_the_one_that_waits_there() {
    // Pair 1's own bid lands elsewhere; its sold ask holds 53, the one place left to pair 2. Pair 4 has none.
    let waiting = [
        (1, 53, 301, 0, 20 * MILLION),
        (2, 200, 50, 0, 30 * MILLION),
        (4, 400, 60, 0, 40 * MILLION),
    ];
    let busy = (50..=67).filter(|pos| ![53, 58, 59].contains(pos));
    let chain = waiting_bids(&waiting, busy);
    for gas in [at(1, 1_000_000), None] {
        let sale = request(Fixed::BaseIn(u(50 * MILLION)), gas, 64);
        let q = quote(&Overlay::new(&chain.state), &sale).unwrap();
        assert_eq!((pairs(&q), q.complete), (vec![1, 2], true));
    }
}

/// Spec: TRANSACTIONS 3 ("Flips": as above: a flip has no place that only another, not carried, would free)
#[test]
fn a_place_that_no_flip_carried_frees_is_none() {
    // Pair 3's sold ask holds 53. Run first the second has 50 and the first 53, once the third has left it; in the call
    // the first has 50, and 53 is busy when the second's turn comes. It alone fills the request.
    let waiting = [
        (1, 100, 50, 0, 1_000),
        (2, 200, 50, 2_000, 1_000 * MILLION),
        (3, 53, 301, 0, 1_001),
    ];
    let chain = waiting_bids(&waiting, [51, 52, 54, 55, 56, 57]);
    for gas in [at(1, 1_000_000), None] {
        let sale = request(Fixed::BaseIn(u(900 * MILLION)), gas, 64);
        let q = quote(&Overlay::new(&chain.state), &sale).unwrap();
        assert!(pairs(&q).contains(&2) && q.complete, "{:?}", pairs(&q));
    }
}

/// Spec: TRANSACTIONS 3 ("Flips"); OLO_INDEXING 3 (a probe wraps past 2^32 − 1); BROKER_HOSTING "FlipStrategy" (the
/// probes past a leg's position, 7 for a build's flips)
#[test]
fn pairs_contend_as_far_as_the_probes_reach() {
    // One place is free of the first's 8 positions, the last, where the second waits, the 7 past it busy: with a pair
    // elsewhere behind them, which fills what one of them leaves.
    for first in [50u32, u32::MAX - 3] {
        let last = first.wrapping_add(7);
        let waiting = [
            (1, 1_000, first, 0, 2 * MILLION),
            (2, 2_000, last, 0, 3 * MILLION),
            (3, 3_000, 3_100, 100, 9 * MILLION),
        ];
        let busy = (0..15)
            .filter(|by| *by != 7)
            .map(|by| first.wrapping_add(by));
        let chain = waiting_bids(&waiting, busy);
        for gas in [at(1, 1_000_000), None] {
            let sale = request(Fixed::BaseIn(u(5 * MILLION)), gas, 64);
            let q = quote(&Overlay::new(&chain.state), &sale).unwrap();
            assert_eq!((pairs(&q), q.complete), (vec![2, 3], true));
        }
    }
}

/// Spec: TRANSACTIONS 3 ("Flips": at most 64 flips; the places go to the flips that were picked, then to the others)
#[test]
fn past_as_many_flips_as_a_take_carries_the_others_have_the_places_left() {
    // Sixty-two pairs side by side bid for 1,000,000 each. Pair 10 waits at 49, where 50 alone is free of the places it
    // may take, and pair 11 has none. These 64 are picked. Two more a little lower have their places among the others.
    // A dearer one, first in the call, waits at 50 with its sold ask at 57: it lands at 58 after pair 10, and takes 50
    // from it in the call.
    for spoiler in [false, true] {
        let mut waiting = vec![
            (10, 1_010, 49, 0, 5 * MILLION),
            (11, 135, 60, 0, 4 * MILLION),
            (90, 1_090, 132, 10, 900_000),
            (91, 1_091, 133, 10, 900_000),
        ];
        waiting.extend((12..74).map(|id| (id, 1_000 + id, 58 + id, 1, MILLION)));
        if spoiler {
            waiting.push((1, 57, 50, 5_000, 500_000));
        }
        let busy = (49..=67).filter(|pos| ![50, 58].contains(pos) && !(spoiler && *pos == 57));
        let mut chain = waiting_bids(&waiting, busy);
        rest(
            &mut chain,
            bob(),
            BID - 20_000,
            true,
            u(5_000_000_000_000),
            9_000,
        );
        for gas in [at(1, 1_000_000), None] {
            let sale = request(Fixed::BaseIn(u(71 * MILLION)), gas, 64);
            let q = quote(&Overlay::new(&chain.state), &sale).unwrap();
            let carried = pairs(&q);
            assert!(carried.contains(&10) && !carried.contains(&11));
            assert_eq!(carried.len(), if spoiler { 63 } else { 64 }, "{carried:?}");
        }
    }
}

/// Spec: TRANSACTIONS 3 ("Flips": the places that a flip frees stay busy to the others in the last way, and each flip
/// has its place there whichever of the others run); OLO_ROUTER "Flips" (the flips run one after another)
#[test]
fn flips_run_apart_on_a_view_that_others_ran_on_as_in_one_run() {
    // Pairs 2 and 3 wait at 50, the probes past it busy; pair 1's sold ask holds 51 and its bid waits at 101.
    let waiting = [
        (1, 51, 101, 0, MILLION),
        (2, 200, 50, 0, MILLION),
        (3, 300, 50, 0, MILLION),
    ];
    let chain = waiting_bids(&waiting, 52..=57);
    let view = Overlay::new(&chain.state);
    let flips: Vec<JitOrder> = jit::pending(&view, MarketId(1), true, &BTreeSet::new())
        .unwrap()
        .into_iter()
        .map(|(flip, _)| flip)
        .collect();
    let ids = |landed: &[JitOrder]| landed.iter().map(|flip| flip.pair_id).collect::<Vec<_>>();
    let at_once = jit::run_apart(&view, &mut view.clone(), MarketId(1), &flips).unwrap();
    let mut running = view.clone();
    let mut one_by_one = Vec::new();
    for flip in &flips {
        one_by_one.extend(
            jit::run_apart(&view, &mut running, MarketId(1), std::slice::from_ref(flip)).unwrap(),
        );
    }
    // Pair 2 has 50; 51, which pair 1 frees, stays busy to pair 3.
    assert_eq!(ids(&at_once), [1, 2]);
    assert_eq!(one_by_one, at_once);
}

/// Pairs in a line, each its sold ask on the place where the next one waits, the probes past each place busy, and one
/// pair more with no place at all; the first of them is the smallest and the worst priced.
fn a_line_of_waiting_pairs(pairs: u32) -> Chain {
    let mut waiting: Vec<(u32, u32, u32, u32, u64)> = (1..=pairs)
        .map(|id| {
            (
                id,
                100 * (id + 1),
                100 * id,
                10 * (pairs - id),
                u64::from(id) * BILLION,
            )
        })
        .collect();
    let nowhere = 100 * (pairs + 2);
    waiting.push((pairs + 1, 100 * (pairs + 5), nowhere, 0, BILLION / 2));
    let places = (1..=pairs + 2).filter(|place| *place != pairs + 1);
    let busy = places.flat_map(|place| (1..=7).map(move |probe| 100 * place + probe));
    let mut chain = waiting_bids(&waiting, busy);
    rest(&mut chain, alice(), ASK + 5_000, false, u(1_000), nowhere);
    chain
}

/// Spec: TRANSACTIONS 3 ("Flips": a flip turned away has its place once a flip given one later frees it; "The work": a
/// pick weighs at most so many orders, and is made again at most 9 times)
#[test]
#[expect(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "the test bounds how long the core takes; the core reads no clock"
)]
fn a_line_of_64_pairs_each_freeing_the_next_ones_place_is_quoted_in_time() {
    // In every order the larger and better priced come first and wait for the place that the one after them in the line
    // frees: the first has its place, and each pass of the others one more. A pair more, the best priced, has none, so
    // that the first pick has a flip that does nothing. The sale is more than they all hold.
    let chain = a_line_of_waiting_pairs(64);
    let view = Overlay::new(&chain.state);
    for gas in [at(1, 1_000_000), None] {
        let sale = request(Fixed::BaseIn(u(5_000 * BILLION)), gas, 64);
        let start = std::time::Instant::now();
        let q = quote(&view, &sale).unwrap();
        let bounds = suggested_bounds(&view, &sale, &q, 50, true).unwrap();
        // About 1 s unoptimised, as the gate runs it, and 0.03 s optimised.
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "{:?}",
            start.elapsed()
        );
        assert_eq!(pairs(&q), (1..=64).collect::<Vec<u32>>());
        assert!(!q.complete && bounds.min_out.is_some());
    }
}
