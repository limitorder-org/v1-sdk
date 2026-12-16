//! A FlipStrategy's pairs, worked by hand (EVENTS.md 5.6; ALGORITHMS.md 11.4): a pair hosted with its legs, which its
//! PairSet binds; PairSet's checks; a flip into each leg, the second a round trip; Flipped's checks; `grown_by` against
//! the open the flip replaced; a move into a newer version, its Flipped before its PairSet and its `grown_by` against
//! the leg it cancelled, or 0 where no order is the pair's; a pair cancelled, its counts retired. Market 1 charges
//! 300 ppm; P1 is P = 1, P2 is P = 2; S is the strategy of clone C.

use alloy_primitives::U256;

use super::logs::*;
use super::market::config;
use super::periphery::kinds;
use super::periphery_logs::*;
use super::pool::{P1, P2};
use super::scenario_a::{clone, listed_with_clone, step, strategy};
use crate::protocol::ids::{MarketId, Pos, Tick, VersionNo};
use crate::state::apply::BlockOutput;
use crate::state::rows::AnomalyKind;
use crate::state::types::FlipPair;

fn u(n: u64) -> U256 {
    U256::from(n)
}

/// A pair word of market 1, its bid at P1 and its ask at P2.
pub(super) fn pair(bid_pos: u32, ask_pos: u32, version: u16) -> Pair {
    Pair {
        bid_pos,
        ask_pos,
        bid_tick: P1,
        ask_tick: P2,
        market: 1,
        version,
    }
}

/// A `Flipped` leg of market 1, a bid at P1 or an ask at P2.
fn leg(is_bid: bool, stored: u64, pos: u32, (version, from_version): (u16, u16)) -> Leg {
    Leg {
        tick: if is_bid { P1 } else { P2 },
        is_bid,
        stored,
        pos,
        market: 1,
        version,
        from_version,
    }
}

pub(super) fn bid(amount: u64, pos: u32) -> Word {
    Word::new(P1, true, amount, pos)
}

pub(super) fn ask(amount: u64, pos: u32) -> Word {
    Word::new(P2, false, amount, pos)
}

/// Pair 1 hosted: a bid of 2,000,000 at P1 in position 1 and an ask of 2,000,000 at P2 in position 2, both placed in
/// the PairSet's transaction.
pub(super) fn hosted() -> Chain {
    let mut chain = listed_with_clone();
    step(
        &mut chain,
        vec![
            by(book(), placed(clone(), bid(2_000_000, 1).word())),
            by(book(), placed(clone(), ask(2_000_000, 2).word())),
            by(strategy(), pair_set(1, pair(1, 2, 1))),
        ],
    );
    chain
}

/// Bob's take of `amount` of C's order at `pos` in `version`: a sell into the bid at P1, a buy of the ask at P2.
pub(super) fn fill(chain: &mut Chain, (pos, version): (u32, u16), bid: bool, amount: u32) {
    let quote = if bid {
        u64::from(amount)
    } else {
        2 * u64::from(amount)
    };
    let take = TakeEv {
        key: market_key(1, version),
        taker: bob(),
        buy: !bid,
        count: 1,
        base: u64::from(amount),
        quote,
        fee: quote * 300 / 1_000_000,
        fills: pool_fills(&[(pos, 0, amount)]),
    };
    step(chain, vec![by(book(), take.ev())]);
}

fn bound(chain: &Chain, version: u16, pos: u32) -> Option<u32> {
    (chain.state.book()).binding((strategy(), MarketId(1), VersionNo(version), Pos(pos)))
}

fn counts(chain: &Chain, pair_id: u32) -> Option<(u64, u64)> {
    (chain.state.book())
        .flip_pair((strategy(), pair_id))
        .map(|p| (p.bid_flips, p.ask_flips))
}

/// Spec: EVENTS 5.6 (PairSet upserts the pair from its word, counts 0; it binds each of its positions holding C's
/// record on the leg's side at the leg's tick that a Placed of its transaction created, which then leaves the list: a
/// record of an earlier transaction, or of the other side, stays unbound, and a record bound once is not bound again)
#[test]
fn a_pair_set_binds_the_legs_placed_with_it() {
    let mut chain = hosted();
    let p = *chain.state.book().flip_pair((strategy(), 1)).unwrap();
    assert_eq!(
        p,
        FlipPair {
            strategy: strategy(),
            pair_id: 1,
            market_id: MarketId(1),
            version: VersionNo(1),
            bid_pos: Pos(1),
            ask_pos: Pos(2),
            bid_tick: Tick(P1),
            ask_tick: Tick(P2),
            bid_flips: 0,
            ask_flips: 0,
        }
    );
    assert_eq!(
        (bound(&chain, 1, 1), bound(&chain, 1, 2)),
        (Some(1), Some(1))
    );
    // Pair 2: position 3's bid was placed a transaction earlier; position 4 holds a bid where the pair's ask is.
    step(
        &mut chain,
        vec![by(book(), placed(clone(), bid(1_000_000, 3).word()))],
    );
    step(
        &mut chain,
        vec![
            by(book(), placed(clone(), bid(1_000_000, 4).word())),
            by(strategy(), pair_set(2, pair(3, 4, 1))),
        ],
    );
    assert_eq!(counts(&chain, 2), Some((0, 0)));
    assert_eq!((bound(&chain, 1, 3), bound(&chain, 1, 4)), (None, None));
    // Pairs 3 and 4 both name position 5's new bid, in one transaction: pair 3 binds it, and it leaves the list.
    step(
        &mut chain,
        vec![
            by(book(), placed(clone(), bid(1_000_000, 5).word())),
            by(strategy(), pair_set(3, pair(5, 6, 1))),
            by(strategy(), pair_set(4, pair(5, 7, 1))),
        ],
    );
    assert_eq!(bound(&chain, 1, 5), Some(3));
}

/// Spec: EVENTS 5.6 (PairSet checks: `bidTick < askTick`, `bidPos ≠ askPos`, the market listed and `version` one of its
/// versions; a failure is a `pair_mismatch` anomaly, the state unchanged)
#[test]
fn a_pair_set_is_checked() {
    let mut chain = hosted();
    let bad = [
        Pair {
            ask_tick: P1,
            ..pair(1, 2, 1)
        },
        Pair {
            bid_tick: P2,
            ask_tick: P1,
            ..pair(1, 2, 1)
        },
        pair(3, 3, 1),
        pair(3, 4, 2),
        Pair {
            market: 2,
            ..pair(3, 4, 1)
        },
    ];
    for word in bad {
        let pairs: Vec<_> = chain.state.book().flip_pairs().map(|(_, p)| *p).collect();
        let out = chain
            .block_from(&[vec![
                by(book(), placed(clone(), bid(1_000_000, 3).word())),
                by(strategy(), pair_set(1, word)),
            ]])
            .unwrap();
        assert_eq!(kinds(&out.rows.anomalies), vec![AnomalyKind::PairMismatch]);
        let after: Vec<_> = chain.state.book().flip_pairs().map(|(_, p)| *p).collect();
        assert_eq!(after, pairs);
        assert_eq!(bound(&chain, 1, 3), None);
        step(
            &mut chain,
            vec![by(book(), cancelled(clone(), bid(1_000_000, 3).word()))],
        );
    }
}

/// The bid filled whole, then its flip: the claim of its 2,000,000 base and the ask's modify from 2,000,000 to
/// 4,000,000, then `Flipped` with `leg`.
fn first_flip(leg: Leg) -> (Chain, BlockOutput) {
    let mut chain = hosted();
    fill(&mut chain, (1, 1), true, 2_000_000);
    let out = chain
        .block_from(&[vec![
            by(
                book(),
                claimed(clone(), bid(2_000_000, 1).word(), u(2_000_000)),
            ),
            by(
                book(),
                modified(clone(), ask(4_000_000, 2).same_tick().word()),
            ),
            by(strategy(), flipped(bob(), 1, leg)),
        ]])
        .unwrap();
    (chain, out)
}

/// Spec: EVENTS 5.6 (Flipped: C's record at the leg's position, on its side at its tick, its open the leg's amount,
/// made or changed by a Placed or Modified of the transaction; a flips row with `grown_by` the amount less the open the
/// last Modified of the record replaced, 0 for a record a Placed made, and `round_trip` when the pair's
/// `min(bid flips, ask flips)` rose;
/// the side's count + 1; the leg's position bound when a Placed of the transaction rested it); ALGORITHMS 11.4 (a
/// round trip is a flip into each leg)
#[test]
fn a_flip_into_each_leg_is_a_round_trip() {
    let (mut chain, out) = first_flip(leg(false, 4_000_000, 2, (1, 1)));
    assert_eq!(kinds(&out.rows.anomalies), vec![]);
    let [f] = out.rows.flips.as_slice() else {
        panic!("one flip");
    };
    assert_eq!(
        (
            f.strategy,
            f.caller,
            f.pair_id,
            f.market_id,
            f.version,
            f.from_version
        ),
        (
            strategy(),
            bob(),
            1,
            MarketId(1),
            VersionNo(1),
            VersionNo(1)
        )
    );
    // The Modified replaced the ask's 2,000,000 open with 4,000,000; min(0, 1) = 0 = min(0, 0).
    assert_eq!(
        (f.leg_pos, f.leg_incarnation, f.leg_tick, f.leg_is_bid),
        (Pos(2), 1, Tick(P2), false)
    );
    assert_eq!(
        (f.leg_amount, f.grown_by, f.round_trip),
        (u(4_000_000), u(2_000_000), false)
    );
    assert_eq!(counts(&chain, 1), Some((0, 1)));

    // The ask filled whole: its proceeds 8,000,000. The bid's position is empty (its record claimed), and Bob's bid
    // takes it: the flip rests the bid leg past it, in position 3, at 3,000,000.
    fill(&mut chain, (2, 1), false, 4_000_000);
    step(
        &mut chain,
        vec![by(
            book(),
            placed(bob(), Word::new(P1, true, 1_000_000, 1).word()),
        )],
    );
    assert_eq!(bound(&chain, 1, 3), None);
    let out = step(
        &mut chain,
        vec![
            by(
                book(),
                claimed(clone(), ask(4_000_000, 2).word(), u(8_000_000)),
            ),
            by(book(), placed(clone(), bid(3_000_000, 3).word())),
            by(
                strategy(),
                flipped(bob(), 1, leg(true, 3_000_000, 3, (1, 1))),
            ),
        ],
    );
    let [f] = out.rows.flips.as_slice() else {
        panic!("one flip");
    };
    // A Placed made the bid's record: grown_by is the whole 3,000,000; min(1, 1) = 1 > 0.
    assert_eq!(
        (f.leg_pos, f.leg_incarnation, f.leg_is_bid, f.leg_amount),
        (Pos(3), 1, true, u(3_000_000))
    );
    assert_eq!((f.grown_by, f.round_trip), (u(3_000_000), true));
    assert_eq!(counts(&chain, 1), Some((1, 1)));
    // The Flipped bound the position it rested the leg in.
    assert_eq!(bound(&chain, 1, 3), Some(1));
}

/// Spec: EVENTS 5.6 (Flipped checks: `1 ≤ fromVersion ≤ version`; `version` the market's current one; the pair live
/// at the leg's tick on the leg's side; C's record at the position on that side and tick, its open the leg's amount;
/// a failure is a `flip_leg_mismatch` anomaly with no row and no count)
#[test]
fn a_flipped_is_checked() {
    // The bid filled whole, then one transaction: its claim, the ask's Modified to `word`, version 2 made the market's
    // current one when `newer`, the Flipped.
    let refused_after = |newer: bool, word: Word, (pair_id, leg): (u32, Leg)| {
        let mut chain = hosted();
        fill(&mut chain, (1, 1), true, 2_000_000);
        let mut tx = vec![
            by(
                book(),
                claimed(clone(), bid(2_000_000, 1).word(), u(2_000_000)),
            ),
            by(book(), modified(clone(), word.word())),
        ];
        if newer {
            let fee = Config {
                fee_ppm: 500,
                ..config(1, 2)
            };
            tx.push(by(book(), market_config_set(1, 2, fee.word())));
        }
        tx.push(by(strategy(), flipped(bob(), pair_id, leg)));
        let out = chain.block_from(&[tx]).unwrap();
        assert_eq!(
            kinds(&out.rows.anomalies),
            vec![AnomalyKind::FlipLegMismatch],
            "{leg:?}"
        );
        assert_eq!(out.rows.flips, vec![], "{leg:?}");
        assert_eq!(counts(&chain, 1), Some((0, 0)), "{leg:?}");
    };
    let grown = ask(4_000_000, 2).same_tick();
    let refused = |flip: (u32, Leg)| refused_after(false, grown, flip);
    let good = leg(false, 4_000_000, 2, (1, 1));
    refused((1, leg(false, 4_000_000, 2, (1, 0))));
    refused((1, leg(false, 4_000_000, 2, (1, 2))));
    refused((1, leg(false, 4_000_000, 2, (2, 1))));
    refused((9, good));
    refused((
        1,
        Leg {
            tick: P2 + 1,
            ..good
        },
    ));
    // On the bid's side at the bid's tick, where the record is an ask.
    refused((
        1,
        Leg {
            tick: P1,
            is_bid: true,
            ..good
        },
    ));
    refused((1, leg(false, 3_000_000, 2, (1, 1))));
    // Version 1 no longer the market's current one when the Flipped is logged, every other check passing.
    refused_after(true, grown, (1, good));
    // The ask moved to P2 + 1 by its Modified: the record is at the leg's tick, the pair's ask is not.
    let moved = Word {
        tick: P2 + 1,
        ..grown
    };
    refused_after(
        false,
        moved,
        (
            1,
            Leg {
                tick: P2 + 1,
                ..good
            },
        ),
    );
}

/// Spec: EVENTS 5.6 (Flipped checks: C's record at the leg's position made or changed by a Placed or Modified of this
/// transaction; the pair live in the leg's market; a failure is a `flip_leg_mismatch` anomaly with no row and no count)
#[test]
fn a_flipped_leg_is_a_record_its_transaction_rested_in_the_pairs_market() {
    // A record no Placed or Modified of the transaction made or changed: the ask as hosted, alone in its transaction.
    let mut chain = hosted();
    let out = chain
        .block_from(&[vec![by(
            strategy(),
            flipped(bob(), 1, leg(false, 2_000_000, 2, (1, 1))),
        )]])
        .unwrap();
    assert_eq!(
        kinds(&out.rows.anomalies),
        vec![AnomalyKind::FlipLegMismatch]
    );
    assert_eq!(counts(&chain, 1), Some((0, 0)));

    // A leg of market 2, listed with version 1 current, where the clone's ask of 4,000,000 at P2 in position 2 was
    // placed in the transaction: every check passes but the pair's market.
    let good = leg(false, 4_000_000, 2, (1, 1));
    let mut chain = hosted();
    step(
        &mut chain,
        vec![by(
            book(),
            market_listed(2, base_token(), quote_token(), config(2, 1).word()),
        )],
    );
    let elsewhere = Word {
        market: 2,
        ..ask(4_000_000, 2)
    };
    let out = chain
        .block_from(&[vec![
            by(book(), placed(clone(), elsewhere.word())),
            by(strategy(), flipped(bob(), 1, Leg { market: 2, ..good })),
        ]])
        .unwrap();
    assert_eq!(
        kinds(&out.rows.anomalies),
        vec![AnomalyKind::FlipLegMismatch]
    );
    assert_eq!(out.rows.flips, vec![]);
}

/// The bid filled whole in its own block, then one transaction: `before` (book logs of Bob's or C's), the bid's claim,
/// `modifies` of the ask, then the `Flipped` of the ask at `stored`.
fn ask_flip(before: Vec<Ev>, modifies: &[u64], stored: u64) -> (Chain, BlockOutput) {
    let mut chain = hosted();
    fill(&mut chain, (1, 1), true, 2_000_000);
    let mut tx: Vec<_> = before.into_iter().map(|ev| by(book(), ev)).collect();
    tx.push(by(
        book(),
        claimed(clone(), bid(2_000_000, 1).word(), u(2_000_000)),
    ));
    for &amount in modifies {
        tx.push(by(
            book(),
            modified(clone(), ask(amount, 2).same_tick().word()),
        ));
    }
    tx.push(by(
        strategy(),
        flipped(bob(), 1, leg(false, stored, 2, (1, 1))),
    ));
    let out = chain.block_from(&[tx]).unwrap();
    (chain, out)
}

/// Spec: EVENTS 5.6 (`grown_by` = the amount less the leg's open just before this flip changed it:
/// the open the last Modified of the record in this transaction replaced, EVENTS 4.9's `o`, so a take of the leg
/// earlier in the transaction is left out; a `Flipped` whose `grown_by` would be 0 or less is a `flip_leg_mismatch`
/// anomaly with no row and no count)
#[test]
fn grown_by_is_against_the_open_the_flip_replaced() {
    // Bob buys 1,000,000 of the ask earlier in the transaction: its open 1,000,000 when the Modified grows it to
    // 3,000,000, so grown_by = 3,000,000 − 1,000,000 (the open when the transaction started was 2,000,000).
    let take = TakeEv {
        key: market_key(1, 1),
        taker: bob(),
        buy: true,
        count: 1,
        base: 1_000_000,
        quote: 2_000_000,
        fee: 600,
        fills: pool_fills(&[(2, 0, 1_000_000)]),
    };
    let (chain, out) = ask_flip(vec![take.ev()], &[3_000_000], 3_000_000);
    assert_eq!(kinds(&out.rows.anomalies), vec![]);
    let [f] = out.rows.flips.as_slice() else {
        panic!("one flip");
    };
    assert_eq!((f.leg_amount, f.grown_by), (u(3_000_000), u(2_000_000)));
    assert_eq!(counts(&chain, 1), Some((0, 1)));

    // Two Modifieds, 2,000,000 to 3,000,000 to 4,000,000: the last replaced 3,000,000.
    let (_, out) = ask_flip(vec![], &[3_000_000, 4_000_000], 4_000_000);
    let [f] = out.rows.flips.as_slice() else {
        panic!("one flip");
    };
    assert_eq!(f.grown_by, u(1_000_000));

    // Grown by 0 (a Modified that keeps 2,000,000) or less (one that shrinks it to 1,500,000): no row, no count.
    for stored in [2_000_000, 1_500_000] {
        let (chain, out) = ask_flip(vec![], &[stored], stored);
        assert_eq!(
            kinds(&out.rows.anomalies),
            vec![AnomalyKind::FlipLegMismatch],
            "{stored}"
        );
        assert_eq!(out.rows.flips, vec![], "{stored}");
        assert_eq!(counts(&chain, 1), Some((0, 0)), "{stored}");
    }
}

/// Spec: EVENTS 5.6 (a move's Flipped, `fromVersion` below `version`, is checked against the pair in `fromVersion`,
/// since the move logs each leg it grew before the PairSet that moves the pair into `version`; that Flipped binds its
/// leg's position in the newer version and the PairSet the other's; the pair keeps its id and counts; `grown_by`
/// against the open of the pair's leg in `fromVersion` just before its Cancelled; the older version's bindings stay)
#[test]
fn a_move_flips_before_its_pair_set() {
    let mut chain = hosted();
    let fee = Config {
        fee_ppm: 500,
        ..config(1, 2)
    };
    step(
        &mut chain,
        vec![by(book(), market_config_set(1, 2, fee.word()))],
    );
    // Half the ask filled in version 1: proceeds 2,000,000.
    fill(&mut chain, (2, 1), false, 1_000_000);
    let v2 = |w: Word| Word { version: 2, ..w };
    // The move: both legs cancelled in version 1, then the ask rested in version 2 at its open 1,000,000 (no bid fill to
    // add), then the bid at 2,000,000 + 2,000,000 / P1 = 4,000,000, grown and logged, then the PairSet.
    let out = step(
        &mut chain,
        vec![
            by(book(), cancelled(clone(), bid(2_000_000, 1).word())),
            by(book(), cancelled(clone(), ask(1_000_000, 2).word())),
            by(book(), placed(clone(), v2(ask(1_000_000, 2)).word())),
            by(book(), placed(clone(), v2(bid(4_000_000, 1)).word())),
            by(
                strategy(),
                flipped(bob(), 1, leg(true, 4_000_000, 1, (2, 1))),
            ),
            by(strategy(), pair_set(1, pair(1, 2, 2))),
        ],
    );
    let [f] = out.rows.flips.as_slice() else {
        panic!("one flip");
    };
    // The bid leg's open in version 1 just before its Cancelled: 2,000,000.
    assert_eq!(
        (f.version, f.from_version, f.leg_pos, f.leg_incarnation),
        (VersionNo(2), VersionNo(1), Pos(1), 1)
    );
    assert_eq!(
        (f.leg_amount, f.grown_by, f.round_trip),
        (u(4_000_000), u(2_000_000), false)
    );
    let p = chain.state.book().flip_pair((strategy(), 1)).unwrap();
    assert_eq!((p.version, p.bid_flips, p.ask_flips), (VersionNo(2), 1, 0));
    assert_eq!(
        (bound(&chain, 2, 1), bound(&chain, 2, 2)),
        (Some(1), Some(1))
    );
    assert_eq!(
        (bound(&chain, 1, 1), bound(&chain, 1, 2)),
        (Some(1), Some(1))
    );
}

/// Pair 1 hosted in version 1, version 2 made current by a fee change, the ask filled whole and claimed in version 1,
/// then a move: `cancel_bid` the bid in version 1, the bid rested in version 2 at 6,000,000 and the ask at 1,000,000,
/// a `Flipped` of each from version 1, then the PairSet.
fn moved(cancel_bid: bool) -> (Chain, BlockOutput) {
    let mut chain = hosted();
    let fee = Config {
        fee_ppm: 500,
        ..config(1, 2)
    };
    step(
        &mut chain,
        vec![by(book(), market_config_set(1, 2, fee.word()))],
    );
    fill(&mut chain, (2, 1), false, 2_000_000);
    step(
        &mut chain,
        vec![by(
            book(),
            claimed(clone(), ask(2_000_000, 2).word(), u(4_000_000)),
        )],
    );
    let v2 = |w: Word| Word { version: 2, ..w };
    let mut tx = Vec::new();
    if cancel_bid {
        tx.push(by(book(), cancelled(clone(), bid(2_000_000, 1).word())));
    }
    tx.extend([
        by(book(), placed(clone(), v2(bid(6_000_000, 1)).word())),
        by(book(), placed(clone(), v2(ask(1_000_000, 2)).word())),
        by(
            strategy(),
            flipped(bob(), 1, leg(true, 6_000_000, 1, (2, 1))),
        ),
        by(
            strategy(),
            flipped(bob(), 1, leg(false, 1_000_000, 2, (2, 1))),
        ),
        by(strategy(), pair_set(1, pair(1, 2, 2))),
    ]);
    let out = chain.block_from(&[tx]).unwrap();
    (chain, out)
}

/// Spec: EVENTS 5.6 (in a move, `before` is the open of the pair's leg on that side in
/// `fromVersion` just before its Cancelled in this transaction, 0 when that side had no live leg there); a leg the
/// move left live in `fromVersion`: EVENTS.md 5.6 gives no `before` for it, a `flip_leg_mismatch` anomaly, no row
#[test]
fn a_moves_grown_by_is_against_the_leg_it_cancelled() {
    let (chain, out) = moved(true);
    assert_eq!(kinds(&out.rows.anomalies), vec![]);
    let [b, a] = out.rows.flips.as_slice() else {
        panic!("two flips");
    };
    // The bid: 6,000,000 less its 2,000,000 open just before its Cancelled; min(1, 0) = 0.
    assert_eq!(
        (b.leg_is_bid, b.grown_by, b.round_trip),
        (true, u(4_000_000), false)
    );
    // The ask: its record claimed in an earlier transaction, no live leg in version 1, so 1,000,000 less 0; min(1, 1).
    assert_eq!(
        (a.leg_is_bid, a.grown_by, a.round_trip),
        (false, u(1_000_000), true)
    );
    assert_eq!(counts(&chain, 1), Some((1, 1)));

    // The bid left live in version 1: its Flipped refused, the ask's written.
    let (chain, out) = moved(false);
    assert_eq!(
        kinds(&out.rows.anomalies),
        vec![AnomalyKind::FlipLegMismatch]
    );
    let [a] = out.rows.flips.as_slice() else {
        panic!("one flip");
    };
    assert_eq!((a.leg_is_bid, a.grown_by), (false, u(1_000_000)));
    assert_eq!(counts(&chain, 1), Some((0, 1)));
}

/// Spec: EVENTS 5.6 (a position bound to a pair holds the pair's leg; any other order there leaves that leg empty; a
/// pair log binds a position only where the strategy rested a leg in the same transaction; in a move, `before` is 0
/// when that side had no live leg in `fromVersion`)
#[test]
fn a_moves_grown_by_counts_no_order_at_a_position_not_bound_to_the_pair() {
    let mut chain = listed_with_clone();
    // The clone's bid of 2,000,000 at P1 in position 1, of no pair; then pair 1's PairSet over positions 1 and 2, with
    // no leg rested in its transaction: it binds neither.
    step(
        &mut chain,
        vec![by(book(), placed(clone(), bid(2_000_000, 1).word()))],
    );
    step(&mut chain, vec![by(strategy(), pair_set(1, pair(1, 2, 1)))]);
    assert_eq!((bound(&chain, 1, 1), bound(&chain, 1, 2)), (None, None));
    let fee = Config {
        fee_ppm: 500,
        ..config(1, 2)
    };
    step(
        &mut chain,
        vec![by(book(), market_config_set(1, 2, fee.word()))],
    );
    // A move resting a bid of 3,000,000 in version 2: the bid in position 1 of version 1 is no leg of the pair, so the
    // pair's bid leg there was empty and the flip grew it by all of 3,000,000.
    let v2 = |w: Word| Word { version: 2, ..w };
    let out = chain
        .block_from(&[vec![
            by(book(), placed(clone(), v2(bid(3_000_000, 1)).word())),
            by(
                strategy(),
                flipped(bob(), 1, leg(true, 3_000_000, 1, (2, 1))),
            ),
            by(strategy(), pair_set(1, pair(1, 2, 2))),
        ]])
        .unwrap();
    assert_eq!(kinds(&out.rows.anomalies), vec![]);
    let [f] = out.rows.flips.as_slice() else {
        panic!("one flip");
    };
    assert_eq!(
        (f.from_version, f.leg_amount, f.grown_by),
        (VersionNo(1), u(3_000_000), u(3_000_000))
    );
    assert_eq!(counts(&chain, 1), Some((1, 0)));
}

/// Spec: EVENTS 5.6 (PairCancelled: the pair live and the word equal to it, else a `pair_mismatch` anomaly; the pair
/// removed, the strategy's `retired_flips += bid flips + ask flips` and `retired_round_trips += min`; its bindings
/// stay)
#[test]
fn a_cancelled_pair_retires_its_counts() {
    let (mut chain, _) = first_flip(leg(false, 4_000_000, 2, (1, 1)));
    fill(&mut chain, (2, 1), false, 4_000_000);
    step(
        &mut chain,
        vec![
            by(
                book(),
                claimed(clone(), ask(4_000_000, 2).word(), u(8_000_000)),
            ),
            by(book(), placed(clone(), bid(3_000_000, 1).word())),
            by(
                strategy(),
                flipped(bob(), 1, leg(true, 3_000_000, 1, (1, 1))),
            ),
        ],
    );
    for (pair_id, word) in [(9, pair(1, 2, 1)), (1, pair(1, 3, 1))] {
        let out = chain
            .block_from(&[vec![by(strategy(), pair_cancelled(pair_id, word))]])
            .unwrap();
        assert_eq!(kinds(&out.rows.anomalies), vec![AnomalyKind::PairMismatch]);
        assert_eq!(counts(&chain, 1), Some((1, 1)));
    }
    step(
        &mut chain,
        vec![
            by(book(), cancelled(clone(), bid(3_000_000, 1).word())),
            by(strategy(), pair_cancelled(1, pair(1, 2, 1))),
        ],
    );
    assert_eq!(counts(&chain, 1), None);
    let s = chain.state.book().strategy(strategy()).unwrap();
    // Flips 1 + 1, round trips min(1, 1).
    assert_eq!((s.retired_flips, s.retired_round_trips), (2, 1));
    assert_eq!(
        (bound(&chain, 1, 1), bound(&chain, 1, 2)),
        (Some(1), Some(1))
    );
}
