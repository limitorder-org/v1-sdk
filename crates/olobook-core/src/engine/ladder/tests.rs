//! Ladders: maker prices, and slot plans held to OLO_INDEXING 3's mixed sides table (slot 7, an ask at 34,200,100 of
//! 1,000,000 and a bid at 34,190,000 of 2,000,000; tick 34,200,000 is P = 1).

use alloy_primitives::{U256, uint};
use num_bigint::{BigInt, BigUint};

use super::*;
use crate::engine::error::TakeRefusal;
use crate::engine::fixtures::*;
use crate::state::test_support::logs::*;

fn u(v: u64) -> U256 {
    U256::from(v)
}

const ASK7: Tick = Tick(34_200_100);
const BID7: Tick = Tick(34_190_000);

fn order(tick: Tick, is_bid: bool, amount: u64) -> Option<LadderOrder> {
    Some(LadderOrder {
        tick,
        is_bid,
        amount: u(amount),
    })
}

fn request(orders: [Option<LadderOrder>; 4]) -> LadderRequest {
    LadderRequest {
        market: MarketId(1),
        maker: bob(),
        slot: Slot(7),
        orders,
        flags: 0,
    }
}

/// Spec: OLO_INDEXING 6 ("Maker prices: snap to the market's spacing, bids down and asks up (t - t % spacing, plus
/// spacing for an ask off it), and clamp up to 3,600,000 (and down to 66,599,999 - 66,599,999 % spacing)")
#[test]
fn maker_ticks_snap_and_clamp() {
    assert_eq!(maker_tick(Tick(34_200_123), 100, true), Tick(34_200_100));
    assert_eq!(maker_tick(Tick(34_200_123), 100, false), Tick(34_200_200));
    assert_eq!(maker_tick(Tick(34_200_100), 100, false), Tick(34_200_100));
    assert_eq!(maker_tick(Tick(1_000), 10, true), Tick(3_600_000));
    assert_eq!(maker_tick(Tick(66_599_999), 1_000, false), Tick(66_599_000));
}

/// `num / 10^places` quote wei per base wei.
fn per_wei(num: u64, places: u32) -> Rational {
    Rational::new(BigInt::from(num), BigUint::from(10u8).pow(places)).unwrap()
}

/// Both sides' limit ticks of a price at a spacing: (bid, ask).
fn both(price: &Rational, spacing: u32) -> (Option<Tick>, Option<Tick>) {
    (
        limit_tick(price, spacing, true),
        limit_tick(price, spacing, false),
    )
}

/// Spec: BACKEND_API 1.2 (`price` is whole quote per whole base, `P(tick) × 10^(decimals(base) − decimals(quote))`; a
/// buy's limit rounds down to a maker tick, a sell's up); OI 1.2 ("Display price": $2,500 on ETH/USDC, 18 and 6
/// decimals, is P = 2.5e-9 at tick 26,250,000)
#[test]
fn a_limit_price_on_a_maker_tick_is_that_tick_for_either_side() {
    // "2500" × 10^(6 − 18) = 25 / 10^10.
    let price = per_wei(25, 10);
    assert_eq!(
        both(&price, 1),
        (Some(Tick(26_250_000)), Some(Tick(26_250_000)))
    );
    assert_eq!(
        both(&price, 1_000),
        (Some(Tick(26_250_000)), Some(Tick(26_250_000)))
    );
}

/// Spec: BACKEND_API 1.2 (a buy's limit rounds down to a maker tick, a sell's up); OI 1.1 (spacing 1,000: three
/// significant figures); OI notation (t = 29 × 900,000 + j is (100,000 + j) × 10^-14)
#[test]
fn a_limit_price_off_the_grid_rounds_down_for_a_buy_and_up_for_a_sell() {
    // "2503.4": 2.5034e-9 = 250,340 × 10^-14, tick 26,250,340: on the grid of spacing 1, between 26,250,000 ($2,500)
    // and 26,251,000 ($2,510) on spacing 1,000.
    let price = per_wei(25_034, 13);
    assert_eq!(
        both(&price, 1),
        (Some(Tick(26_250_340)), Some(Tick(26_250_340)))
    );
    assert_eq!(
        both(&price, 1_000),
        (Some(Tick(26_250_000)), Some(Tick(26_251_000)))
    );
    // "2503.45678": 250,345.678 × 10^-14, between ticks 26,250,345 and 26,250,346; on spacing 10, 26,250,340 and
    // 26,250,350.
    let price = per_wei(250_345_678, 17);
    assert_eq!(
        both(&price, 1),
        (Some(Tick(26_250_345)), Some(Tick(26_250_346)))
    );
    assert_eq!(
        both(&price, 10),
        (Some(Tick(26_250_340)), Some(Tick(26_250_350)))
    );
    // 9.9995e-9 = 999,950 × 10^-14, tick 26,999,950: up on spacing 1,000 is decade 30's first step, 27,000,000 (1e-8).
    let price = per_wei(99_995, 13);
    assert_eq!(
        both(&price, 1_000),
        (Some(Tick(26_999_000)), Some(Tick(27_000_000)))
    );
}

/// Spec: BACKEND_API 1.2 (a buy's limit rounds down, a sell's up); ALGORITHMS 1.1 (prices are exact rationals); OI
/// notation
#[test]
fn a_limit_price_that_is_no_decimal_rounds_exactly() {
    // 1 / (3 × 10^8) = 333,333.33… × 10^-14: ticks 29 × 900,000 + 233,333 and + 233,334.
    let third = Rational::new(BigInt::from(1u8), BigUint::from(300_000_000u32)).unwrap();
    assert_eq!(
        both(&third, 1),
        (Some(Tick(26_333_333)), Some(Tick(26_333_334)))
    );
    // 2.5e9 = 250,000 × 10^4: d = 47, tick 47 × 900,000 + 150,000.
    let whole = Rational::integer(BigInt::from(2_500_000_000u64));
    assert_eq!(
        both(&whole, 1),
        (Some(Tick(42_450_000)), Some(Tick(42_450_000)))
    );
}

/// Spec: BACKEND_API 3.4 (`suggestedBounds`: the `limitTick` that `slippageBps` gives from the average price), 1.2 (a
/// buy's rounds down, a sell's up); ALGORITHMS 2 (a take's average price, quote / base)
#[test]
fn a_quotes_slippage_gives_a_limit_tick_either_side_of_its_average() {
    // 2,503,000,000 quote wei for 10^18 base wei: 2.503e-9; 50 bps either way.
    let average =
        Rational::new(BigInt::from(2_503_000_000u64), BigUint::from(10u8).pow(18)).unwrap();
    let up = average.mul(&per_wei(10_050, 4)).unwrap();
    let down = average.mul(&per_wei(9_950, 4)).unwrap();
    // 2.515515e-9 = 251,551.5 × 10^-14, down to 251,551; 2.490485e-9 = 249,048.5 × 10^-14, up to 249,049.
    assert_eq!(limit_tick(&up, 1, true), Some(Tick(26_251_551)));
    assert_eq!(limit_tick(&down, 1, false), Some(Tick(26_249_049)));
}

/// Spec: OLO_INDEXING 6 ("Maker prices: snap ..., and clamp up to 3,600,000 (and down to 66,599,999 - 66,599,999 %
/// spacing)"); 1.2 (P(3,600,000) = 100,000 × 10^-39; P(66,599,999) = 999,999 × 10^30); BACKEND_API 1.2 (the tick not
/// better for the user: a clamp to the user's worse side of the price names none, one to the better side stays)
#[test]
fn a_limit_price_past_the_maker_ticks_clamps_only_to_the_users_side() {
    // Below the lowest maker price: no bid at or below it; an ask rests at the lowest maker tick, above it.
    let tiny = per_wei(1, 40);
    assert_eq!(both(&tiny, 1), (None, Some(MIN_MAKER_TICK)));
    // P(3,599,999) = 999,999 × 10^-40, just below the lowest maker price; P(3,600,000) = 10^-34 is its own tick.
    let below = per_wei(999_999, 40);
    assert_eq!(both(&below, 1), (None, Some(MIN_MAKER_TICK)));
    assert_eq!(
        both(&per_wei(1, 34), 1),
        (Some(MIN_MAKER_TICK), Some(MIN_MAKER_TICK))
    );
    // Above the highest maker price: a bid rests at the highest maker tick, below it; no ask at or above it.
    let huge = Rational::integer(BigInt::from(BigUint::from(10u8).pow(40)));
    assert_eq!(both(&huge, 1), (Some(MAX_TICK), None));
    assert_eq!(both(&huge, 1_000), (Some(Tick(66_599_000)), None));
    // On spacing 1,000 the highest maker tick is 66,599,000, P 999,000 × 10^30: its own price both ways, and P(66,599,001)
    // = 999,001 × 10^30 above it, where only a bid has a tick.
    let top =
        Rational::integer(BigInt::from(999_000u32) * BigInt::from(BigUint::from(10u8).pow(30)));
    assert_eq!(
        both(&top, 1_000),
        (Some(Tick(66_599_000)), Some(Tick(66_599_000)))
    );
    let past =
        Rational::integer(BigInt::from(999_001u32) * BigInt::from(BigUint::from(10u8).pow(30)));
    assert_eq!(both(&past, 1_000), (Some(Tick(66_599_000)), None));
}

/// Spec: BACKEND_API 1.2 (a price names a tick; none is at or below a price of 0)
#[test]
fn a_limit_price_that_is_not_positive_names_no_tick() {
    assert_eq!(both(&Rational::integer(0), 1), (None, None));
    assert_eq!(both(&Rational::integer(-1), 1), (None, None));
}

proptest::proptest! {
    /// Spec: BACKEND_API 1.2 (a buy's limit rounds down to a maker tick, a sell's up: the bid's tick is the highest
    /// maker tick at or below the price, the ask's the lowest at or above it); OI 1.2 ("Maker ticks")
    #[test]
    fn a_limit_tick_is_the_nearest_maker_tick_on_the_users_side(
        num in 1u64..u64::MAX, den in 1u64..u64::MAX, shift in -60i32..40, spacing_exp in 0u32..4,
    ) {
        let spacing = 10u32.pow(spacing_exp);
        // num / den × 10^shift: from about 10^-79 to 10^59, past both ends of the maker ticks.
        let ratio = Rational::new(BigInt::from(num), BigUint::from(den)).unwrap();
        let ten = Rational::integer(BigInt::from(BigUint::from(10u8).pow(shift.unsigned_abs())));
        let price = if shift >= 0 { ratio.mul(&ten) } else { ratio.div(&ten) }.unwrap();
        let p = |t: Tick| crate::derived::prices::tick_price(t).unwrap();
        let top = Tick(MAX_TICK.0 - MAX_TICK.0 % spacing);
        let bid = limit_tick(&price, spacing, true);
        let ask = limit_tick(&price, spacing, false);
        for t in [bid, ask].into_iter().flatten() {
            proptest::prop_assert!(crate::protocol::grid::is_maker_tick(t, spacing));
        }
        // A bid: none below the lowest maker price; else the highest maker tick at or below the price.
        if p(MIN_MAKER_TICK) <= price {
            let bid = bid.unwrap();
            proptest::prop_assert!(p(bid) <= price);
            if bid < top {
                proptest::prop_assert!(p(Tick(bid.0 + spacing)) > price);
            }
        } else {
            proptest::prop_assert_eq!(bid, None);
        }
        // An ask: none above the highest maker price; else the lowest maker tick at or above the price.
        if price <= p(top) {
            let ask = ask.unwrap();
            proptest::prop_assert!(p(ask) >= price);
            if ask > MIN_MAKER_TICK {
                proptest::prop_assert!(p(Tick(ask.0 - spacing)) < price);
            }
        } else {
            proptest::prop_assert_eq!(ask, None);
        }
    }
}

/// Spec: OLO_INDEXING 3 (mixed sides, worked: "post both" p 0x020000000000000826cac209da2400000070, amountWords[0]
/// 0x1e848000000000000000000000000f4240); 6 ("batchOf ... with liveMask 0 means post"; escrow an ask's stored base, a
/// bid's quoteUp(stored, t)); TRANSACTIONS 2 (a ladder's maxIn: the sum of the new escrows)
#[test]
fn an_empty_slot_is_a_post() {
    let chain = market(50);
    let view = Overlay::new(&chain.state);
    let p = plan(
        &view,
        &request([
            order(ASK7, false, 1_000_000),
            order(BID7, true, 2_000_000),
            None,
            None,
        ]),
    )
    .unwrap();
    assert_eq!(p.calls.len(), 1);
    assert_eq!(
        p.calls[0].params.encode().unwrap(),
        uint!(0x020000000000000826cac209da2400000070_U256)
    );
    assert_eq!(
        p.calls[0].amounts,
        [u(1_000_000), u(2_000_000), U256::ZERO, U256::ZERO]
    );
    // The ask escrows 1,000,000 base; the bid quoteUp(2,000,000, P 0.99) = 1,980,000 quote.
    assert_eq!(
        (p.escrow_base, p.escrow_quote),
        (u(1_000_000), u(1_980_000))
    );
}

/// Spec: OLO_INDEXING 3 (mixed sides, worked: "modify order 1 to 3,000,000, s_1 = 1" p
/// 0x020000000000000826cac000000020000072 before the tag); 6 ("otherwise modify (the levels that changed) ... cancel
/// ... in place"); every kind but a post sends the slot's version's tag
#[test]
fn a_changed_level_is_a_modify_and_a_dropped_one_a_cancel() {
    let mut chain = market(50);
    post(
        &mut chain,
        bob(),
        7,
        [
            Some((ASK7.0, false, u(1_000_000))),
            Some((BID7.0, true, u(2_000_000))),
            None,
            None,
        ],
    );
    let view = Overlay::new(&chain.state);
    let tag = Tag {
        maker_bps: 5_000,
        fee_ppm: 50,
        version: VersionNo(1),
    };
    let modify = plan(
        &view,
        &request([
            order(ASK7, false, 1_000_000),
            order(BID7, true, 3_000_000),
            None,
            None,
        ]),
    )
    .unwrap();
    let word = uint!(0x020000000000000826cac000000020000072_U256) | tag.carried().unwrap();
    assert_eq!(modify.calls[0].params.encode().unwrap(), word);
    assert_eq!(
        modify.calls[0].amounts,
        [U256::ZERO, u(3_000_000), U256::ZERO, U256::ZERO]
    );
    // The modified bid's whole new escrow: quoteUp(3,000,000, P 0.99) = 2,970,000.
    assert_eq!(
        (modify.escrow_base, modify.escrow_quote),
        (U256::ZERO, u(2_970_000))
    );
    let cancel = plan(
        &view,
        &request([order(ASK7, false, 1_000_000), None, None, None]),
    )
    .unwrap();
    assert_eq!(
        (cancel.calls[0].params.kind, cancel.calls[0].params.mask),
        (BatchKind::Cancel, 0b10)
    );
    let same = plan(
        &view,
        &request([
            order(ASK7, false, 1_000_000),
            order(BID7, true, 2_000_000),
            None,
            None,
        ]),
    )
    .unwrap();
    assert!(same.calls.is_empty());
    let empty = plan(&view, &request([None; 4])).unwrap();
    assert_eq!(empty.calls[0].params.mask, 0b11);
}

/// Spec: TRANSACTIONS 3 ("Ladders": a change of side is a modify, which settles a sub-order on its old side and rests
/// it on its new one, core OloBookBatches; most levels new is a modify of those levels; drops with changes two calls,
/// the cancel first; never a replace, which costs every live sub-order its place in its queue); OLO_INDEXING 3 (a
/// modify rests each order its mask names on that order's side)
#[test]
fn a_new_side_or_most_levels_new_is_a_modify_and_drops_with_changes_two_calls() {
    let mut chain = market(50);
    post(
        &mut chain,
        bob(),
        7,
        [
            Some((ASK7.0, false, u(1_000_000))),
            Some((BID7.0, true, u(2_000_000))),
            None,
            None,
        ],
    );
    let view = Overlay::new(&chain.state);
    let kinds = |p: &SlotPlan| -> Vec<(BatchKind, u8)> {
        p.calls
            .iter()
            .map(|c| (c.params.kind, c.params.mask))
            .collect()
    };
    let flip = plan(
        &view,
        &request([
            order(ASK7, false, 1_000_000),
            order(BID7, false, 2_000_000),
            None,
            None,
        ]),
    )
    .unwrap();
    assert_eq!(kinds(&flip), vec![(BatchKind::Modify, 0b10)]);
    let most = plan(
        &view,
        &request([
            order(ASK7, false, 9_000_000),
            order(BID7, true, 8_000_000),
            None,
            None,
        ]),
    )
    .unwrap();
    assert_eq!(kinds(&most), vec![(BatchKind::Modify, 0b11)]);
    let mixed = plan(
        &view,
        &request([order(ASK7, false, 9_000_000), None, None, None]),
    )
    .unwrap();
    assert_eq!(
        kinds(&mixed),
        vec![(BatchKind::Cancel, 0b10), (BatchKind::Modify, 0b01)]
    );
}

/// Spec: OLO_INDEXING 6 ("A slot resting in an older version can only be cancelled or claimed there (its tag); its
/// levels move by a cancel there and a post in the current version")
#[test]
fn a_slot_of_an_older_version_moves_by_a_cancel_and_a_post() {
    let mut chain = market(50);
    post(
        &mut chain,
        bob(),
        7,
        [Some((ASK7.0, false, u(1_000_000))), None, None, None],
    );
    let v2 = crate::state::test_support::logs::Config {
        version: 2,
        ..crate::derived::fixtures::market_config(1, 1, 2, 100)
    };
    chain.ok(&[vec![market_config_set(1, 2, v2.word())]]);
    let view = Overlay::new(&chain.state);
    let p = plan(
        &view,
        &request([order(ASK7, false, 1_000_000), None, None, None]),
    )
    .unwrap();
    assert_eq!(p.calls.len(), 2);
    assert_eq!(
        (
            p.calls[0].version,
            p.calls[0].params.kind,
            p.calls[0].params.mask
        ),
        ((MarketId(1), VersionNo(1)), BatchKind::Cancel, 1)
    );
    assert_eq!(p.calls[0].params.tag.version, VersionNo(1));
    assert_eq!(
        (p.calls[1].version, p.calls[1].params.kind),
        ((MarketId(1), VersionNo(2)), BatchKind::Post)
    );
}

/// Spec: TRANSACTIONS 3 ("Ladders": indices dropped and none changed, a cancel of exactly the dropped ones, the others
/// left as they are); OLO_INDEXING 1.2 (minQuote holds an order a call rests: a kept sub-order is rested by none) and 3
/// (a buy's quote, the exact sum rounded up, here 9,500,000 × 1 exactly, and its fee ceil(9,500,000 × 50 / 10^6) = 475)
#[test]
fn a_kept_sub_order_below_min_quote_does_not_refuse_a_cancel_of_its_neighbour() {
    let one = Tick(34_200_000);
    let mut chain = crate::derived::fixtures::listed_as(Config {
        min_quote: 1_000_000,
        ..crate::derived::fixtures::market_config(1, 1, 2, 50)
    });
    post(
        &mut chain,
        bob(),
        7,
        [
            Some((one.0, false, u(10_000_000))),
            Some((one.0 + 1, false, u(10_000_000))),
            None,
            None,
        ],
    );
    let bought = TakeEv {
        key: market_key(1, 1),
        taker: alice(),
        buy: true,
        count: 1,
        base: 9_500_000,
        quote: 9_500_000,
        fee: 475,
        fills: batch_fills(bob(), 7, &[(0, 0, 9_500_000)]),
    };
    chain.ok(&[vec![bought.ev()]]);
    // 500,000 base left at P 1: worth 500,000 quote, below minQuote.
    let p = plan(
        &Overlay::new(&chain.state),
        &request([order(one, false, 500_000), None, None, None]),
    )
    .unwrap();
    let kinds: Vec<(BatchKind, u8)> = p
        .calls
        .iter()
        .map(|c| (c.params.kind, c.params.mask))
        .collect();
    assert_eq!(kinds, vec![(BatchKind::Cancel, 0b10)]);
    assert_eq!((p.escrow_base, p.escrow_quote), (U256::ZERO, U256::ZERO));
}

/// Spec: TRANSACTIONS 3 ("What an amend or a ladder rests": the tick of each order a ladder rests a maker tick of the
/// market, its amount worth minQuote there; "Ladders": a modify names exactly the changed indices); OLO_INDEXING 1.2
/// (the maker ticks are 3,600,000 .. 66,599,999 on the spacing; minQuote holds the stored amount), 3 (manageBatchSubs:
/// the rested orders are all checked; a buy's quote and fee as above)
#[test]
fn a_ladder_rests_only_what_the_book_would() {
    let one = Tick(34_200_000);
    let mut chain = crate::derived::fixtures::listed_as(Config {
        spacing: 10,
        min_quote: 1_000_000,
        ..crate::derived::fixtures::market_config(1, 1, 2, 50)
    });
    let planned = |chain: &Chain, orders| plan(&Overlay::new(&chain.state), &request(orders));
    let tick = |t: u32| order(Tick(t), false, 10_000_000);
    let off: Result<SlotPlan, _> = Err(EngineError::Refused(TakeRefusal::TickOutOfRange));
    let below = Err(EngineError::BelowMinQuote);
    let none_rests = [one.0 + 1, 3_599_990, 66_599_999, 66_600_000];
    // A post rests its every order; 999,999 at P = 1 is worth less than minQuote, 1,000,000 is worth it.
    for index in 0..4 {
        let with = |changed| {
            let mut orders = [tick(one.0); 4];
            orders[index] = changed;
            planned(&chain, orders)
        };
        for t in none_rests {
            assert_eq!(with(tick(t)), off, "{index} {t}");
        }
        assert_eq!(with(order(one, false, 999_999)), below, "{index}");
        assert!(with(order(one, false, 1_000_000)).is_ok(), "{index}");
        assert!(with(tick(66_599_990)).is_ok(), "{index}");
    }
    let resting = Some((one.0, false, u(10_000_000)));
    post(&mut chain, bob(), 7, [resting, resting, None, None]);
    let bought = TakeEv {
        key: market_key(1, 1),
        taker: alice(),
        buy: true,
        count: 1,
        base: 9_500_000,
        quote: 9_500_000,
        fee: 475,
        fills: batch_fills(bob(), 7, &[(0, 0, 9_500_000)]),
    };
    chain.ok(&[vec![bought.ev()]]);
    // A modify rests the changed orders alone: the one kept beside them, 500,000 at P = 1, is worth less than minQuote.
    let beside = |changed| planned(&chain, [order(one, false, 500_000), changed, None, None]);
    for t in none_rests {
        assert_eq!(beside(tick(t)), off, "{t}");
    }
    assert_eq!(beside(order(one, false, 999_999)), below);
    let moved = beside(order(one, false, 1_000_000)).unwrap();
    let call = &moved.calls[0].params;
    assert_eq!(
        (moved.calls.len(), call.kind, call.mask),
        (1, BatchKind::Modify, 0b10)
    );
}
