//! What holds of the take by price alone when more flips wait than it may carry (TRANSACTIONS 3, "Flips"), on small
//! books of any shape (`engine::fixtures::books`): an exact output is met whenever a take within the limit can meet it,
//! which every choice of flips tells, run on the view and the book they leave then taken by price with no flip more; an
//! exact input gives at least what it does with no flip; and flips added to a book cost it nothing that it gets at
//! better prices than theirs.

use proptest::prelude::*;

use super::*;
use crate::engine::fixtures::books::{Book, books, books_with_collisions};
use crate::engine::gas::GasPrice;
use crate::engine::jit::{self, JitOrder};
use crate::engine::walk::SimFill;
use crate::protocol::grid::{base_within, quote_up};

const MARKET: MarketId = MarketId(1);

/// The choices of at most `most` of `all`, the empty one first.
fn choices(all: &[JitOrder], most: u8) -> Vec<Vec<JitOrder>> {
    let chosen = |mask: u32| {
        let bits = all
            .iter()
            .enumerate()
            .filter(move |(i, _)| mask >> i & 1 == 1);
        bits.map(|(_, flip)| *flip).collect::<Vec<_>>()
    };
    let masks = (0u32..1 << all.len()).filter(|mask| mask.count_ones() <= u32::from(most));
    masks.map(chosen).collect()
}

/// `view` once `flips` ran.
fn flipped<'a>(view: &Overlay<'a>, flips: &[JitOrder]) -> Overlay<'a> {
    let mut view = view.clone();
    jit::run(&mut view, MARKET, flips).unwrap();
    view
}

/// The take of the current version by price alone, with at most `max_flips` flips.
fn by_price(view: &Overlay<'_>, fixed: Fixed, max_flips: u8) -> Result<TakeQuote, EngineError> {
    let version = view.state().book().market(MARKET).unwrap().current_version;
    let mut req = TakeRequest::new(MARKET, fixed, None);
    req.max_flips = max_flips;
    quote_by_price(view, &req, version)
}

/// What a fill of `units` gives the taker, base or its quote.
fn given(take: &TakeQuote, fill: &SimFill, units: u32) -> U256 {
    let base = u(units.into()) * U256::from(10u8).pow(u(fill.q.into()));
    if take.params.buy_base {
        base
    } else {
        quote_up(base, fill.tick).unwrap()
    }
}

/// What `take` gives at the most that its roundings leave open: a unit more of each order it fills, since a leg that a
/// flip grew rests in units of its own, a wei for each of its two sums, and what its input leaves at its best price.
fn gives_at_most(take: &TakeQuote) -> U256 {
    let fills = &take.outcome.fills;
    let units: U256 = fills.iter().map(|fill| given(take, fill, 1)).sum();
    let gives = take.amounts().1 + units + u(2);
    let ticks = fills.iter().map(|fill| fill.tick);
    let left = take.residual;
    if take.params.buy_base {
        gives + base_within(left + u(2), ticks.min().unwrap()).unwrap()
    } else {
        gives + quote_up(left, ticks.max().unwrap()).unwrap()
    }
}

/// An exact input about a share, in 1/10,000, of what a book holds.
fn input(book: &Book, buy: bool, share: u64) -> Fixed {
    let base = book.depth(buy) / 10_000 * share + share;
    if buy {
        // About the worked market's price, 2.345 quote a base.
        Fixed::QuoteIn(u(base / 1_000 * 2_345 + share))
    } else {
        Fixed::BaseIn(u(base))
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(400))]

    /// Spec: TRANSACTIONS 3 ("Flips": down the prices to the first where the resting orders and the flips carried hold
    /// the request; "Better": the take that stands beside the pick with gas counted meets it too), BACKEND_API 3.2 (an
    /// exact output is met whole or refused)
    #[test]
    fn price_alone_meets_an_exact_output_that_any_choice_of_flips_does(
        book in books(),
        (buy, gas) in (any::<bool>(), any::<bool>()),
        most in 0u8..4,
        at in any::<prop::sample::Index>(),
        // What one of the choices holds, exactly or about.
        share in prop_oneof![Just(10_000u64), 9_000u64..10_100],
    ) {
        let chain = book.chain();
        let view = Overlay::new(&chain.state);
        let pending = jit::pending(&view, MARKET, !buy, &BTreeSet::new()).unwrap();
        let flips: Vec<JitOrder> = pending.iter().map(|(flip, _)| *flip).collect();
        let choices = choices(&flips, most);
        let all = U256::from(u64::MAX);
        let all = if buy { Fixed::QuoteIn(all) } else { Fixed::BaseIn(all) };
        let Ok(whole) = by_price(&flipped(&view, at.get(&choices)), all, 0) else {
            return Ok(());
        };
        let amount = (whole.amounts().1 * u(share) / u(10_000)).max(u(1));
        let fixed = if buy { Fixed::BaseOut(amount) } else { Fixed::QuoteOut(amount) };
        let any = choices
            .iter()
            .any(|flips| by_price(&flipped(&view, flips), fixed, 0).is_ok());
        let take = by_price(&view, fixed, most);
        prop_assert_eq!(take.is_ok(), any, "{:?}", fixed);
        prop_assert!(take.map_or(0, |take| take.flips.len()) <= usize::from(most));
        // Whichever take stands, gas counted or not known.
        let mut req = TakeRequest::new(MARKET, fixed, None);
        req.version = Some(view.state().book().market(MARKET).unwrap().current_version);
        req.max_flips = most;
        req.gas = gas.then(|| GasPrice::new(u(1), u(10)).unwrap());
        prop_assert_eq!(quote(&view, &req).is_ok(), any, "{:?}", fixed);
    }

    /// Spec: TRANSACTIONS 3 ("Flips": the take by price alone gives no less for its flips, whichever of them keep each
    /// other from landing, or wait for a place that another would free)
    #[test]
    fn a_take_gives_no_less_for_its_flips(
        book in books_with_collisions(),
        buy in any::<bool>(),
        most in 1u8..8,
        share in prop_oneof![1u64..100, 100u64..11_000],
        gas in prop::option::of(0u32..6),
    ) {
        let fixed = input(&book, buy, share);
        let chain = book.chain();
        let view = Overlay::new(&chain.state);
        let Ok(plain) = by_price(&view, fixed, 0) else {
            return Ok(());
        };
        let take = by_price(&view, fixed, most);
        prop_assert!(take.is_ok(), "{take:?}");
        let gives = gives_at_most(&take.unwrap());
        prop_assert!(gives >= plain.amounts().1, "{} {}", gives, plain.amounts().1);
        // Nor is the take that stands refused, gas counted.
        let mut req = TakeRequest::new(MARKET, fixed, None);
        req.version = Some(plain.version);
        req.max_flips = most;
        req.gas = gas.map(|e| GasPrice::new(u(10u64.pow(e)), u(1_000)).unwrap());
        prop_assert!(quote(&view, &req).is_ok());
    }

    /// Spec: TRANSACTIONS 3 ("Flips": a flip past the limit takes a place only when it gives more for what the resting
    /// orders and the others leave of the request, down to the first price where they hold it)
    #[test]
    fn flips_cost_a_take_nothing_that_it_gets_at_better_prices(
        book in books(),
        buy in any::<bool>(),
        most in 1u8..4,
        share in prop_oneof![1u64..100, 100u64..11_000],
        added in any::<u8>(),
    ) {
        let fixed = input(&book, buy, share);
        let chain = book.chain();
        // Some of the pairs are added to the others.
        let (fewer, best_added) = book.without(added, !buy);
        let before = fewer.chain();
        let before = by_price(&Overlay::new(&before.state), fixed, most);
        let (Ok(before), Some(best_added)) = (before, best_added) else {
            return Ok(());
        };
        let take = by_price(&Overlay::new(&chain.state), fixed, most);
        prop_assert!(take.is_ok(), "{take:?}");
        let gives = gives_at_most(&take.unwrap());
        let better = |tick: Tick| if buy { tick.0 < best_added } else { tick.0 > best_added };
        let fills = &before.outcome.fills;
        if fills.iter().all(|fill| better(fill.tick)) {
            // Dearer than all that it fills, they cost it nothing.
            prop_assert!(gives >= before.amounts().1, "{} {}", gives, before.amounts().1);
        }
        let ahead = fills.iter().filter(|fill| better(fill.tick));
        let got: U256 = ahead.map(|fill| given(&before, fill, fill.units)).sum();
        // A sale's fee is taken off, and each quote was rounded up, by a wei at most.
        let fee = if buy { U256::ZERO } else { got * u(before.params.tag.fee_ppm.into()) / u(1_000_000) };
        let got = got.saturating_sub(fee + u(20));
        prop_assert!(gives >= got, "{} {}", gives, got);
    }
}
