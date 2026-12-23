//! Books of any shape for the engine's property tests (TRANSACTIONS 3, "Picking orders", "Flips"; OLO_INDEXING 6),
//! built through the reducer as the others are: pool orders and batch slots from dust to whales on both sides of the
//! worked market, some of them many decades from its prices and some at no cost to their maker; pairs with a leg filled
//! and a flip waiting, some of whose legs find their position taken; and sometimes a second version, with orders of its
//! own, that leaves the rest in an older one.

use alloy_primitives::U256;
use proptest::collection::vec;
use proptest::prelude::*;

use super::*;
use crate::derived::fixtures::carol;

/// An order: a bid, its ticks behind the best price, its amount, and whether it is a slot's first of two.
#[derive(Clone, Copy, Debug)]
struct Order {
    bid: bool,
    behind: u32,
    amount: u64,
    batch: bool,
}

/// A pair whose flip grows its bid leg, or its ask leg: the leg's ticks behind the best price, what the filled leg
/// held, what rests in the leg, and whether another order took its position when it is empty, or it shares that with
/// the other pairs that do, all the probes past it busy; and whether the filled leg holds one of those probes.
#[derive(Clone, Copy, Debug)]
struct Waiting {
    bid: bool,
    behind: u32,
    filled: u64,
    resting: u64,
    taken: bool,
    shared: bool,
    holds: bool,
}

/// A book to make.
#[derive(Clone, Debug)]
pub(crate) struct Book {
    orders: Vec<Order>,
    pairs: Vec<Waiting>,
    /// Whether an ask of one wei rests at the highest price, and a bid for 2^112 − 1 at the lowest.
    worthless: (bool, bool),
    /// The orders of a second version, made current after the others rested.
    second: Option<Vec<Order>>,
}

/// An amount of any size from a few hundred base wei to a hundred million whole tokens, any digits.
fn amounts() -> impl Strategy<Value = u64> {
    (3u32..14, 100_000u64..1_000_000).prop_map(|(e, m)| m * 10u64.pow(e) / 100_000)
}

/// Ticks behind the best price: most orders within 100 bps of it, some at a price up to a hundred times worse.
fn behind() -> impl Strategy<Value = u32> {
    prop_oneof![8 => 0u32..2_000, 1 => 2_000u32..30_000, 1 => 30_000u32..2_000_000]
}

fn orders(batches: bool) -> impl Strategy<Value = Order> {
    let batch = prop::bool::weighted(if batches { 0.3 } else { 0.0 });
    (any::<bool>(), behind(), amounts(), batch).prop_map(|(bid, behind, amount, batch)| Order {
        bid,
        behind,
        amount,
        batch,
    })
}

fn pairs(collide: bool) -> impl Strategy<Value = Waiting> {
    let resting = prop_oneof![2 => Just(0), 1 => amounts()];
    let shared = prop::bool::weighted(if collide { 0.4 } else { 0.0 });
    let holds = prop::bool::weighted(if collide { 0.3 } else { 0.0 });
    (
        any::<bool>(),
        behind(),
        amounts(),
        resting,
        any::<bool>(),
        (shared, holds),
    )
        .prop_map(
            |(bid, behind, filled, resting, taken, (shared, holds))| Waiting {
                bid,
                behind,
                filled,
                resting: if shared { 0 } else { resting },
                taken: taken && !shared,
                shared,
                holds,
            },
        )
}

fn of(collide: bool) -> impl Strategy<Value = Book> {
    let second = prop::option::weighted(0.3, vec(orders(false), 0..6));
    let worthless = (prop::bool::weighted(0.3), prop::bool::weighted(0.3));
    let (orders, pairs) = (vec(orders(true), 0..14), vec(pairs(collide), 0..8));
    (orders, pairs, worthless, second).prop_map(|(orders, pairs, worthless, second)| Book {
        orders,
        pairs,
        worthless,
        second,
    })
}

/// How many of the best orders a request empties, and how much more it asks for: dust to many an order, or not to any.
pub(crate) fn past_an_order() -> impl Strategy<Value = Option<(usize, u64)>> {
    prop::option::weighted(0.4, (1usize..6, 1u64..20_000))
}

/// Orders of other markets of the two tokens, on the side that a swap of either takes: whether the market is quoted in
/// the first's base, the ticks behind the best price, and the base; some of them at no cost to their maker.
pub(crate) fn elsewhere() -> impl Strategy<Value = Vec<(bool, u32, u64)>> {
    let behind = prop_oneof![6 => behind(), 1 => Just(6_000_000)];
    vec((any::<bool>(), behind, amounts()), 0..8)
}

/// Books whose waiting pairs each find a place.
pub(crate) fn books() -> impl Strategy<Value = Book> {
    of(false)
}

/// Books in which some of the pairs share one place, where the first to flip lands, and some hold a place past it until
/// they flip.
pub(crate) fn books_with_collisions() -> impl Strategy<Value = Book> {
    of(true)
}

/// The tick `behind` the worked market's best on a side.
fn tick(bid: bool, behind: u32) -> u32 {
    if bid { BID - behind } else { ASK + behind }
}

impl Book {
    /// The chain that holds the book.
    pub(crate) fn chain(&self) -> Chain {
        let mut chain = hosting(50);
        // The place some pairs share is position 50; each of the 7 past it is busy, some with a pair's filled leg.
        let filled_at = |id: u32, pair: &Waiting| if pair.holds { 50 + id } else { 100 * id };
        let held = |pos: u32| {
            let mut pairs = (1u32..).zip(&self.pairs);
            pairs.any(|(id, pair)| filled_at(id, pair) == pos)
        };
        for pos in (51..=57).filter(|pos| !held(*pos)) {
            rest(
                &mut chain,
                carol(),
                tick(true, 5_000_000),
                true,
                u(1_000_000_000_000),
                pos,
            );
        }
        for (id, pair) in (1u32..).zip(&self.pairs) {
            let pos = filled_at(id, pair);
            let place = if pair.shared { 50 } else { 100 * id + 1 };
            let leg = (tick(pair.bid, pair.behind), u(pair.resting), place);
            // The leg that fills is a little past the other side's best, where nothing crosses it.
            let filled = (tick(!pair.bid, 2_500), u(pair.filled), pos);
            let (bid, ask) = if pair.bid {
                (leg, filled)
            } else {
                (filled, leg)
            };
            host(&mut chain, id, 1, bid, ask);
            fill(&mut chain, pos, 1, u(pair.filled));
            if pair.taken && pair.resting == 0 {
                rest(
                    &mut chain,
                    carol(),
                    tick(pair.bid, 5_000),
                    pair.bid,
                    u(1_000),
                    100 * id + 1,
                );
            }
        }
        for (i, order) in (0u32..).zip(&self.orders) {
            let at = tick(order.bid, order.behind);
            if order.batch {
                let further = tick(order.bid, order.behind + 40);
                let sub = |tick, amount| Some((tick, order.bid, u(amount)));
                // The second order of the slot is at an index below the first's, for half of them.
                let [a, b] = [
                    sub(at, order.amount),
                    sub(further, order.amount / 3 + 1_000),
                ];
                let slot = if i % 2 == 0 {
                    [a, None, b, None]
                } else {
                    [None, b, None, a]
                };
                post(&mut chain, alice(), u16::try_from(i).unwrap(), slot);
            } else {
                rest(
                    &mut chain,
                    bob(),
                    at,
                    order.bid,
                    u(order.amount),
                    10_000 + i,
                );
            }
        }
        self.rest_worthless(&mut chain);
        if let Some(second) = &self.second {
            let v2 = Config {
                version: 2,
                ..market_config(1, 1, 2, 300)
            };
            chain.ok(&[vec![market_config_set(1, 2, v2.word())]]);
            for (i, order) in (0u32..).zip(second) {
                let at = tick(order.bid, order.behind);
                let word = maker_word(at, order.bid, u(order.amount), 10_000 + i, 2);
                chain.ok(&[vec![placed(bob(), word)]]);
            }
        }
        chain
    }

    fn rest_worthless(&self, chain: &mut Chain) {
        let (ask, bid) = self.worthless;
        if ask {
            rest(chain, carol(), 66_599_999, false, u(1), 20_000);
        }
        if bid {
            let most = (U256::from(1u8) << 112) - u(1);
            rest(chain, carol(), 4_500_000, true, most, 20_001);
        }
    }

    /// The book without the waiting pairs whose bit of `dropped` is set, but for those whose place an order holds, and
    /// the best tick of the legs that they would have grown on a side.
    pub(crate) fn without(&self, dropped: u8, bid: bool) -> (Self, Option<u32>) {
        let is_dropped = |(at, pair): &(usize, &Waiting)| !pair.taken && dropped >> at & 1 == 1;
        let (gone, kept): (Vec<_>, Vec<_>) = self.pairs.iter().enumerate().partition(is_dropped);
        let behind = gone.iter().filter(|(_, pair)| pair.bid == bid);
        let best = behind.map(|(_, pair)| pair.behind).min();
        let book = Self {
            pairs: kept.into_iter().map(|(_, pair)| *pair).collect(),
            ..self.clone()
        };
        (book, best.map(|behind| tick(bid, behind)))
    }

    /// The base that the `first` best-priced orders and flips on offer to a taker hold, the current version's alone.
    pub(crate) fn best(&self, buy: bool, first: usize) -> u64 {
        let orders = self.second.as_ref().unwrap_or(&self.orders).iter();
        let resting = orders
            .filter(|o| o.bid != buy)
            .map(|o| (o.behind, o.amount));
        let pairs = self.pairs.iter().filter(|p| p.bid != buy);
        let pairs = pairs.map(|p| (p.behind, p.filled + p.resting));
        let mut on_offer: Vec<(u32, u64)> = resting.chain(pairs).collect();
        on_offer.sort_unstable();
        on_offer.iter().take(first).map(|(_, base)| base).sum()
    }

    /// About the base on offer to a taker who buys, or sells.
    pub(crate) fn depth(&self, buy: bool) -> u64 {
        let orders = self.orders.iter().chain(self.second.iter().flatten());
        let resting = orders.filter(|o| o.bid != buy).map(|o| o.amount);
        let pairs = self.pairs.iter().filter(|p| p.bid != buy);
        resting.chain(pairs.map(|p| p.filled + p.resting)).sum()
    }
}

fn u(v: u64) -> U256 {
    U256::from(v)
}
