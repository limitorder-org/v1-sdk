//! Which take is the better (TRANSACTIONS 3, "Better"): the one that fills more of the request, dust aside, unless it
//! gives no more than the other; then the one that gives more for what it pays, gas counted, then fewer flips, the
//! lower market, the higher version. On takes of made-up amounts, two at a time against those words and many at a time
//! in any order.

use proptest::prelude::*;
use std::cmp::Ordering;

use super::*;
use crate::engine::gas::GasPrice;
use crate::engine::jit::JitOrder;
use crate::protocol::params::Tag;

/// What ranks a take: its request, what it pays and gives, whether it meets the request, its gas and its flips, its
/// market and its version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Made {
    fixed: Fixed,
    pays: u64,
    gives: u64,
    complete: bool,
    gas: u64,
    flips: usize,
    market: u32,
    version: u16,
}

impl Made {
    fn take(&self) -> TakeQuote {
        let (base, quote_amount) = if self.fixed.buy() {
            (u(self.gives), u(self.pays))
        } else {
            (u(self.pays), u(self.gives))
        };
        let flip = JitOrder {
            clone: clone(),
            strategy: crate::derived::fixtures::strategy(),
            pair_id: 1,
            version_tag: 0,
            is_bid: false,
            tick: Tick(ASK),
            quantity: u(1),
            leg: (MarketId(1), VersionNo(1), crate::protocol::Pos(1)),
        };
        TakeQuote {
            version: VersionNo(self.version),
            k: U256::ZERO,
            params: TakeParams {
                buy_base: self.fixed.buy(),
                amount: U256::ZERO,
                mode: if self.fixed.quote_mode() {
                    mode::QUOTE
                } else {
                    0
                },
                max_left: U256::ZERO,
                router: 0,
                tag: Tag::default(),
            },
            list: TakeList {
                segments: Vec::new(),
            },
            outcome: TakeOutcome {
                base,
                quote_amount,
                ..TakeOutcome::default()
            },
            residual: U256::ZERO,
            complete: self.complete,
            flips: vec![flip; self.flips],
            gas: self.gas,
        }
    }

    /// What it fills of the amount its request fixes.
    fn fills(&self) -> u64 {
        if self.fixed.exact_out() {
            self.gives
        } else {
            self.pays
        }
    }

    /// Whether it is better than `other`, word for word, a unit of gas at `gas` quote wei.
    fn is_better(&self, other: &Self, gas: u64) -> bool {
        let more = |a: &Self, b: &Self| match (a.complete, b.complete) {
            (true, true) => false,
            (true, false) => true,
            (false, true) => false,
            (false, false) => a.fills() > b.fills(),
        };
        if more(self, other) && self.gives > other.gives {
            return true;
        }
        if more(other, self) && other.gives > self.gives {
            return false;
        }
        // What it gives for what it pays, as gives / pays, the gas in the market's quote.
        let net = |a: &Self| {
            let (gives, pays, gas) = (
                i128::from(a.gives),
                i128::from(a.pays),
                i128::from(a.gas * gas),
            );
            if self.fixed.buy() {
                (gives, pays + gas)
            } else {
                (gives - gas, pays)
            }
        };
        let ((a, b), (c, d)) = (net(self), net(other));
        let rate = (a * d).cmp(&(c * b));
        let then = rate
            .then(other.flips.cmp(&self.flips))
            .then(other.market.cmp(&self.market))
            .then(self.version.cmp(&other.version))
            // Past the words: no order they come in decides.
            .then(self.gives.cmp(&other.gives))
            .then(other.pays.cmp(&self.pays));
        then == Ordering::Greater
    }

    /// Whether it fills less of the request than `other`, dust aside.
    fn is_less_full(&self, other: &Self) -> bool {
        !self.complete && (other.complete || self.fills() < other.fills())
    }
}

/// The best of more than two, word for word: a take that a less full one is better than is out, and of the others the
/// fullest stand, the best of them.
fn best_in_words(takes: &[Made], gas: u64) -> Option<Made> {
    let is_out = |m: &Made| {
        takes
            .iter()
            .any(|o| o.is_less_full(m) && o.is_better(m, gas))
    };
    let stand: Vec<&Made> = takes.iter().filter(|m| !is_out(m)).collect();
    let beats = |m: &Made, o: &Made| m == o || o.is_less_full(m) || m.is_better(o, gas);
    let best = stand
        .iter()
        .find(|m| stand.iter().all(|o| !m.is_less_full(o) && beats(m, o)));
    best.map(|best| **best)
}

/// The first `most` of `takes`.
fn first_few(takes: &[Made], most: usize, gas: u64) -> Vec<Made> {
    let price = GasPrice::new(u(gas), u(1));
    let made: Vec<(Made, TakeQuote)> = takes.iter().map(|m| (*m, m.take())).collect();
    let firsts = firsts(made, most, |(m, take)| (take, MarketId(m.market), price)).unwrap();
    firsts.into_iter().map(|(m, _)| m).collect()
}

fn chosen(takes: &[Made], gas: u64) -> Made {
    let price = GasPrice::new(u(gas), u(1));
    let made: Vec<(Made, TakeQuote)> = takes.iter().map(|m| (*m, m.take())).collect();
    let best = best(made, |(m, take)| (take, MarketId(m.market), price));
    best.unwrap().unwrap().0
}

/// A sale of a million that pays `pays` of it for `gives`, filled whole when `complete`.
fn sale(pays: u64, gives: u64, complete: bool) -> Made {
    Made {
        fixed: Fixed::BaseIn(u(1_000_000)),
        pays,
        gives,
        complete,
        gas: 0,
        flips: 0,
        market: 1,
        version: 1,
    }
}

/// Spec: TRANSACTIONS 3 ("Better": the take that fills more of the request, dust aside, unless it gives no more than
/// the other; then the one that gives more for what it pays)
#[test]
fn filling_more_wins_for_giving_more_alone() {
    let short = sale(990_000, 2_321_100, false);
    // It gives a wei more for the last 10,000, at any price; as much, or less.
    for (gives, wins) in [(2_321_101, true), (2_321_100, false), (19_999, false)] {
        let whole = sale(1_000_000, gives, true);
        let best = if wins { whole } else { short };
        assert_eq!(chosen(&[whole, short], 0), best);
        assert_eq!(chosen(&[short, whole], 0), best);
    }
    // Of two that both run short, by what they fill of the amount.
    let shorter = sale(980_000, 2_321_099, false);
    assert_eq!(chosen(&[shorter, short], 0), short);
    // A buy gives base: the budget's unspent part counts as little.
    let budget = |pays, gives, complete| Made {
        fixed: Fixed::QuoteIn(u(1_000_000)),
        ..sale(pays, gives, complete)
    };
    let (short, whole) = (
        budget(990_000, 420_000, false),
        budget(1_000_000, 420_000, true),
    );
    assert_eq!(chosen(&[whole, short], 0), short);
}

/// Spec: TRANSACTIONS 3 ("Better"), for an exact output, whose fill is what it gives: the one that fills more always
/// gives more, whatever it pays
#[test]
fn an_exact_output_is_the_fuller_take_whatever_it_pays() {
    for fixed in [Fixed::BaseOut(u(1_000_000)), Fixed::QuoteOut(u(1_000_000))] {
        let of = |pays, gives, complete| Made {
            fixed,
            ..sale(pays, gives, complete)
        };
        let short = of(990_000, 999_999, false);
        let dear = of(5_000_000_000, 1_000_000, true);
        assert_eq!(chosen(&[short, dear], 0), dear);
        // Of two that meet it, the one that pays less: the rounding of a last unit counts for nothing.
        let less = of(2_345_000, 1_000_000, true);
        let rounded = of(2_346_000, 1_000_400, true);
        assert_eq!(chosen(&[dear, less], 0), less);
        assert_eq!(chosen(&[less, rounded], 0), less);
    }
}

/// Spec: TRANSACTIONS 3 ("Better": the best stands in whatever order they come): takes that its words leave alike, by
/// what they give before gas, then by what they pay
#[test]
fn takes_alike_in_all_else_are_told_apart_by_their_amounts() {
    // Two wei for each: a thousand, or two thousand.
    let (less, more) = (sale(1_000, 2_000, true), sale(2_000, 4_000, true));
    assert_eq!(chosen(&[less, more], 0), more);
    assert_eq!(chosen(&[more, less], 0), more);
    // Two thousand for a thousand, or, with a thousand of gas, for five hundred.
    let dear = Made {
        gas: 1_000,
        ..sale(500, 2_000, true)
    };
    assert_eq!(chosen(&[less, dear], 1), dear);
    assert_eq!(chosen(&[dear, less], 1), dear);
    // As much for as much, and what the one leaves alone is dust: the one that meets the request.
    let short = sale(1_000, 2_000, false);
    assert_eq!(chosen(&[less, short], 0), less);
    assert_eq!(chosen(&[short, less], 0), less);
}

/// Spec: TRANSACTIONS 3 ("Better": among more than two, one that a less full take is better than is out, and the best
/// of the fullest others stands): a pairwise rule alone would go round here
#[test]
fn three_takes_that_each_beat_the_next_have_one_answer() {
    // The first two fill the sale: the second gives 100 more, for 200 of gas. The third runs short, gives as much as
    // the first for less, and less than the second.
    let first = sale(1_000_000, 2_340_000, true);
    let second = Made {
        gas: 200,
        ..sale(1_000_000, 2_340_100, true)
    };
    let third = sale(999_000, 2_340_050, false);
    assert!(first.is_better(&second, 1));
    assert!(second.is_better(&third, 1));
    assert!(third.is_better(&first, 1));
    for order in [
        [first, second, third],
        [first, third, second],
        [second, first, third],
        [second, third, first],
        [third, first, second],
        [third, second, first],
    ] {
        assert_eq!(chosen(&order, 1), second);
    }
}

/// Spec: TRANSACTIONS 3 ("Without a gas price": a take with flips stands only if it is the fuller and gives more, or
/// gives 5 basis points more for what it pays)
#[test]
fn flips_stand_for_more_given_and_not_for_more_filled() {
    let stands =
        |flipped: Made, plain: Made| rank::flips_stand(&flipped.take(), &plain.take()).unwrap();
    let plain = sale(990_000, 2_000_000, false);
    assert!(stands(sale(1_000_000, 2_000_001, true), plain));
    assert!(!stands(sale(1_000_000, 2_000_000, true), plain));
    // Less full and as much given: 5 bps more a unit, or not.
    let plain = sale(1_000_000, 2_000_000, true);
    assert!(stands(sale(999_500, 2_000_000, false), plain));
    assert!(!stands(sale(999_501, 2_000_000, false), plain));
    // Less full and less given, however good its price.
    assert!(!stands(sale(500_000, 1_999_999, false), plain));
}

/// Takes of one request, many of them alike in one thing or another.
fn takes() -> impl Strategy<Value = (Vec<Made>, u64)> {
    let fixed = prop::sample::select(vec![
        Fixed::BaseIn(u(1_000)),
        Fixed::QuoteIn(u(1_000)),
        Fixed::BaseOut(u(1_000)),
        Fixed::QuoteOut(u(1_000)),
    ]);
    let one = (
        990u64..1_000,
        990u64..1_000,
        any::<bool>(),
        0u64..6,
        0usize..3,
        1u32..3,
        1u16..3,
    );
    (fixed, prop::collection::vec(one, 1..7), 0u64..3).prop_map(|(fixed, takes, price)| {
        let made =
            takes.into_iter().map(
                |(pays, gives, complete, gas, flips, market, version)| Made {
                    fixed,
                    // One that meets its request fills all of it.
                    pays: if complete && !fixed.exact_out() {
                        1_000
                    } else {
                        pays
                    },
                    gives: if complete && fixed.exact_out() {
                        1_000
                    } else {
                        gives
                    },
                    complete,
                    // No take uses more for a gas that nothing counts.
                    gas: if price == 0 { 0 } else { gas },
                    flips,
                    market,
                    version,
                },
            );
        (made.collect(), price)
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(4_000))]

    /// Spec: TRANSACTIONS 3 ("Better"): of two takes the one the words say; of any number one that does not depend on
    /// their order, that is better than each of the others when one is, that no less full take is better than, and that
    /// gives no less than any take that pays no more, gas aside
    #[test]
    fn the_best_of_any_takes_is_one((takes, gas) in takes(), turn in any::<prop::sample::Index>()) {
        let best = chosen(&takes, gas);
        let mut turned = takes.clone();
        turned.rotate_left(turn.index(takes.len()));
        prop_assert_eq!(chosen(&turned, gas), best);
        turned.reverse();
        prop_assert_eq!(chosen(&turned, gas), best);
        if let [a, b] = takes[..] {
            prop_assert_eq!(best, if b.is_better(&a, gas) { b } else { a });
        }
        let beats_all = |m: &&Made| takes.iter().all(|o| o == *m || m.is_better(o, gas));
        if let Some(winner) = takes.iter().find(beats_all) {
            prop_assert_eq!(best, *winner);
        }
        for other in &takes {
            let less_full = (other.complete, other.fills()) < (best.complete, best.fills())
                && !(other.complete && best.complete);
            prop_assert!(!less_full || !other.is_better(&best, gas), "{:?} {:?}", other, best);
            if gas == 0 && other.pays <= best.pays {
                prop_assert!(other.gives <= best.gives, "{:?} {:?}", other, best);
            }
        }
    }

    /// Spec: TRANSACTIONS 3 ("Better"; "Swaps", "The market": the 16 best): the first few of any takes are the best of
    /// them, then the best of the others, and so on, and with as many as there are none is left out
    #[test]
    fn the_first_few_takes_are_each_the_best_of_what_is_left(
        (takes, gas) in takes(),
        most in 0usize..8,
    ) {
        let mut left = takes.clone();
        let mut firsts = Vec::new();
        while firsts.len() < most && !left.is_empty() {
            let best = best_in_words(&left, gas).unwrap();
            left.remove(left.iter().position(|m| *m == best).unwrap());
            firsts.push(best);
        }
        prop_assert_eq!(first_few(&takes, most, gas), firsts);
    }
}
