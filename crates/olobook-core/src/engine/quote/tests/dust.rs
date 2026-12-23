//! What a take leaves as dust (TRANSACTIONS 3, "Picking orders"; BACKEND_API 3.2, 3.7): less than one unit of an order,
//! used up or not, or of one still open within its limit, at a price at most twice as bad as the take's average; and
//! what takes it up, an order at most 100 bps worse than that. On the worked market at 50 ppm, against orders that cost
//! next to nothing: far from the book's prices, one wei of an ask is a unit dearer than any budget, and a bid for 2^112
//! − 1 has a unit larger than any sale.

use super::*;
use crate::derived::fixtures::carol;
use crate::engine::gas::GasPrice;
use crate::engine::quote::dust::{Dust, Unit};
use crate::protocol::take_list::ListItem;

/// The dearest ask there is room for, one wei of base.
const DEAREST: u32 = 66_599_999;
/// A price at which 2^112 − 1 base are worth 6 wei of quote.
const CHEAPEST: u32 = 4_500_000;

fn at(num: u64, den: u64) -> Option<GasPrice> {
    GasPrice::new(u(num), u(den))
}

fn take(chain: &Chain, fixed: Fixed, gas: Option<GasPrice>) -> TakeQuote {
    let mut req = TakeRequest::new(MarketId(1), fixed, None);
    req.gas = gas;
    quote(&Overlay::new(&chain.state), &req).unwrap()
}

/// Alice's order of the version `version` at no cost to her: the dearest ask, or the cheapest bid, which is the
/// largest.
fn worthless(chain: &mut Chain, is_bid: bool, version: u16) {
    let (tick, amount) = if is_bid {
        (CHEAPEST, (U256::from(1u8) << 112) - u(1))
    } else {
        (DEAREST, u(1))
    };
    let word = maker_word(tick, is_bid, amount, 900, version);
    chain.ok(&[vec![placed(alice(), word)]]);
}

/// Spec: TRANSACTIONS 3 ("Better": the take that fills more of the request, dust aside; what it leaves is dust by the
/// orders at most twice as bad as its average alone); BACKEND_API 3.4 ("One version")
#[test]
fn an_order_far_from_the_book_makes_no_missing_depth_dust() {
    for (is_bid, near) in [(false, ASK - 100), (true, BID + 100)] {
        // Version 1 holds 5e12 on each side, version 2 100,000,000 a hundred ticks better, and the worthless order.
        let mut chain = worked();
        let v2 = Config {
            version: 2,
            ..crate::derived::fixtures::market_config(1, 1, 2, 50)
        };
        let v2 = Config {
            maker_bps: 6_000,
            ..v2
        };
        chain.ok(&[vec![market_config_set(1, 2, v2.word())]]);
        let word = maker_word(near, is_bid, u(100_000_000), 1, 2);
        chain.ok(&[vec![placed(bob(), word)]]);
        worthless(&mut chain, is_bid, 2);
        let fixed = if is_bid {
            Fixed::BaseIn(u(1_000_000_000_000))
        } else {
            Fixed::QuoteIn(u(1_000_000_000_000))
        };
        for gas in [None, at(1, 100)] {
            let q = take(&chain, fixed, gas);
            assert_eq!((q.version, q.complete), (VersionNo(1), true), "{fixed:?}");
        }
        // Version 2 alone runs short of it.
        let mut req = TakeRequest::new(MarketId(1), fixed, None);
        req.version = Some(VersionNo(2));
        let q = quote(&Overlay::new(&chain.state), &req).unwrap();
        assert_eq!((q.outcome.base, q.complete), (u(100_000_000), false));
    }
}

/// Spec: TRANSACTIONS 3 (dust: less than one unit of an order the take fills, used up or not); BACKEND_API 3.2 (a
/// sale's E ≤ X, what is not sold X − E)
#[test]
fn less_than_a_unit_of_an_order_used_up_is_dust() {
    // Bob's bid holds 5e12 in units of 10,000, and nothing rests behind it.
    let chain = worked();
    for gas in [None, at(1, 100)] {
        let q = take(&chain, Fixed::BaseIn(u(5_000_000_009_999)), gas);
        assert_eq!(
            (q.outcome.base, q.residual),
            (u(5_000_000_000_000), u(9_999))
        );
        assert!(q.complete);
        // One more is a whole unit that no order has.
        let q = take(&chain, Fixed::BaseIn(u(5_000_000_010_000)), gas);
        assert_eq!((q.outcome.base, q.complete), (u(5_000_000_000_000), false));
    }
}

/// P 2.34, and the ticks a hundredth worse than it, for a sale and for a buy: 2.3166 and 2.3634.
const ROUND: u32 = 34_334_000;
const WORSE: [(bool, u32); 2] = [(true, 34_331_660), (false, 34_336_340)];

/// The tick of `mantissa × 10^exp`.
fn tick(mantissa: u32, exp: i32) -> u32 {
    crate::protocol::grid::tick_at(mantissa, exp).unwrap().0
}

/// The ticks twice as bad as P 2.34, for a sale and for a buy: 1.17 and 4.68.
fn twice() -> [(bool, u32); 2] {
    [(true, tick(117_000, -5)), (false, tick(468_000, -5))]
}

/// The tick `by` ticks further from the best price than `tick`.
fn further(is_bid: bool, tick: u32, by: u32) -> u32 {
    if is_bid { tick - by } else { tick + by }
}

/// A request that takes `base` at P 2.34 from the orders resting there, and has about `left` base more to take.
fn past(is_bid: bool, base: u64, left: u64) -> Fixed {
    if is_bid {
        return Fixed::BaseIn(u(base + left));
    }
    // At 50 ppm.
    let quote = u(base + left) * u(234) / u(100);
    Fixed::QuoteIn(quote + quote / u(20_000))
}

/// Spec: TRANSACTIONS 3, BACKEND_API 3.2 (dust: less than one unit of an order still open at a price at most twice as
/// bad as the take's average, and of no order further)
#[test]
fn an_order_at_most_twice_as_bad_as_the_average_tells_what_is_dust() {
    for (is_bid, worse) in twice() {
        for by in [0, 1] {
            // Bob's 1,000,005 are in units of 1. Alice's units are of 10,000: 5,000 more are less than one of them.
            let mut chain = market(50);
            rest(&mut chain, bob(), ROUND, is_bid, u(1_000_005), 1);
            let tick = further(is_bid, worse, by);
            rest(&mut chain, alice(), tick, is_bid, u(5_000_000_000_000), 2);
            for gas in [None, at(1, 1_000_000)] {
                let q = take(&chain, past(is_bid, 1_000_005, 5_000), gas);
                assert_eq!((q.outcome.base, q.complete), (u(1_000_005), by == 0));
            }
        }
    }
}

/// Spec: TRANSACTIONS 3 (an order at a price more than twice as bad as the average says nothing about dust, even one
/// that the take fills: what it leaves goes on to finer orders)
#[test]
fn an_order_filled_far_from_the_average_makes_no_dust() {
    // After Bob's 1,000,005 there is enough left for one of Alice's units of 10,000 and about six tenths of another.
    for (is_bid, worse) in twice() {
        let left = if is_bid { 16_000 } else { 33_000 };
        // One tick past twice as bad as the average, which her unit moves by less than a hundredth; and well within it.
        let within = further(!is_bid, worse, 50_000);
        for (tick, tells) in [(further(is_bid, worse, 6_000), false), (within, true)] {
            let mut chain = market(50);
            rest(&mut chain, bob(), ROUND, is_bid, u(1_000_005), 1);
            rest(&mut chain, alice(), tick, is_bid, u(5_000_000_000_000), 2);
            for gas in [None, at(1, 1_000_000)] {
                let q = take(&chain, past(is_bid, 1_000_005, left), gas);
                assert_eq!((q.outcome.base, q.complete), (u(1_010_005), tells));
            }
            // Behind hers, Bob's order in units of 1 takes what is not dust, all but a wei of it.
            let behind = further(is_bid, worse, 9_000);
            rest(&mut chain, bob(), behind, is_bid, u(1_000_000), 3);
            for gas in [None, at(1, 1_000_000)] {
                let q = take(&chain, past(is_bid, 1_000_005, left), gas);
                let more = q.outcome.base - u(1_010_005);
                assert_eq!((more.is_zero(), q.complete), (tells, true), "{more}");
            }
        }
    }
}

/// Spec: TRANSACTIONS 3 (dust is less than a unit of an order at most twice as bad as the average), BACKEND_API 3.7
/// (`unspent`)
#[test]
fn less_than_a_unit_of_a_coarser_order_behind_is_left() {
    // Bids for 10^9 at P 2.34, in units of 1, and for 5e12 1.5% lower, at 2.3049, in units of 10,000.
    let mut chain = market(50);
    rest(&mut chain, bob(), ROUND, true, u(1_000_000_000), 1);
    let lower = tick(230_490, -5);
    rest(&mut chain, bob(), lower, true, u(5_000_000_000_000), 2);
    for gas in [None, at(1, 100)] {
        for left in [1, 9_999] {
            let q = take(&chain, Fixed::BaseIn(u(1_000_000_000 + left)), gas);
            assert_eq!((q.outcome.base, q.complete), (u(1_000_000_000), true));
            assert_eq!(q.residual, u(left));
        }
        let q = take(&chain, Fixed::BaseIn(u(1_000_010_000)), gas);
        assert_eq!((q.outcome.base, q.complete), (u(1_000_010_000), true));
    }
}

/// Spec: TRANSACTIONS 3 (dust is taken up only by an order at most 100 bps worse than the average, whatever the worst
/// fill is); BACKEND_API 3.4 (`limitTick`, `minOut`, `maxIn`)
#[test]
fn a_ladder_of_dust_orders_moves_no_bound() {
    // Bob's order of 5e12. A tick better, 60 of a wei; then 40 of 100 wei, each 98 bps worse than the last. An order's
    // gas is worth 155 wei of quote. 9,999 are left past his units.
    for is_bid in [true, false] {
        let (best, amount) = if is_bid {
            (BID, Fixed::BaseIn(u(1_000_000_009_999)))
        } else {
            // 1,000,000,009,999 at P 2.34567 and 50 ppm.
            (ASK, Fixed::QuoteIn(u(2_345_787_306_955)))
        };
        let bounds = |ladder: bool| {
            let mut chain = worked();
            // × 10^14: 40 steps of 98 bps stay within six figures of it.
            let mut price = if is_bid {
                234_467_000_000_000u64
            } else {
                234_567_000_000_000
            };
            for pos in 0..if ladder { 100 } else { 0 } {
                let (tick, amount) = if pos < 60 {
                    (further(!is_bid, best, 1), 1)
                } else {
                    price = price / 10_000 * if is_bid { 9_902 } else { 10_098 };
                    (tick(u32::try_from(price / 1_000_000_000).unwrap(), -5), 100)
                };
                rest(&mut chain, carol(), tick, is_bid, u(amount), 100 + pos);
            }
            let mut req = TakeRequest::new(MarketId(1), amount, None);
            req.gas = at(1, 40);
            let view = Overlay::new(&chain.state);
            let q = quote(&view, &req).unwrap();
            assert!(q.complete);
            let bounds = suggested_bounds(&view, &req, &q, 50, true).unwrap();
            (bounds.limit_tick.unwrap(), bounds.min_out.unwrap())
        };
        let ((limit, least), (plain_limit, plain_least)) = (bounds(true), bounds(false));
        if is_bid {
            // 2.34467 × 0.995 up to a tick.
            assert_eq!(plain_limit, Tick(34_333_295));
        }
        // At most 100 bps: 2.33 × 1% is 2,330 ticks.
        assert!(limit.0.abs_diff(plain_limit.0) <= 2_330, "{limit:?}");
        assert!(least * u(100) >= plain_least * u(99), "{least}");
    }
}

/// Spec: TRANSACTIONS 3 ("Dust is taken up only by an order at most 100 bps worse than the average"), so that a few wei
/// move no bound (BACKEND_API 3.4, `limitTick` never tighter than the worst fill)
#[test]
fn an_order_further_than_100_bps_takes_no_dust() {
    // Bob's order of 5e12, in units of 10,000, is used up; with 600 orders of 1,000 before it, past the 512 weighed.
    for before in [0, 600] {
        for (is_bid, worse) in WORSE {
            for by in [0, 1] {
                let mut chain = market(50);
                for pos in 0..before {
                    rest(&mut chain, bob(), ROUND, is_bid, u(1_000), 100 + pos);
                }
                rest(
                    &mut chain,
                    bob(),
                    ROUND,
                    is_bid,
                    u(5_000_000_000_000),
                    9_000,
                );
                let tick = further(is_bid, worse, by);
                rest(&mut chain, alice(), tick, is_bid, u(100_000), 9_001);
                let held = 5_000_000_000_000 + u64::from(before) * 1_000;
                for gas in [None, at(1, 1_000_000)] {
                    let q = take(&chain, past(is_bid, held, 5_000), gas);
                    // About 5,000 of Alice's, or none.
                    let more = q.outcome.base - u(held);
                    let taken = more > u(4_900) && more < u(5_100);
                    assert_eq!((taken, more.is_zero()), (by == 0, by == 1), "{more}");
                    assert!(q.complete);
                }
            }
        }
    }
}

/// Spec: TRANSACTIONS 3 (dust is what an exact input leaves); BACKEND_API 3.2 (an exact output's B' ≥ X)
#[test]
fn what_an_exact_output_still_needs_is_no_dust() {
    // Less than a unit of Bob's order, used up, is left to buy: Alice's order gives it, 200 bps dearer.
    let mut chain = market(50);
    rest(&mut chain, bob(), ROUND, false, u(5_000_000_000_000), 1);
    rest(&mut chain, alice(), ROUND + 4_680, false, u(100_000), 2);
    for gas in [None, at(1, 1_000_000), at(1, 1)] {
        let q = take(&chain, Fixed::BaseOut(u(5_000_000_005_000)), gas);
        assert_eq!((q.outcome.base, q.complete), (u(5_000_000_005_000), true));
    }
}

/// Spec: OLO_INDEXING 6 ("Absorbers": finer orders near the one the request stops at); TRANSACTIONS 3 (dust goes to an
/// order near the take's average alone)
#[test]
fn an_absorber_is_near_the_fills_and_not_the_order_it_follows() {
    // Bob's 5e12 are used up and leave 5,000. At 200 bps he has as many again, in units of 10,000 too, and just behind
    // them Alice's finer order would absorb the 5,000.
    let mut chain = market(50);
    rest(&mut chain, bob(), ROUND, true, u(5_000_000_000_000), 1);
    rest(
        &mut chain,
        bob(),
        ROUND - 4_680,
        true,
        u(5_000_000_000_000),
        2,
    );
    rest(&mut chain, alice(), ROUND - 4_690, true, u(100_000), 3);
    let q = take(&chain, Fixed::BaseIn(u(5_000_000_005_000)), None);
    assert_eq!((q.outcome.base, q.complete), (u(5_000_000_000_000), true));
}

/// Spec: TRANSACTIONS 3 ("Dust is taken up only by an order at most 100 bps worse than the average", and with gas
/// counted by one worth more than its gas; "The work": the orders past the 512 weighed follow by the same rule)
#[test]
fn with_gas_counted_an_order_far_away_takes_no_dust() {
    // Bob's order is used up and leaves 5,000. Behind it rest orders of 10, not worth their gas, which price alone
    // fills; then, among the 512 weighed or past them, Alice's, which is worth its gas and 200 bps away.
    for small in [10, 520] {
        let mut chain = market(50);
        rest(&mut chain, bob(), ROUND, true, u(5_000_000_000_000), 1);
        for pos in 0..small {
            rest(&mut chain, bob(), ROUND - 1, true, u(10), 100 + pos);
        }
        rest(&mut chain, alice(), ROUND - 4_680, true, u(100_000), 2);
        let q = take(&chain, Fixed::BaseIn(u(5_000_000_005_000)), at(1, 100));
        assert_eq!((q.outcome.fills.len(), q.complete), (1, true));
        assert_eq!(q.outcome.base, u(5_000_000_000_000));
    }
}

/// Alice's bid for `base` at no price to speak of: for 1e12 she puts up 20,000 wei of quote.
fn for_a_cent(chain: &mut Chain, base: u64, version: u16) {
    let word = maker_word(tick(200_000, -13), true, u(base), 901, version);
    chain.ok(&[vec![placed(alice(), word)]]);
}

/// Spec: TRANSACTIONS 3 ("Better": the take that fills more of the request, unless it gives no more than the other);
/// BACKEND_API 3.4 ("One version")
#[test]
fn a_version_that_fills_more_and_gives_less_is_not_taken() {
    // Version 1 bids for 99% of a sale at the market's price, version 2 for all of it at no price to speak of.
    let sale = 1_000_000_000_000;
    let mut chain = market(50);
    rest(&mut chain, bob(), BID, true, u(sale / 100 * 99), 1);
    let v2 = Config {
        version: 2,
        maker_bps: 6_000,
        ..crate::derived::fixtures::market_config(1, 1, 2, 50)
    };
    chain.ok(&[vec![market_config_set(1, 2, v2.word())]]);
    for_a_cent(&mut chain, sale, 2);
    for gas in [None, at(1, 100)] {
        let q = take(&chain, Fixed::BaseIn(u(sale)), gas);
        assert_eq!((q.version, q.complete), (VersionNo(1), false));
        // 2,321,223,300,000 and a fee of 116,061,165.
        assert_eq!(q.outcome.quote_amount, u(2_321_107_238_835));
    }
}

/// Spec: BACKEND_API 3.4 (`minOut`: the lesser output of the two takes less the slippage, not what every fill at
/// `limitTick` would give)
#[test]
fn the_least_output_is_of_what_the_take_gives() {
    // One book: 99% of the sale at the market's price and the last 1% at no price to speak of. The limit is as low as
    // that fill.
    let sale = 1_000_000_000_000;
    let mut chain = market(50);
    rest(&mut chain, bob(), BID, true, u(sale / 100 * 99), 1);
    for_a_cent(&mut chain, sale, 1);
    let q = take(&chain, Fixed::BaseIn(u(sale)), None);
    assert_eq!((q.complete, q.outcome.fills.len()), (true, 2));
    let req = TakeRequest::new(MarketId(1), Fixed::BaseIn(u(sale)), None);
    let bounds = suggested_bounds(&Overlay::new(&chain.state), &req, &q, 50, true).unwrap();
    // 99.5% of what it gives, rounded up; and the whole of the sale at most.
    let least = (q.outcome.quote_amount * u(9_950)).div_ceil(u(10_000));
    assert_eq!(
        (bounds.min_out, bounds.max_in),
        (Some(least), Some(u(sale)))
    );
    assert!(least > u(2_309_000_000_000));
    assert_eq!(
        bounds.limit_tick,
        q.outcome.fills.iter().map(|f| f.tick).min()
    );
}

/// Spec: BACKEND_API 1.5 (an amount less than a unit of every order it could fill is refused), 3.4 (it goes on to the
/// next that can give one); TRANSACTIONS 3 (before the first fill, the best price on offer stands for the average: at
/// most 100 bps worse)
#[test]
fn an_amount_under_a_unit_goes_on_to_a_near_order_alone() {
    // Bob's bid is of units of 10,000 at P 2.34. Alice's is of units of 1: at 0.001, or 100 bps lower, or a tick more.
    let sale = Fixed::BaseIn(u(9_999));
    for (tick, taken) in [
        (tick(100_000, -8), false),
        (WORSE[0].1, true),
        (WORSE[0].1 - 1, false),
    ] {
        let mut chain = market(50);
        rest(&mut chain, bob(), ROUND, true, u(5_000_000_000_000), 1);
        rest(&mut chain, alice(), tick, true, u(1_000_000), 2);
        for gas in [None, at(1, 1_000_000), at(1, 1)] {
            let mut req = TakeRequest::new(MarketId(1), sale, None);
            req.gas = gas;
            match quote(&Overlay::new(&chain.state), &req) {
                Ok(q) => assert_eq!((q.outcome.base, taken), (u(9_999), true)),
                Err(e) => assert_eq!((e, taken), (EngineError::BelowUnit, false)),
            }
        }
    }
}

/// Spec: TRANSACTIONS 2 (a crossing LIMIT GTC takes, then rests the remainder), 3 ("Which takes": it is picked by price
/// alone, since an order passed over would lie crossed behind its rest)
#[test]
fn a_take_that_rests_goes_on_past_a_coarse_order() {
    // Bob's bids of 5e12, in units of 10,000: the first is used up and leaves 5,000, less than a unit of the second.
    // Alice's of units of 1 is behind it: a tick lower, or 5% lower, where it would take up no dust.
    for behind in [ROUND - 2, tick(222_300, -5)] {
        let mut chain = market(50);
        rest(&mut chain, bob(), ROUND, true, u(5_000_000_000_000), 1);
        rest(&mut chain, bob(), ROUND - 1, true, u(5_000_000_000_000), 2);
        rest(&mut chain, alice(), behind, true, u(100_000), 3);
        let sale = Fixed::BaseIn(u(5_000_000_005_000));
        let mut req = TakeRequest::new(MarketId(1), sale, Some(Tick(behind)));
        req.rests = true;
        let q = quote_by_price(&Overlay::new(&chain.state), &req, VersionNo(1)).unwrap();
        assert_eq!(
            (q.outcome.base, q.residual),
            (u(5_000_000_005_000), U256::ZERO)
        );
        // One that rests nothing leaves them when it is far, and lets the nearer absorb them.
        req.rests = false;
        let q = quote_by_price(&Overlay::new(&chain.state), &req, VersionNo(1)).unwrap();
        assert_eq!(q.residual.is_zero(), behind == ROUND - 2);
        assert!(q.complete);
        // The coarse order is named behind, for when the first moves.
        let listed = q.list.items().map(|item| match item {
            ListItem::Pool(entry) => entry.pos.0,
            ListItem::Batch(_) => panic!("a pool order"),
        });
        assert!(listed.into_iter().any(|pos| pos == 2));
    }
}

/// Spec: TRANSACTIONS 3 ("Picking orders": gas counted from the first order; dust is what a take leaves, which one that
/// fills nothing yet does not)
#[test]
fn an_amount_under_a_unit_is_picked_with_gas_counted() {
    // Bob's bid is of units of 10,000. Five orders of 1,000 at better prices would fill most of 9,000 for five times
    // the gas of Alice's one, ten ticks below them, which is worth less than its own.
    let mut chain = market(50);
    rest(
        &mut chain,
        bob(),
        ROUND - 100,
        true,
        u(5_000_000_000_000),
        1,
    );
    for pos in 2..7 {
        rest(&mut chain, carol(), ROUND, true, u(1_000), pos);
    }
    rest(&mut chain, alice(), ROUND - 10, true, u(1_000_000), 7);
    let q = take(&chain, Fixed::BaseIn(u(9_000)), at(10, 1));
    assert_eq!((q.outcome.base, q.outcome.fills.len()), (u(9_000), 1));
}

/// Spec: TRANSACTIONS 3 (a sale's price at least half of the average, exactly)
#[test]
fn half_an_odd_average_is_not_rounded_down() {
    // Of prices in units: an average of 3, and an order at 1 or at 2 whose unit is 100.
    let of = |v: u64| alloy_primitives::U512::from(v);
    for (price, tells) in [(1, false), (2, true)] {
        let resting = [Unit {
            price: of(price),
            size: of(100),
        }];
        let mut dust = Dust::new(false, &resting, of(3));
        assert_eq!(dust.is(of(50)).unwrap(), tells);
        dust.fill(of(3), of(7)).unwrap();
        assert_eq!(dust.is(of(50)).unwrap(), tells);
        assert!(!dust.is(of(100)).unwrap());
    }
}

/// Spec: TRANSACTIONS 3 (dust is taken up only by an order at most 100 bps worse than the average, nor by a backup);
/// BACKEND_API 3.4 (`limitTick`, never tighter than the worst fill)
#[test]
fn a_backup_takes_up_no_dust() {
    // Bob's order leaves 5,000, less than one of his units. Alice's, 98 bps worse, takes 1,000 of them; Carol's, 95 bps
    // past hers, is a backup, and would take the rest.
    for (is_bid, near, far) in [
        (true, tick(231_707, -5), tick(229_506, -5)),
        (false, tick(236_293, -5), tick(238_538, -5)),
    ] {
        let mut chain = market(50);
        rest(&mut chain, bob(), ROUND, is_bid, u(5_000_000_000_000), 1);
        rest(&mut chain, alice(), near, is_bid, u(1_000), 2);
        rest(&mut chain, carol(), far, is_bid, u(100_000), 3);
        let fixed = past(is_bid, 5_000_000_000_000, 5_000);
        let view = Overlay::new(&chain.state);
        for gas in [None, at(1, 1_000_000)] {
            let mut req = TakeRequest::new(MarketId(1), fixed, None);
            req.gas = gas;
            for q in [
                quote(&view, &req).unwrap(),
                quote_by_price(&view, &req, VersionNo(1)).unwrap(),
            ] {
                assert!(q.complete);
                let ticks: Vec<Tick> = q.outcome.fills.iter().map(|fill| fill.tick).collect();
                assert_eq!(ticks, [Tick(ROUND), Tick(near)]);
                let bounds = suggested_bounds(&view, &req, &q, 50, false).unwrap();
                assert_eq!(bounds.limit_tick, Some(Tick(near)));
            }
        }
    }
}

/// Spec: OLO_INDEXING 6 ("Base mode, exact base": the smallest amount whose walk of the list fills the output);
/// TRANSACTIONS 3 (at most 100 bps worse than the average)
#[test]
fn an_exact_output_has_its_last_part_of_a_unit_from_a_near_backup_alone() {
    // Bob's units are of 10,000; the backup's of 1, 95 bps or 194 bps past his.
    for (backup, base) in [
        (tick(236_221, -5), 1_115_001),
        (tick(238_538, -5), 1_120_000),
    ] {
        let mut chain = market(50);
        rest(&mut chain, bob(), ROUND, false, u(5_000_000_000_000), 1);
        rest(&mut chain, carol(), backup, false, u(100_000), 2);
        let mut req = TakeRequest::new(MarketId(1), Fixed::BaseOut(u(1_115_001)), None);
        req.absorbers = None;
        req.backups.counts_partial = false;
        req.backups.max_bps = Some(200);
        let q = quote_by_price(&Overlay::new(&chain.state), &req, VersionNo(1)).unwrap();
        assert_eq!((q.outcome.base, q.complete), (u(base), true));
        let ListItem::Pool(last) = q.list.items().last().unwrap() else {
            panic!("a pool order")
        };
        assert_eq!(last.tick, backup);
    }
}

/// Spec: OLO_INDEXING 6 ("Quote mode": an exact quote output's A', A_w, raised to X plus s_min); TRANSACTIONS 3 (dust
/// is taken up only by an order at most 100 bps worse than the average)
#[test]
fn a_sale_for_an_exact_quote_reaches_no_backup_further_away() {
    // Bob's bid is in units of 10^7 base. A backup of units of 1, 95 bps or 195 bps past his, is worth less than a wei
    // of quote a unit at a hundred thousandth of the price, and 2.34 wei at the price: the walk at A' leaves it a part
    // of a wei, and the raise to X plus its stop bound, a market without a fee, one of its units.
    let cases = [
        (50, 900_000 * 5, 1_000_000_001, 5),
        (0, 0, 23_400_000 * 43, 0),
    ];
    for (fee, down, x, decade) in cases {
        for (backup, near) in [(231_707, true), (229_506, false)] {
            let backup = tick(backup, -5 - decade);
            let mut chain = market(fee);
            let bid = ROUND - down;
            rest(&mut chain, bob(), bid, true, u(5_000_000_000_000_000), 1);
            rest(&mut chain, carol(), backup, true, u(200_000_000), 2);
            let mut req = TakeRequest::new(MarketId(1), Fixed::QuoteOut(u(x)), None);
            req.absorbers = None;
            req.backups.counts_partial = false;
            req.backups.max_bps = Some(200);
            let view = Overlay::new(&chain.state);
            for gas in [None, at(1, 1_000_000_000)] {
                req.gas = gas;
                let q = quote_by_price(&view, &req, VersionNo(1)).unwrap();
                let ticks: Vec<Tick> = q.outcome.fills.iter().map(|fill| fill.tick).collect();
                assert!(q.complete && q.outcome.quote_amount >= u(x));
                let backup = Tick(backup);
                assert_eq!(ticks.contains(&backup), near, "{ticks:?}");
                let q = quote_version(&view, &req, VersionNo(1)).unwrap();
                let ticks: Vec<Tick> = q.outcome.fills.iter().map(|fill| fill.tick).collect();
                assert!(near || !ticks.contains(&backup), "{ticks:?}");
            }
        }
    }
}
