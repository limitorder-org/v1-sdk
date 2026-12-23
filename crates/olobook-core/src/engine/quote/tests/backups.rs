//! How far a take's backups reach (TRANSACTIONS 3, "Picking orders"; OLO_INDEXING 6, "Backups"), on small books of any
//! shape (`engine::fixtures::books`): one fills on the view only when it is at most 100 bps worse than the average of
//! the orders picked, as an order that takes up dust, so that the backups move a take's worst fill no further.

use num_bigint::BigUint;
use proptest::prelude::*;

use super::*;
use crate::derived::fixtures::carol;
use crate::engine::fixtures::books::books;
use crate::engine::gas::GasPrice;
use crate::engine::num::price_num;

const MARKET: MarketId = MarketId(1);
/// P 2.34, and a tick 95 bps worse for a buy.
const ROUND: u32 = 34_334_000;
const NEAR_ASK: u32 = 34_336_221;
/// P 2.2698: 300 bps under P 2.34.
const FAR_BID: u32 = 34_326_980;

/// A take's worst fill.
fn worst(take: &TakeQuote) -> Tick {
    let ticks = take.outcome.fills.iter().map(|fill| fill.tick);
    let worst = if take.params.buy_base {
        ticks.max()
    } else {
        ticks.min()
    };
    worst.unwrap()
}

/// Whether `tick` is at most 100 bps worse than the average of what `take` fills.
fn near(take: &TakeQuote, tick: Tick) -> bool {
    let (mut quote, mut base) = (BigUint::default(), BigUint::default());
    for fill in &take.outcome.fills {
        let amount = BigUint::from(fill.units) * BigUint::from(10u8).pow(u32::from(fill.q));
        quote += &amount * price_num(fill.tick).unwrap();
        base += amount;
    }
    let price = price_num(tick).unwrap() * base * 10_000u32;
    if take.params.buy_base {
        price <= quote * 10_100u32
    } else {
        price >= quote * 9_900u32
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(400))]

    /// Spec: TRANSACTIONS 3 ("Picking orders": dust is taken up only by an order at most 100 bps worse than the
    /// average); OLO_INDEXING 6 ("Backups", in case the front ones move; "Quote mode", the raise of an exact quote
    /// output); BACKEND_API 3.4 (`limitTick`, never tighter than the worst fill)
    #[test]
    fn backups_move_a_takes_worst_fill_no_further_than_dust_goes(
        book in books(), buy in any::<bool>(), out in any::<bool>(), share in 1u64..12_000, odd in 0u64..10_000,
        gas in prop_oneof![Just(None), Just(Some(1u64)), Just(Some(1_000_000))],
    ) {
        let chain = book.chain();
        let view = Overlay::new(&chain.state);
        let base = book.depth(buy) / 10_000 * share + odd;
        // About the worked market's price, 2.345 quote a base.
        let quote = u(base / 1_000 * 2_345 + odd);
        let fixed = match (buy, out) {
            (true, true) => Fixed::BaseOut(u(base)),
            (true, false) => Fixed::QuoteIn(quote),
            (false, true) => Fixed::QuoteOut(quote),
            (false, false) => Fixed::BaseIn(u(base)),
        };
        let mut req = TakeRequest::new(MARKET, fixed, None);
        req.max_flips = 64;
        req.gas = gas.and_then(|den| GasPrice::new(u(1), u(den)));
        req.absorbers = None;
        req.backups.counts_partial = false;
        let mut bare = req.clone();
        bare.backups.max_orders = 0;
        let version = view.state().book().market(MARKET).unwrap().current_version;
        let pairs = [
            (quote_version(&view, &req, version), quote_version(&view, &bare, version)),
            (quote_by_price(&view, &req, version), quote_by_price(&view, &bare, version)),
        ];
        for pair in pairs {
            // Without backups a take can be refused where its backups fill what it leaves, or stand where they
            // would take its dust.
            let (Ok(with), Ok(picked)) = pair else {
                continue;
            };
            let (reached, picked_worst) = (worst(&with), worst(&picked));
            let further = if buy { reached > picked_worst } else { reached < picked_worst };
            prop_assert!(!further || near(&picked, reached), "{fixed:?}: {:?}", with.outcome.fills);
        }
    }
}

/// Spec: OLO_INDEXING 6 ("Backups"; the list's own walk: a backup fills what is left); TRANSACTIONS 3 ("Picking
/// orders": dust is taken up by an order at most 100 bps worse than the average)
#[test]
fn by_price_alone_a_near_backup_takes_up_dust() {
    // Bob's ask of 6e12 is in units of 10,000; the budget fills 5e12 of it and leaves about 5,000 base, where the take
    // ends. Carol's ask of 2,000, 95 bps dearer, in units of 1, is a backup: it takes up all it holds, and what is left
    // is dust still. Absorbers are not asked for.
    let mut chain = market(50);
    rest(&mut chain, bob(), ROUND, false, u(6_000_000_000_000), 1);
    rest(&mut chain, carol(), NEAR_ASK, false, u(2_000), 2);
    let quote = u(5_000_000_005_000) * u(234) / u(100);
    let mut req = TakeRequest::new(MARKET, Fixed::QuoteIn(quote + quote / u(20_000)), None);
    req.absorbers = None;
    req.backups.counts_partial = false;
    let q = quote_by_price(&Overlay::new(&chain.state), &req, VersionNo(1)).unwrap();
    let ticks: Vec<Tick> = q.outcome.fills.iter().map(|fill| fill.tick).collect();
    assert_eq!(ticks, [Tick(ROUND), Tick(NEAR_ASK)]);
    assert!(q.complete && q.outcome.base == u(5_000_000_002_000));
}

/// Spec: OLO_INDEXING 6 ("Quote mode": an exact quote output's budget is A_w raised to X plus s_min, the smallest stop
/// bound of the listed orders the walk leaves units of, when the raise costs little); OLO_INDEXING 3 (a sell's stop
/// bound, `ceil(c × (1 − f)) + 1`)
#[test]
fn the_raise_sells_more_of_an_order_the_take_fills_wherever_it_lies() {
    // Without a fee: Bob's bid of 400,000,000 in units of 1 at P 2.34 gives 936,000,000; Carol's, 300 bps lower, gives
    // 2,269.8 a unit of 1,000, and 441 of them 1,000,981.8. A' is 937,000,982, A_w 937,003,251, a wei short of the next
    // unit; the raise to X plus Carol's stop bound, 2,271, sells it, for 2,270 more where a tick better on the fills
    // would add 4,004.
    let mut chain = market(0);
    rest(&mut chain, bob(), ROUND, true, u(400_000_000), 1);
    rest(&mut chain, carol(), FAR_BID, true, u(200_000_000_000), 2);
    let x = 937_000_981u64;
    let mut req = TakeRequest::new(MARKET, Fixed::QuoteOut(u(x)), None);
    req.absorbers = None;
    let view = Overlay::new(&chain.state);
    for q in [
        quote(&view, &req).unwrap(),
        quote_by_price(&view, &req, VersionNo(1)).unwrap(),
    ] {
        assert_eq!(q.params.amount, u(x + 2_271));
        assert_eq!(q.outcome.fills.len(), 2);
    }
}
