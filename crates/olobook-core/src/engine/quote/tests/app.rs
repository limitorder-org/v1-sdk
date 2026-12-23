//! The takes of TRANSACTIONS 3, "Picking orders" and "Flips", held to two implementations that are not this one
//! (testdata/engine/app-takes.txt, testdata/README.md "App takes"): the app's own, on snapshots of live books and on
//! made-up ones, and the rule written a second time from the document. Each book is built through the reducer, its
//! flips as pairs with a leg filled, and the take is the engine's own (`quote_version`). It is the rule's, order by
//! order and wei by wei; where the app picks otherwise, it is for a difference the rule makes on purpose.

use alloy_primitives::{I256, U256, U512};
use std::collections::BTreeMap;

use crate::engine::error::EngineError;
use crate::engine::fixtures::*;
use crate::engine::gas::GasPrice;
use crate::engine::overlay::Overlay;
use crate::engine::quote::{TakeQuote, TakeRequest, quote_version};
use crate::protocol::grid::{Stored, base_within, quote_down, quote_up};
use crate::protocol::ids::{MarketId, Pos, Slot, Tick, VersionNo};
use crate::protocol::intent::Fixed;
use crate::state::OrderKey;
use crate::state::test_support::logs::{Chain, alice, bob};

const TAKES: &str = include_str!("../../../../../../testdata/engine/app-takes.txt");
/// The app's own limit on flips, which its takes were made under.
const APP_FLIPS: usize = 24;

fn n<T: std::str::FromStr>(word: &str) -> T
where
    T::Err: std::fmt::Debug,
{
    word.parse().unwrap()
}

/// A take as either implementation made it: the base of each order by its index, the totals and the gas.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Made {
    base: U256,
    quote_amount: U256,
    gas: u64,
    fills: BTreeMap<usize, U256>,
}

impl Made {
    fn read(words: &[&str], fills: &str) -> Self {
        let fill = |pair: &str| {
            let (at, base) = pair.split_once('=').unwrap();
            (n(at), n(base))
        };
        Self {
            base: n(words[1]),
            quote_amount: n(words[2]),
            gas: n(words[3]),
            fills: fills.split(',').map(fill).collect(),
        }
    }
}

/// An order of a book: a pool order, a batch slot's, or what a pending flip adds to an empty leg.
struct Order {
    kind: Kind,
    tick: u32,
    base: U256,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Pool,
    /// Its slot, and its index there.
    Batch(u16, u8),
    Flip,
}

impl Order {
    fn read(words: &[&str]) -> Self {
        let unit = U256::from(10u8).pow(n(words[3]));
        Self {
            kind: match words[1] {
                "batch" => Kind::Batch(n(words[5]), n(words[6])),
                "flip" => Kind::Flip,
                _ => Kind::Pool,
            },
            tick: n(words[2]),
            base: n::<U256>(words[4]) * unit,
        }
    }
}

/// A slot's order as `post` takes it: its tick, its side and its base.
type Sub = (u32, bool, U256);

struct Book {
    name: String,
    buy: bool,
    fee_ppm: u32,
    /// Best price first.
    orders: Vec<Order>,
}

impl Book {
    /// The key of the `at`th order, where the state holds it.
    fn key(&self, at: usize) -> OrderKey {
        let version = (MarketId(1), VersionNo(1));
        let pos = u32::try_from(at).unwrap();
        match self.orders[at].kind {
            Kind::Pool => OrderKey::Pool((version.0, version.1, Pos(10_000 + pos))),
            Kind::Batch(slot, index) => {
                OrderKey::Batch((version.0, version.1, alice(), Slot(slot)), index)
            }
            Kind::Flip => OrderKey::Pool((version.0, version.1, Pos(2 * pos + 1))),
        }
    }

    /// The chain that holds the book, in version 1 of market 1.
    fn chain(&self) -> Chain {
        let mut chain = hosting(self.fee_ppm);
        let is_bid = !self.buy;
        let mut slots: BTreeMap<u16, [Option<Sub>; 4]> = BTreeMap::new();
        for (at, order) in (0u32..).zip(&self.orders) {
            match order.kind {
                Kind::Flip => pending(&mut chain, at, is_bid, order),
                Kind::Batch(slot, index) => {
                    let sub = Some((order.tick, is_bid, order.base));
                    slots.entry(slot).or_default()[usize::from(index)] = sub;
                }
                Kind::Pool => {}
            }
        }
        // The pairs first: their filled legs rest for a block on the other side, where nothing may cross them.
        for (at, order) in (0u32..).zip(&self.orders) {
            if order.kind == Kind::Pool {
                let (tick, base) = (order.tick, order.base);
                rest(&mut chain, bob(), tick, is_bid, base, 10_000 + at);
            }
        }
        for (slot, orders) in slots {
            post(&mut chain, alice(), slot, orders);
        }
        chain
    }
}

/// The pair whose flip adds `order` to its empty leg in position `2 at + 1`: its other leg, filled whole, held what
/// pays for that.
fn pending(chain: &mut Chain, at: u32, is_bid: bool, order: &Order) {
    let leg = (order.tick, U256::ZERO, 2 * at + 1);
    if is_bid {
        // An ask a thousand ticks up or a little more, where what it stores sold for what makes that bid.
        let costs = quote_up(order.base, Tick(order.tick)).unwrap();
        let makes = |up: u32| {
            let least = Stored::of(base_within(costs, Tick(up)).unwrap()).unwrap();
            let unit = U256::from(10u8).pow(U256::from(least.q));
            let holds = |sold: &U256| {
                let proceeds = quote_down(*sold, Tick(up)).unwrap();
                let bid = base_within(proceeds, Tick(order.tick)).unwrap();
                Stored::of(bid).unwrap().amount().unwrap() == order.base
            };
            let sold = [0u8, 1, 2].map(|more| least.amount().unwrap() + unit * U256::from(more));
            sold.into_iter().find(holds).map(|sold| (up, sold))
        };
        let (up, sold) = (order.tick + 1_000..order.tick + 3_000)
            .find_map(makes)
            .unwrap();
        host(chain, at + 1, 1, leg, (up, sold, 2 * at));
        fill(chain, 2 * at, 1, sold);
    } else {
        host(
            chain,
            at + 1,
            1,
            (order.tick - 1_000, order.base, 2 * at),
            leg,
        );
        fill(chain, 2 * at, 1, order.base);
    }
}

/// One case: its book, its request, the price of gas, and the takes of the app and of the rule.
struct Case<'b> {
    book: &'b Book,
    view: &'b Overlay<'b>,
    fixed: Fixed,
    /// None: no gas price is known.
    price: Option<GasPrice>,
    /// Whether gas costs what it did when the books were read, not a hundred times that.
    gas_as_read: bool,
    app: Made,
    rule: Made,
}

/// Every case of the file, given to `check` with its book and the state that holds it.
fn cases(mut check: impl FnMut(&Case<'_>)) {
    let mut lines = TAKES.lines().peekable();
    while let Some(line) = lines.next() {
        let w: Vec<&str> = line.split(' ').collect();
        assert_eq!(w[0], "book");
        let mut book = Book {
            name: w[1].to_owned(),
            buy: w[2] == "buy",
            fee_ppm: n(w[3]),
            orders: Vec::new(),
        };
        while let Some(line) = lines.next_if(|line| line.starts_with("order ")) {
            let w: Vec<&str> = line.split(' ').collect();
            book.orders.push(Order::read(&w));
        }
        let chain = book.chain();
        let mut gas_as_read = true;
        while let Some(line) = lines.next_if(|line| line.starts_with("gas ")) {
            let w: Vec<&str> = line.split(' ').collect();
            let price = (w[1] != "none").then(|| GasPrice::new(n(w[1]), n(w[2])).unwrap());
            while let Some(line) = lines.next_if(|line| line.starts_with("take ")) {
                let w: Vec<&str> = line.split(' ').collect();
                let fixed = match w[1] {
                    "baseIn" => Fixed::BaseIn(n(w[2])),
                    "baseOut" => Fixed::BaseOut(n(w[2])),
                    _ => Fixed::QuoteIn(n(w[2])),
                };
                let app: Vec<&str> = lines.next().unwrap().split(' ').collect();
                let rule: Vec<&str> = lines.next().unwrap().split(' ').collect();
                assert_eq!((app[0], rule[0]), ("app", "rule"));
                check(&Case {
                    book: &book,
                    view: &Overlay::new(&chain.state),
                    fixed,
                    price,
                    gas_as_read,
                    app: Made::read(&app, app[4]),
                    rule: Made::read(&rule, rule[5]),
                });
            }
            gas_as_read = false;
        }
    }
}

/// Whether a take pays what a repriced book could not add up (OLO_INDEXING 6: a buy's exact quote × 10^39 at 2^235 or
/// more): only the ask of one wei at the highest price costs that much, and the engine refuses it.
fn overflows(made: &Made) -> bool {
    made.quote_amount > U256::from(1u8).wrapping_shl(235) / U256::from(10u8).pow(U256::from(39u8))
}

/// The engine's take of a case, as a quote of it is made: with the absorbers and backups of any take, or, for the
/// second writing of the rule, which names neither, with none.
fn made(case: &Case<'_>, spares: bool) -> Result<Made, EngineError> {
    let mut req = TakeRequest::new(MarketId(1), case.fixed, None);
    req.gas = case.price;
    req.max_flips = u8::try_from(APP_FLIPS).unwrap();
    // An exact output past what the book holds is taken as far as that goes.
    req.fok = false;
    req.rests = case.fixed.exact_out();
    if !spares {
        req.absorbers = None;
        req.backups.max_orders = 0;
    }
    let take: TakeQuote = quote_version(case.view, &req, VersionNo(1))?;
    let keys: Vec<OrderKey> = (0..case.book.orders.len())
        .map(|at| case.book.key(at))
        .collect();
    let fills = take.outcome.fills.iter().map(|fill| {
        let at = keys.iter().position(|key| *key == fill.order).unwrap();
        (
            at,
            U256::from(fill.units) * U256::from(10u8).pow(U256::from(fill.q)),
        )
    });
    Ok(Made {
        base: take.outcome.base,
        quote_amount: take.outcome.quote_amount,
        gas: take.gas,
        fills: fills.collect(),
    })
}

/// How much less `take` is worth than `than`, takes of one request, gas counted: what it pays more, or receives less,
/// for the base the other fills, in the gas that much quote buys. 0 or below when it is worth no less.
fn worth_less(case: &Case<'_>, take: &Made, than: &Made) -> i128 {
    let i256 = |v: U256| I256::try_from(v).unwrap();
    let wei_of = |gas| {
        let scaled = case.price.unwrap().cost(gas).unwrap();
        i256(U256::from(scaled / U512::from(10u8).pow(U512::from(43u8))))
    };
    let net = |made: &Made| {
        let quote = i256(made.quote_amount);
        if case.book.buy {
            quote + wei_of(made.gas)
        } else {
            quote - wei_of(made.gas)
        }
    };
    let as_large = net(take) * i256(than.base) / i256(take.base);
    let less = if case.book.buy {
        as_large - net(than)
    } else {
        net(than) - as_large
    };
    // A million gas as the measure: a unit costs less than a wei of quote on the cheapest chain.
    i128::try_from(less * i256(U256::from(1_000_000u32)) / wei_of(1_000_000)).unwrap()
}

/// How the app's take of a case differs from the core's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Differs {
    /// In no order and no wei.
    Nowhere,
    /// Only in orders, or parts of orders, of less than 1 bp of the take.
    InDust,
    /// In others, the core's take worth no less.
    ForTheBetter,
    /// In others, the core's take worth less.
    ForLess,
    /// In others, no gas price known.
    InFlips,
}

fn differs(case: &Case<'_>, ours: &Made) -> Differs {
    let of = |made: &Made, at| made.fills.get(&at).copied().unwrap_or_default();
    let most = (0..case.book.orders.len())
        .map(|at| of(ours, at).abs_diff(of(&case.app, at)))
        .fold(U256::ZERO, U256::max);
    if most.is_zero() {
        Differs::Nowhere
    } else if most * U256::from(10_000u32) < ours.base {
        Differs::InDust
    } else if case.price.is_none() {
        Differs::InFlips
    } else if worth_less(case, ours, &case.app) <= 0 {
        Differs::ForTheBetter
    } else {
        Differs::ForLess
    }
}

/// Spec: TRANSACTIONS 3 ("Picking orders", "Better", "Without a gas price", "Flips"; what a take leaves as dust), every
/// case of testdata/engine/app-takes.txt: the orders, the base of each, the amounts and the gas that the rule, written
/// a second time from the document, gives
#[test]
fn every_take_is_the_rules() {
    let (mut compared, mut refused) = (0, 0);
    cases(|case| {
        compared += 1;
        let ours = made(case, false);
        if overflows(&case.rule) {
            refused += 1;
            assert_eq!(ours, Err(EngineError::AmountOverflowRisk));
        } else {
            assert_eq!(
                ours.as_ref(),
                Ok(&case.rule),
                "{} {:?}",
                case.book.name,
                case.fixed
            );
        }
    });
    assert_eq!((compared, refused), (1_575, 15));
}

/// What a take fills of its request, in the unit that fixes.
fn of_request(case: &Case<'_>, made: &Made) -> U256 {
    if case.fixed.quote_mode() {
        made.quote_amount
    } else {
        made.base
    }
}

/// Whether the engine's take leaves a hundredth of a percent of the request or more that the app's fills: dust, less
/// than a unit of an order at most twice as bad as its average, that no order near it takes up.
fn leaves_dust(case: &Case<'_>, ours: &Made) -> bool {
    let theirs = of_request(case, &case.app);
    (of_request(case, ours) + theirs / U256::from(10_000u32)) < theirs
}

/// Spec: BACKEND_API 3.2, 3.3; TRANSACTIONS 3 ("Picking orders"): the app picks by the same rule, and where its take is
/// another one the rule sets it otherwise: the app takes up dust that is not worth its gas, or far from its other
/// fills, leaves what is more than dust when an order is not worth its gas, rounds an exact output down to whole units,
/// weighs an order whole for a budget, and tries again without the order it fills in part. Gas counted, the engine's
/// take is worth less than the app's in few cases, each counted here: it fills more of the request, or leaves as dust
/// what the app's fills, or the app's further tries found one of a few thousand gas
#[test]
fn the_app_picks_the_same_but_on_purpose() {
    let mut live = BTreeMap::new();
    let (mut priced, mut past_its_flips) = (0, 0);
    let (mut fuller, mut tried_again, mut dust) = (Vec::new(), Vec::new(), Vec::new());
    cases(|case| {
        if case.price.is_none() {
            return;
        }
        let Ok(ours) = made(case, true) else {
            assert!(overflows(&case.rule));
            return;
        };
        priced += 1;
        let how = differs(case, &ours);
        let less = worth_less(case, &ours, &case.app);
        let what = (&case.book.name, case.fixed, how, less);
        if less > 0 {
            if is_past_its_flips(case, &ours) {
                past_its_flips += 1;
            } else if of_request(case, &ours) > of_request(case, &case.app) {
                fuller.push(less);
            } else if leaves_dust(case, &ours) {
                dust.push(less);
            } else {
                tried_again.push(less);
            }
        }
        // An exact output that a take can hold is met whole, where the app's stops short of it by up to a unit.
        if let Fixed::BaseOut(x) = case.fixed {
            let met = ours.base >= x.min(held(case));
            assert!(met && case.app.base <= x, "{what:?}");
        }
        // A budget is never passed.
        if let Fixed::QuoteIn(q) = case.fixed {
            assert!(ours.quote_amount <= q, "{what:?}");
        }
        if case.gas_as_read && case.book.name.contains('/') {
            *live.entry(how).or_insert(0) += 1;
        }
    });
    fuller.sort_unstable();
    assert_eq!((priced, past_its_flips), (1_155, 13));
    // The last is a book too thin for its request: the rule fills on with a flip not worth its gas, the app stops.
    let expected = [
        4, 4, 4, 4, 4, 4, 33, 6_050, 6_050, 6_172, 6_199, 6_199, 75_785,
    ];
    assert_eq!(fuller, expected);
    assert_eq!((tried_again, dust), (vec![13_246], vec![10_944, 380]));
    // Of the requests on live books at the gas price they were read with.
    let expected = [
        (Differs::Nowhere, 105),
        (Differs::InDust, 46),
        (Differs::ForTheBetter, 4),
    ];
    assert_eq!(live, BTreeMap::from(expected));
}

/// The most base a take can hold: all that rests, and the largest flips that it may carry.
fn held(case: &Case<'_>) -> U256 {
    let (flips, rest): (Vec<&Order>, Vec<_>) = case
        .book
        .orders
        .iter()
        .partition(|order| order.kind == Kind::Flip);
    let mut flips: Vec<U256> = flips.iter().map(|order| order.base).collect();
    flips.sort();
    let largest = flips.into_iter().rev().take(APP_FLIPS);
    rest.iter().map(|order| order.base).chain(largest).sum()
}

/// The flips a take fills.
fn flips(case: &Case<'_>, made: &Made) -> Vec<usize> {
    let is_flip = |at: &usize| case.book.orders[*at].kind == Kind::Flip;
    made.fills.keys().copied().filter(is_flip).collect()
}

/// Whether more flips wait than the app's take may carry, it carries the first ones by price, and it fills less for it
/// than `ours`.
fn is_past_its_flips(case: &Case<'_>, ours: &Made) -> bool {
    let is_flip = |at: &usize| case.book.orders[*at].kind == Kind::Flip;
    let waiting: Vec<usize> = (0..case.book.orders.len()).filter(is_flip).collect();
    waiting.len() > APP_FLIPS
        && flips(case, &case.app) == waiting[..APP_FLIPS]
        && case.app.base < ours.base
}

/// Spec: TRANSACTIONS 3 ("Without a gas price": a take with flips stands only if it fills more than the one without,
/// dust aside, and gives more, or gives 5 basis points more for what it pays; "Flips": when more wait than the take may
/// carry, those that give the most for what the others leave; what is dust), against the app, which without a gas price
/// fills every order by price, the first 24 flips among them, and takes up dust at any price. There is no other
/// difference
#[test]
fn without_a_gas_price_the_app_keeps_every_flip_and_the_first_24() {
    let (mut the_same, mut dust, mut for_little, mut giving_more) = (0, 0, 0, 0);
    cases(|case| {
        if case.price.is_some() {
            return;
        }
        let Ok(ours) = made(case, true) else {
            assert!(overflows(&case.rule));
            return;
        };
        let app = &case.app;
        let what = (&case.book.name, case.fixed, app, &ours);
        if differs(case, &ours) != Differs::InFlips {
            the_same += 1;
        } else if leaves_dust(case, &ours) && ours.fills.len() < app.fills.len() {
            // It fills the best priced of the same orders.
            dust += 1;
            let mut both = ours.fills.keys().zip(app.fills.keys());
            assert!(both.all(|(ours, theirs)| ours == theirs), "{what:?}");
        } else if flips(case, &ours).is_empty() {
            // As full without its flips, which give less than 5 bps more.
            for_little += 1;
            let theirs = of_request(case, app);
            let dust = theirs / U256::from(10_000u32);
            assert!(of_request(case, &ours) + dust >= theirs, "{what:?}");
            let (theirs, plain) = if case.book.buy {
                (app.base * ours.quote_amount, ours.base * app.quote_amount)
            } else {
                (app.quote_amount * ours.base, ours.quote_amount * app.base)
            };
            assert!(
                theirs * U256::from(10_000u32) < plain * U256::from(10_005u32),
                "{what:?}"
            );
        } else {
            // More wait than either may carry: the rule's give more.
            giving_more += 1;
            assert_eq!(flips(case, &ours).len(), APP_FLIPS, "{what:?}");
            assert!(is_past_its_flips(case, &ours), "{what:?}");
        }
    });
    assert_eq!((the_same, dust, for_little, giving_more), (270, 19, 91, 25));
}
