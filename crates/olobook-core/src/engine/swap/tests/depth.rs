//! What a swap leaves and what it refuses (BACKEND_API 3.7, "All of it, or a refusal"; TRANSACTIONS 3, what a take
//! leaves as dust), against orders that cost next to nothing and in books that run out.

use super::*;
use crate::protocol::grid::tick_at;

/// A trillion wei of either token.
const TRILLION: u64 = 1_000_000_000_000;

fn tick(mantissa: u32, exp: i32) -> u32 {
    tick_at(mantissa, exp).unwrap().0
}

/// Market `id` of the two tokens at 50 ppm, whose orders have no least worth.
fn list_free(chain: &mut Chain, id: u32) {
    let config = Config {
        min_quote: 0,
        ..market_config(id, 1, 2, 50)
    };
    let listed = market_listed(id, base_token(), quote_token(), config.word());
    chain.ok(&[vec![listed]]);
}

/// What a refused swap says can be swapped.
fn refused_with(chain: &Chain, req: &SwapRequest, gas: Option<(u64, u64)>) -> Option<U256> {
    let refused = plan(&Overlay::new(&chain.state), req, &ctx(gas));
    let Err(BuildError::Engine(EngineError::InsufficientDepth { max_amount_in })) = refused else {
        panic!("{refused:?}")
    };
    max_amount_in
}

/// Spec: BACKEND_API 3.7 ("Which market", "All of it, or a refusal"); TRANSACTIONS 3 (an order at a price more than
/// twice as bad as the take's average says nothing about dust, whatever the take's worst fill is)
#[test]
fn a_wei_filled_far_away_makes_no_market_whole() {
    // Market 1 is deep. Market 2 holds 10^10 at the best price, then two orders at one price: a wei of base and one of
    // units dearer than what is left, or bids whose escrow is one wei of quote each.
    let ten = |digits: u64| U256::from(10u8).pow(u(digits));
    let coarse = [
        (
            QUOTE,
            (ASK, false),
            tick(100_000, 1),
            u(1),
            u(200) * ten(12),
        ),
        (BASE, (BID, true), tick(100_000, -35), u(1), ten(30)),
    ];
    for (token_in, near, far, wei, coarse) in coarse {
        let mut chain = worked();
        list_free(&mut chain, 2);
        rest_in(&mut chain, 2, near, u(10_000_000_000), 1);
        rest_in(&mut chain, 2, (far, near.1), wei, 2);
        rest_in(&mut chain, 2, (far, near.1), coarse, 3);
        for gas in [None, Some((1, 100))] {
            let view = Overlay::new(&chain.state);
            let plan = plan(&view, &swap(token_in, TRILLION), &ctx(gas)).unwrap();
            assert_eq!(plan.market, MarketId(1));
            // 1e12 of quote are 999,950,002,499 and a fee: 42,629,611 units of 10,000 at 2.34567. The sale is 1e8 of
            // them at 2.34467, less a fee of 117,233,500.
            let out = if token_in == QUOTE {
                426_296_110_000
            } else {
                2_344_552_766_500
            };
            assert_eq!(plan.amount_out, u(out));
            let named = SwapRequest {
                market: Some(MarketId(2)),
                ..swap(token_in, TRILLION)
            };
            let spends = refused_with(&chain, &named, gas).unwrap();
            assert!(spends < u(TRILLION / 40), "{spends}");
        }
    }
}

/// Spec: BACKEND_API 3.7 ("All of it, or a refusal"); TRANSACTIONS 3 (a price is weighed in the average by the base
/// filled there)
#[test]
fn a_wei_at_no_price_in_front_moves_nothing() {
    // An ask of one wei at 10^-30, and a bid of one at 1,000,000: 1,000,000 wei more of quote.
    let cases = [
        (QUOTE, ((ASK, false), tick(100_000, -35)), 1),
        (BASE, ((BID, true), tick(100_000, 1)), 1_000_000),
    ];
    for (token_in, ((best, is_bid), front), more) in cases {
        // What is left past Bob's units is less than one of them.
        let req = swap(token_in, TRILLION + 5_000);
        let plain = planned_on(&worked(), &req).unwrap();
        let mut chain = worked();
        list_free(&mut chain, 2);
        rest_in(&mut chain, 2, (best, is_bid), u(5 * TRILLION), 1);
        rest_in(&mut chain, 2, (front, is_bid), u(1), 2);
        let named = SwapRequest {
            market: Some(MarketId(2)),
            ..req
        };
        let plan = planned_on(&chain, &named).unwrap();
        assert!(plan.amount_out >= plain.amount_out);
        assert!(
            plan.amount_out - plain.amount_out <= u(more),
            "{}",
            plan.amount_out
        );
        assert_eq!(
            plan.build.enforced.limit_tick,
            plain.build.enforced.limit_tick
        );
    }
}

/// Spec: BACKEND_API 3.7 ("All of it, or a refusal": a swap of `details.maxAmountIn` is not refused); TRANSACTIONS 3
/// (dust by the take's average)
#[test]
fn a_last_order_past_twice_the_average_refuses_what_it_leaves() {
    // 10^10 at P 2.34, then 5e12 in units of 10,000 at a price 1.9 times as bad, or 2.6 times. The swap needs 2,500.5
    // units of the second.
    let sale = [tick(123_000, -5), tick(900_000, -6)];
    let buy = [tick(444_600, -5), tick(608_400, -5)];
    for (is_bid, [within, past]) in [(true, sale), (false, buy)] {
        for (second, whole) in [(within, true), (past, false)] {
            let mut chain = market(50);
            rest(&mut chain, bob(), 34_334_000, is_bid, u(10_000_000_000), 1);
            rest(&mut chain, bob(), second, is_bid, u(5 * TRILLION), 2);
            let price = crate::protocol::grid::price(Tick(second));
            let req = if is_bid {
                swap(BASE, 10_025_005_000)
            } else {
                // 23,400,000,000 for the first, and 2,500.5 units at the second's price; and their fee.
                let ten = |digits: u32| U256::from(10u8).pow(u(digits.into()));
                let quote = u(25_005_000) * u(price.mantissa.into()) * ten(price.decade) / ten(43);
                let quote = u(23_400_000_000) + quote;
                let paid = quote + (quote * u(50)).div_ceil(u(1_000_000));
                swap(QUOTE, u64::try_from(paid).unwrap())
            };
            for gas in [None, Some((1, 1_000_000))] {
                let view = Overlay::new(&chain.state);
                if whole {
                    let plan = plan(&view, &req, &ctx(gas)).unwrap();
                    assert!(!plan.unspent.is_zero());
                    continue;
                }
                let most = refused_with(&chain, &req, gas).unwrap();
                let again = SwapRequest {
                    amount_in: most,
                    ..req
                };
                let plan = plan(&view, &again, &ctx(gas)).unwrap();
                assert_eq!(plan.unspent, U256::ZERO);
                let take = plan.build.estimated.unwrap();
                let base = if is_bid {
                    take.amount_in
                } else {
                    take.amount_out
                };
                assert_eq!(base, u(10_025_000_000));
            }
        }
    }
}

/// Spec: BACKEND_API 3.7 (a swap of `details.maxAmountIn` is not refused)
#[test]
fn a_swap_of_what_a_refusal_says_is_not_refused() {
    // Asks at the best price, 33 bps past it and 42, and one 8.7 times as dear; an order's gas is worth 620,000,000 wei
    // of quote. The best take ends short in the last. Of what it spends the best is one that passes over an order for
    // its gas, and ends short there too.
    let mut chain = market(50);
    let asks = [
        (979, 184_452_000_000),
        (0, 4_728),
        (771, 38_607_700),
        (844_590, 348_930_000_000),
    ];
    for (pos, (behind, amount)) in (1u32..).zip(asks) {
        rest(&mut chain, bob(), ASK + behind, false, u(amount), pos);
    }
    let (req, gas) = (swap(QUOTE, 494_469_449_948), Some((100_000, 1)));
    let view = Overlay::new(&chain.state);
    let members = members(&view, &req, &ctx(gas)).unwrap();
    let spent = |amount_in: U256| {
        let best = best_take(&view, &SwapRequest { amount_in, ..req }, &members).unwrap();
        (best.take.amounts().0, best.take.complete)
    };
    let (first, whole) = spent(req.amount_in);
    assert!(!whole);
    let (second, whole) = spent(first);
    assert!(!whole && second < first);
    assert_eq!(refused_with(&chain, &req, gas), Some(second));
    // It leaves no more than dust.
    assert!(spent(second).1);
    let again = SwapRequest {
        amount_in: second,
        ..req
    };
    assert!(plan(&view, &again, &ctx(gas)).is_ok());
}

/// Spec: BACKEND_API 3.7 (`details.maxAmountIn`, "0" when no market has an order)
#[test]
fn a_book_with_no_order_says_that_nothing_can_be_swapped() {
    assert_eq!(
        refused_with(&market(50), &swap(BASE, TRILLION), None),
        Some(U256::ZERO)
    );
}

/// Spec: BACKEND_API 3.7 (`details.maxAmountIn`, null when a few tries find no such amount)
#[test]
fn a_refusal_that_finds_no_amount_says_none() {
    // Bids at a millionth of the best price, in units of 1, 10 and 100,000: whichever of them the best take of an
    // amount fills, it leaves a little less than one of the coarsest, which is no dust so far from the average. Each
    // amount tried is at most a unit less than the one before, and the ninth would do.
    let mut chain = market(50);
    let far = BID - 6_000_000;
    let bids = [
        (far, 1_000_000_000),
        (far, 1_269_410_000),
        (far, 15_551_400_000_000),
        (BID - 16, 128_657_000),
    ];
    for (pos, (tick, amount)) in (1u32..).zip(bids) {
        rest(&mut chain, bob(), tick, true, u(amount), pos);
    }
    let (gas, view) = (Some((1, 100_000)), Overlay::new(&chain.state));
    let req = swap(BASE, 6_221_119_732);
    assert_eq!(refused_with(&chain, &req, gas), None);
    let ninth = swap(BASE, 6_220_657_000);
    assert!(plan(&view, &ninth, &ctx(gas)).is_ok());
}

/// Spec: BACKEND_API 3.7 ("All of it, or a refusal"); TRANSACTIONS 3 ("Flips": a place that another waiting pair's flip
/// would free is busy to a take that does not carry it)
#[test]
fn pairs_that_wait_for_each_others_places_refuse_no_swap() {
    // Bids for 10^12 from the best price down. Pair 10 waits at position 50, which pair 1's sold ask holds, and pair 11
    // at 60: no other place that they may take is free but 51 once pair 2 flips. Pair 1's own bid is a quarter lower.
    let billion = 1_000_000_000;
    for spread in [true, false] {
        let mut chain = hosting(50);
        for i in 0..5_000 {
            rest(
                &mut chain,
                bob(),
                BID - i,
                true,
                u(200_000_000),
                100_000 + i,
            );
        }
        let mut pairs = vec![
            (1, BID - 60_000, 8 * billion, 50, 1_001),
            (2, BID + 30, 1_000, 51, 1_002),
            (10, BID + 1, 6 * billion, 1_010, 50),
            (11, BID + 2, 13 * billion / 2, 1_011, 60),
        ];
        if spread {
            pairs.extend((12..76).map(|id| (id, BID + 20, 2_000, 1_000 + id, 2_000 + 20 * id)));
        }
        for (id, tick, filled, sold, waits) in pairs {
            let ask = (ASK + 2_500, u(filled), sold);
            host(&mut chain, id, 1, (tick, U256::ZERO, waits), ask);
            fill(&mut chain, sold, 1, u(filled));
        }
        for pos in (52..=57).chain(60..=67) {
            rest(&mut chain, carol(), ASK + 5_000, false, u(1_000), pos);
        }
        let max_flips = if spread { None } else { Some(1) };
        let req = SwapRequest {
            max_flips,
            ..swap(BASE, 5 * billion)
        };
        for gas in [None, Some((1, 1_000_000))] {
            let plan = plan(&Overlay::new(&chain.state), &req, &ctx(gas)).unwrap();
            // At least what the bids give alone, 25 of them.
            let resting = SwapRequest {
                max_flips: Some(0),
                ..req
            };
            let alone = super::plan(&Overlay::new(&chain.state), &resting, &ctx(gas)).unwrap();
            assert!(plan.amount_out >= alone.amount_out, "{}", plan.amount_out);
            assert!(plan.amount_out >= u(11_722_163_862), "{}", plan.amount_out);
        }
    }
}
