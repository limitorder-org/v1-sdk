//! JIT orders (ALGORITHMS 7.3; OLO_ROUTER "Flips", "How an SDK builds a swap") on market 1 of the derived fixtures
//! (300 ppm, a 5,000 bps share; P1 is P = 1, P2 is P = 2): pair 1 of the clone of `owner()`, its bid leg at P1 in
//! position 1, its ask leg at P2 in position 2, the strategy enabled with no minimum.

use alloy_primitives::{Address, U256};

use super::*;
use crate::derived::fixtures::*;
use crate::engine::overlay::SimOrder;
use crate::engine::quote::{TakeQuote, TakeRequest, quote};
use crate::engine::router::{RouterContext, RouterRefusal, SwapOutcome, replay_route};
use crate::protocol::ids::{Pos, Tick, VersionNo};
use crate::protocol::intent::Fixed;
use crate::protocol::params::{TakeParams, hop};
use crate::protocol::router_words::{Amounts, Dest, Hop};
use crate::state::test_support::logs::*;
use crate::state::test_support::periphery_logs::*;

fn u(v: u64) -> U256 {
    U256::from(v)
}

fn at(pos: u32) -> PositionKey {
    (MarketId(1), VersionNo(1), Pos(pos))
}

/// Both legs of 2,000,000, the seat with claim and amend; Bob buys 1,000,000 of the ask (quote 2,000,000, fee 600).
/// Its flip grows the bid by quoteDown(1,000,000, 2) = 2,000,000 to 4,000,000 at P = 1.
fn filled_ask() -> Chain {
    let mut chain = hosted_pair(
        listed(),
        (policy_set(true, 0), seat(u64::MAX, 8 | 2, true)),
        [(P1, 2_000_000, 1), (P2, 2_000_000, 2)],
    );
    take(&mut chain, bob(), true, 2, 1_000_000, 2_000_000, 600);
    chain
}

/// A bid leg of 2,000,000 alone, the seat with claim and place, Alice's bid in the ask leg's position 2; Bob sells
/// 1,000,000 into the bid (quote 1,000,000, fee 300). Its flip places an ask of 1,000,000 at P2 past position 2.
fn filled_bid_and_busy_ask_position() -> Chain {
    let mut chain = hosted_pair(
        listed(),
        (policy_set(true, 0), seat(u64::MAX, 8 | 1, true)),
        [(P1, 2_000_000, 1), (P2, 0, 2)],
    );
    place(&mut chain, alice(), P1, true, 1_000, 2);
    take(&mut chain, bob(), false, 1, 1_000_000, 1_000_000, 300);
    chain
}

/// A take of `fixed` on `chain`'s state that may carry flips, by price alone.
fn quote_of(chain: &Chain, fixed: Fixed) -> TakeQuote {
    let mut req = TakeRequest::new(MarketId(1), fixed, None);
    req.max_flips = 64;
    quote(&Overlay::new(&chain.state), &req).unwrap()
}

/// What the flips pending on `chain`'s state add for a sale (bids) or a buy.
fn pending_on(chain: &Chain, bids: bool, exclude: &BTreeSet<Address>) -> Vec<JitOrder> {
    pending_in(MarketId(1), chain, bids, exclude)
}

fn pending_in(
    market: MarketId,
    chain: &Chain,
    bids: bool,
    exclude: &BTreeSet<Address>,
) -> Vec<JitOrder> {
    let pending = pending(&Overlay::new(&chain.state), market, bids, exclude).unwrap();
    pending.into_iter().map(|(flip, _)| flip).collect()
}

/// The route of one hop on `chain`'s state as it is: the quote's take, its list, `flips`, the FLIPS bit when
/// `with_flips`, `amounts`.
fn route<'a>(
    chain: &'a Chain,
    q: &TakeQuote,
    (flips, with_flips): (Vec<Flip>, bool),
    amounts: Amounts,
) -> Result<(SwapOutcome, Overlay<'a>), RouterRefusal> {
    let mut view = Overlay::new(&chain.state);
    let c = view.config_word((MarketId(1), VersionNo(1))).unwrap();
    let bits = hop::FROM_PAYER | hop::TO_RECIPIENT;
    let h = Hop {
        c,
        take: TakeParams {
            router: if with_flips { bits | hop::FLIPS } else { bits },
            tag: Default::default(),
            ..q.params
        },
        keep: U256::ZERO,
        list: q.list.clone(),
        flips,
    };
    let dest = Dest {
        recipient: Address::ZERO,
        deadline: u64::MAX,
        unwrap: false,
    };
    let ctx = RouterContext {
        router: router(),
        book: book(),
        weth: None,
        weth_address: None,
        sender: alice(),
        value: U256::ZERO,
        now: chain.state.book().cursor().time,
    };
    let out = replay_route(&mut view, amounts, &dest, &[h], &ctx)?;
    Ok((out, view))
}

/// Spec: ALGORITHMS 7.3 (a flip-pending leg's fill is a JIT order on `O`'s side at `O`'s tick, of size `n − o`);
/// OLO_ROUTER "How an SDK builds a swap" (a take that wants it names the leg as an ordinary pool entry at its tick and
/// position, its hop carrying FLIPS and the flip: the strategy, the pair's id, the probes, the entry's offset, the
/// version tag 0 for the hop's own version; the caller's own orders left out); OLO_INDEXING 3.1 (a pool entry after
/// the segment's 3-byte header)
#[test]
fn a_pending_flip_is_an_order_of_a_flips_hop() {
    let chain = filled_ask();
    // A buy consumes asks: the bid leg has no fills to flip into the ask.
    assert_eq!(pending_on(&chain, false, &BTreeSet::new()), vec![]);
    // The taker's own clone left out.
    assert_eq!(pending_on(&chain, true, &BTreeSet::from([clone()])), vec![]);
    let jit = JitOrder {
        clone: clone(),
        strategy: strategy(),
        pair_id: 1,
        version_tag: 0,
        is_bid: true,
        tick: Tick(P1),
        quantity: u(2_000_000),
        leg: at(1),
    };
    assert_eq!(pending_on(&chain, true, &BTreeSet::new()), vec![jit]);
    // Of its own market alone.
    let elsewhere = pending_in(MarketId(2), &chain, true, &BTreeSet::new());
    assert_eq!(elsewhere, vec![]);
    // The bid leg grown on the view, the clone's order, its owner's by attribution (EVENTS 1.4).
    let mut view = Overlay::new(&chain.state);
    assert_eq!(run(&mut view, MarketId(1), &[jit]).unwrap(), vec![jit]);
    assert_eq!(
        view.pool(at(1)),
        Some(SimOrder {
            maker: clone(),
            owner: owner(),
            is_bid: true,
            tick: Tick(P1),
            q: 0,
            open: 4_000_000,
        })
    );
    // A sell of 3,000,000 into it at P = 1: quote 3,000,000, fee 900.
    let q = quote_of(&chain, Fixed::BaseIn(u(3_000_000)));
    assert_eq!(
        (q.outcome.base, q.outcome.quote_amount),
        (u(3_000_000), u(2_999_100))
    );
    assert_eq!(q.flips, vec![jit]);
    assert_eq!(
        flips_of(&q.list, &q.flips).unwrap(),
        vec![Flip {
            strategy: strategy(),
            pair_id: 1,
            rest_pos: Pos(1),
            probes: PROBES,
            entry: 3,
            version_tag: 0
        }]
    );
}

/// Spec: OLO_ROUTER "Flips" (before a FLIPS hop's take the router calls each strategy's flip; the take then fills what
/// the leg holds, what rested before the flip included; a hop without FLIPS runs no flip, whatever flips it names, and
/// amountOut decides the swap)
#[test]
fn a_flips_hop_replays_the_flip_then_the_take() {
    let chain = filled_ask();
    let q = quote_of(&chain, Fixed::BaseIn(u(3_000_000)));
    let amounts = Amounts {
        amount_in: u(3_000_000),
        amount_out: u(2_999_100),
    };
    let flips = flips_of(&q.list, &q.flips).unwrap();
    let (out, replayed) = route(&chain, &q, (flips.clone(), true), amounts).unwrap();
    assert_eq!((out.charged, out.received), (u(3_000_000), u(2_999_100)));
    // 4,000,000 less the 3,000,000 sold into it.
    assert_eq!(replayed.pool(at(1)).map(|o| o.open), Some(1_000_000));
    // Without FLIPS the bid holds its 2,000,000: 2,000,000 less a fee of 600 received, below the 2,999,100 asked.
    assert!(matches!(
        route(&chain, &q, (flips, false), amounts),
        Err(RouterRefusal::InsufficientOutput { .. })
    ));
}

/// Spec: OLO_ROUTER "Flips" (the strategy returns the leg it grew and its side; when that leg is on the side the hop
/// takes, the router writes its position into the entry, so the take reaches it wherever the book put it; a leg on
/// the other side leaves the entry as the caller named it); BROKER_HOSTING "FlipStrategy" (`_placeAt` past a busy
/// position)
#[test]
fn the_router_rewrites_an_entry_only_for_the_hops_side() {
    let chain = filled_bid_and_busy_ask_position();
    // A buy of 1,000,000 at P = 2: quote 2,000,000, fee 600, paid 2,000,600; its list's entry made to name position 9.
    let mut q = quote_of(&chain, Fixed::BaseOut(u(1_000_000)));
    // Position 2 busy, position 3 free: the ask rests in 3.
    let legs: Vec<_> = q.flips.iter().map(|j| (j.leg, j.is_bid)).collect();
    assert_eq!(legs, vec![(at(3), false)]);
    let flips = flips_of(&q.list, &q.flips).unwrap();
    let Some(Segment::Pool(entries)) = q.list.segments.first_mut() else {
        panic!("a pool segment");
    };
    entries[0].pos = Pos(9);
    let amounts = Amounts {
        amount_in: u(2_000_600),
        amount_out: u(1_000_000),
    };
    let (out, _) = route(&chain, &q, (flips, true), amounts).unwrap();
    assert_eq!((out.charged, out.received), (u(2_000_600), u(1_000_000)));

    // A sell of 500,000 into the bid leg in position 1, carrying the same flip: the ask it grows is not the hop's side,
    // so the entry keeps position 1, where the bid's 1,000,000 still rest. Quote 500,000, fee 150.
    let q = quote_of(&chain, Fixed::BaseIn(u(500_000)));
    assert_eq!((q.flips.len(), q.outcome.fills.len()), (0, 1));
    let flip = Flip {
        strategy: strategy(),
        pair_id: 1,
        rest_pos: Pos(1),
        probes: PROBES,
        entry: 3,
        version_tag: 0,
    };
    let amounts = Amounts {
        amount_in: u(500_000),
        amount_out: u(499_850),
    };
    let (out, replayed) = route(&chain, &q, (vec![flip], true), amounts).unwrap();
    assert_eq!((out.charged, out.received), (u(500_000), u(499_850)));
    assert_eq!(
        replayed.pool(at(3)).map(|o| (o.is_bid, o.open)),
        Some((false, 1_000_000))
    );
}
