//! A FlipStrategy pair's life as `flip_pair_events` rows, worked by hand (EVENTS.md 5.6; SCHEMA.md 4.9): a pair hosted
//! (with a reserved leg, over a position its binding does not name, and three in one Ops stream), amended, relocated
//! in its own version, moved into a newer version by a flip and by a relocation, set again in an older version, and
//! cancelled (by `Cancelled` logs, by an Ops stream of CANCEL ops, and with a leg emptied before its transaction); a
//! `PairSet` or `PairCancelled` that fails its checks writes no row. Market 1 charges 300 ppm; P1 is P = 1, P2 is
//! P = 2; S is the strategy of clone C, whose owner is O.

use alloy_primitives::U256;

use super::logs::*;
use super::market::config;
use super::ops::{cancel, k, place, stream};
use super::pairs::{ask, bid, fill, hosted, pair};
use super::periphery::kinds;
use super::periphery_logs::*;
use super::pool::{P1, P2};
use super::scenario_a::{clone, listed_with_clone, owner, step, strategy};
use crate::protocol::ids::{MarketId, Pos, Tick, VersionNo};
use crate::state::rows::{AnomalyKind, FlipPairEventRow, PairEventKind};

/// The row of pair `id`'s log at `log_index` in the next block's one transaction: its kind, the pair word `p` and the
/// legs' amounts.
fn row(
    chain: &Chain,
    log_index: u32,
    (id, kind): (u32, PairEventKind),
    p: Pair,
    (bid_amount, ask_amount): (u64, u64),
) -> FlipPairEventRow {
    let (number, time) = chain.next();
    FlipPairEventRow {
        block_number: number,
        log_index,
        block_time: time,
        tx_hash: Chain::tx(number, 0),
        strategy: strategy(),
        clone: clone(),
        owner: owner(),
        pair_id: id,
        kind,
        market_id: MarketId(p.market),
        version: VersionNo(p.version),
        bid_pos: Pos(p.bid_pos),
        ask_pos: Pos(p.ask_pos),
        bid_tick: Tick(p.bid_tick),
        ask_tick: Tick(p.ask_tick),
        bid_amount: U256::from(bid_amount),
        ask_amount: U256::from(ask_amount),
    }
}

/// Version 2 of market 1 made current by a fee change to 500 ppm.
fn version_two(chain: &mut Chain) {
    let fee = Config {
        fee_ppm: 500,
        ..config(1, 2)
    };
    step(chain, vec![by(book(), market_config_set(1, 2, fee.word()))]);
}

fn v2(word: Word) -> Word {
    Word { version: 2, ..word }
}

/// Spec: EVENTS 5.6 (a `PairSet` whose pair id is not live in the strategy before it: kind hosted; each leg's amount
/// is its `open` right after the log, the clone's live record that the pair's binding names on that side at that tick
/// in the log's version, 0 for an empty or reserved leg; a pair log binds only a record a `Placed` of its transaction
/// created), SCHEMA 4.9 (the row: the strategy, its clone and owner, the pair, its word, the amounts)
#[test]
fn a_hosted_pair_holds_its_legs_after_its_pair_set() {
    let mut chain = listed_with_clone();
    let expected = row(
        &chain,
        2,
        (1, PairEventKind::Hosted),
        pair(1, 2, 1),
        (2_000_000, 2_000_000),
    );
    let out = step(
        &mut chain,
        vec![
            by(book(), placed(clone(), bid(2_000_000, 1).word())),
            by(book(), placed(clone(), ask(2_000_000, 2).word())),
            by(strategy(), pair_set(1, pair(1, 2, 1))),
        ],
    );
    assert_eq!(out.rows.flip_pair_events, vec![expected]);

    // Pair 2: its bid rested with it, its ask reserved (nothing rests at position 4).
    let expected = row(
        &chain,
        1,
        (2, PairEventKind::Hosted),
        pair(3, 4, 1),
        (1_000_000, 0),
    );
    let out = step(
        &mut chain,
        vec![
            by(book(), placed(clone(), bid(1_000_000, 3).word())),
            by(strategy(), pair_set(2, pair(3, 4, 1))),
        ],
    );
    assert_eq!(out.rows.flip_pair_events, vec![expected]);

    // Pair 3: position 5 holds C's bid of a transaction before, which no pair log binds, so its bid leg is empty.
    step(
        &mut chain,
        vec![by(book(), placed(clone(), bid(1_000_000, 5).word()))],
    );
    let expected = row(
        &chain,
        1,
        (3, PairEventKind::Hosted),
        pair(5, 6, 1),
        (0, 3_000_000),
    );
    let out = step(
        &mut chain,
        vec![
            by(book(), placed(clone(), ask(3_000_000, 6).word())),
            by(strategy(), pair_set(3, pair(5, 6, 1))),
        ],
    );
    assert_eq!(out.rows.flip_pair_events, vec![expected]);
}

/// Three pairs hosted as one Ops stream of C's (FlipStrategy's `hostPairs` as Stream operations), each `PairSet` after
/// the Ops log: pair 1 at positions 1 and 2 (1,000,000 each), pair 2 at 3 and 4 (2,000,000 and 3,000,000), pair 3 at
/// 5 and 6 (4,000,000 and a reserved ask). The block's rows.
fn streamed(chain: &mut Chain) -> Vec<FlipPairEventRow> {
    let ops = stream(
        &[k()],
        &[
            place(0, P1, true, 1_000_000, 1),
            place(0, P2, false, 1_000_000, 2),
            place(0, P1, true, 2_000_000, 3),
            place(0, P2, false, 3_000_000, 4),
            place(0, P1, true, 4_000_000, 5),
        ],
    );
    let out = step(
        chain,
        vec![
            by(book(), super::logs::ops(clone(), &ops)),
            by(strategy(), pair_set(1, pair(1, 2, 1))),
            by(strategy(), pair_set(2, pair(3, 4, 1))),
            by(strategy(), pair_set(3, pair(5, 6, 1))),
        ],
    );
    out.rows.flip_pair_events
}

/// Spec: EVENTS 5.6 (each `PairSet` binds the records an Ops PLACE of its transaction created, which it finds on the
/// list of placed records; hosted, each leg's `open` after the log, 0 for the reserved one), 4.10 (an Ops PLACE as the
/// `Placed` it mirrors)
#[test]
fn a_stream_hosts_three_pairs() {
    let mut chain = listed_with_clone();
    let hosted = PairEventKind::Hosted;
    let expected = vec![
        row(
            &chain,
            1,
            (1, hosted),
            pair(1, 2, 1),
            (1_000_000, 1_000_000),
        ),
        row(
            &chain,
            2,
            (2, hosted),
            pair(3, 4, 1),
            (2_000_000, 3_000_000),
        ),
        row(&chain, 3, (3, hosted), pair(5, 6, 1), (4_000_000, 0)),
    ];
    assert_eq!(streamed(&mut chain), expected);
}

/// Spec: EVENTS 5.6 (a `PairSet` of a live pair in the pair's own version: kind updated, as `amendPair` logs it after
/// modifying its legs; the amounts after the log: the bid modified to 3,000,000 at its tick, the ask modified to
/// 2,500,000 and moved to P2 + 1, the word's new ask tick)
#[test]
fn an_amended_pair_is_updated() {
    let mut chain = hosted();
    let amended = Pair {
        ask_tick: P2 + 1,
        ..pair(1, 2, 1)
    };
    let expected = row(
        &chain,
        2,
        (1, PairEventKind::Updated),
        amended,
        (3_000_000, 2_500_000),
    );
    let moved_ask = Word {
        tick: P2 + 1,
        old_tick: P2,
        ..ask(2_500_000, 2)
    };
    let out = step(
        &mut chain,
        vec![
            by(
                book(),
                modified(clone(), bid(3_000_000, 1).same_tick().word()),
            ),
            by(book(), modified(clone(), moved_ask.word())),
            by(strategy(), pair_set(1, amended)),
        ],
    );
    assert_eq!(out.rows.flip_pair_events, vec![expected]);
}

/// Spec: EVENTS 5.6 (`relocatePair` of a pair in the current version logs its `PairSet` before the flip that rests its
/// legs: kind updated, the amounts right after the log, the bid's open less Bob's 500,000 and the ask's new position
/// still empty)
#[test]
fn a_pair_relocated_in_its_version_is_updated() {
    let mut chain = listed_with_clone();
    step(
        &mut chain,
        vec![
            by(book(), placed(clone(), bid(2_000_000, 1).word())),
            by(strategy(), pair_set(1, pair(1, 2, 1))),
        ],
    );
    fill(&mut chain, (1, 1), true, 500_000);
    let expected = row(
        &chain,
        0,
        (1, PairEventKind::Updated),
        pair(1, 5, 1),
        (1_500_000, 0),
    );
    let out = step(&mut chain, vec![by(strategy(), pair_set(1, pair(1, 5, 1)))]);
    assert_eq!(out.rows.flip_pair_events, vec![expected]);
}

/// Spec: EVENTS 5.6 (a `PairSet` whose version is newer than the live pair's: kind moved; a flip's move logs it after
/// cancelling both legs in version 1, resting them in version 2 and logging the bid it grew, so the amounts are the
/// version 2 legs': the bid 2,000,000 + 2,000,000 / P1 and the ask's open 1,000,000)
#[test]
fn a_flips_move_is_moved() {
    let mut chain = hosted();
    version_two(&mut chain);
    fill(&mut chain, (2, 1), false, 1_000_000);
    let expected = row(
        &chain,
        5,
        (1, PairEventKind::Moved),
        pair(1, 2, 2),
        (4_000_000, 1_000_000),
    );
    let out = step(
        &mut chain,
        vec![
            by(book(), cancelled(clone(), bid(2_000_000, 1).word())),
            by(book(), cancelled(clone(), ask(1_000_000, 2).word())),
            by(book(), placed(clone(), v2(ask(1_000_000, 2)).word())),
            by(book(), placed(clone(), v2(bid(4_000_000, 1)).word())),
            by(
                strategy(),
                flipped(
                    bob(),
                    1,
                    Leg {
                        tick: P1,
                        is_bid: true,
                        stored: 4_000_000,
                        pos: 1,
                        market: 1,
                        version: 2,
                        from_version: 1,
                    },
                ),
            ),
            by(strategy(), pair_set(1, pair(1, 2, 2))),
        ],
    );
    assert_eq!(out.rows.flip_pair_events, vec![expected]);
}

/// Spec: EVENTS 5.6 (`relocatePair` of an older version's pair moves it whatever its fills: both legs cancelled in
/// version 1 and rested in version 2 at the new positions 3 and 4, then the `PairSet`, which binds them: kind moved,
/// both legs' 2,000,000)
#[test]
fn a_pair_relocated_from_an_older_version_is_moved() {
    let mut chain = hosted();
    version_two(&mut chain);
    let expected = row(
        &chain,
        4,
        (1, PairEventKind::Moved),
        pair(3, 4, 2),
        (2_000_000, 2_000_000),
    );
    let out = step(
        &mut chain,
        vec![
            by(book(), cancelled(clone(), bid(2_000_000, 1).word())),
            by(book(), cancelled(clone(), ask(2_000_000, 2).word())),
            by(book(), placed(clone(), v2(ask(2_000_000, 4)).word())),
            by(book(), placed(clone(), v2(bid(2_000_000, 3)).word())),
            by(strategy(), pair_set(1, pair(3, 4, 2))),
        ],
    );
    assert_eq!(out.rows.flip_pair_events, vec![expected]);
}

/// Spec: EVENTS 5.6 (a `PairSet` of a live pair whose version is not newer than the one it lives in: kind updated,
/// whichever version it names; the pair relocated into version 2 at positions 3 and 4, then a `PairSet` naming version
/// 1 at positions 1 and 2, which the pair's bindings still name but whose records its move cancelled: both legs empty)
#[test]
fn a_pair_set_naming_an_older_version_is_updated() {
    let mut chain = hosted();
    version_two(&mut chain);
    step(
        &mut chain,
        vec![
            by(book(), cancelled(clone(), bid(2_000_000, 1).word())),
            by(book(), cancelled(clone(), ask(2_000_000, 2).word())),
            by(book(), placed(clone(), v2(ask(2_000_000, 4)).word())),
            by(book(), placed(clone(), v2(bid(2_000_000, 3)).word())),
            by(strategy(), pair_set(1, pair(3, 4, 2))),
        ],
    );
    let expected = row(
        &chain,
        0,
        (1, PairEventKind::Updated),
        pair(1, 2, 1),
        (0, 0),
    );
    let out = step(&mut chain, vec![by(strategy(), pair_set(1, pair(1, 2, 1)))]);
    assert_eq!(out.rows.flip_pair_events, vec![expected]);
}

/// Spec: EVENTS 5.6 (a `PairCancelled`: kind cancelled; each leg's amount is its `open` just before its `Cancelled` in
/// the same transaction, which the transaction's list of ended records keeps, 0 when the leg was empty: a leg cancelled
/// in an earlier transaction, a leg filled whole and claimed, a record at a position not bound to the pair)
#[test]
fn a_cancelled_pair_holds_its_legs_before_their_cancels() {
    let mut chain = hosted();
    let expected = row(
        &chain,
        2,
        (1, PairEventKind::Cancelled),
        pair(1, 2, 1),
        (2_000_000, 2_000_000),
    );
    let out = step(
        &mut chain,
        vec![
            by(book(), cancelled(clone(), bid(2_000_000, 1).word())),
            by(book(), cancelled(clone(), ask(2_000_000, 2).word())),
            by(strategy(), pair_cancelled(1, pair(1, 2, 1))),
        ],
    );
    assert_eq!(out.rows.flip_pair_events, vec![expected]);

    // The bid cancelled a transaction before the pair's, the ask filled whole and claimed: both legs empty.
    let mut chain = hosted();
    fill(&mut chain, (2, 1), false, 2_000_000);
    step(
        &mut chain,
        vec![
            by(book(), cancelled(clone(), bid(2_000_000, 1).word())),
            by(
                book(),
                claimed(clone(), ask(2_000_000, 2).word(), U256::from(4_000_000)),
            ),
        ],
    );
    let expected = row(
        &chain,
        0,
        (1, PairEventKind::Cancelled),
        pair(1, 2, 1),
        (0, 0),
    );
    let out = step(
        &mut chain,
        vec![by(strategy(), pair_cancelled(1, pair(1, 2, 1)))],
    );
    assert_eq!(out.rows.flip_pair_events, vec![expected]);

    // Position 2 holds C's ask of a transaction before the pair's, which the pair's PairSet did not bind (its ask
    // reserved there): that ask's cancel in the pair's transaction ends no leg of the pair.
    let mut chain = listed_with_clone();
    step(
        &mut chain,
        vec![by(book(), placed(clone(), ask(1_000_000, 2).word()))],
    );
    step(
        &mut chain,
        vec![
            by(book(), placed(clone(), bid(2_000_000, 1).word())),
            by(strategy(), pair_set(1, pair(1, 2, 1))),
        ],
    );
    let expected = row(
        &chain,
        2,
        (1, PairEventKind::Cancelled),
        pair(1, 2, 1),
        (2_000_000, 0),
    );
    let out = step(
        &mut chain,
        vec![
            by(book(), cancelled(clone(), bid(2_000_000, 1).word())),
            by(book(), cancelled(clone(), ask(1_000_000, 2).word())),
            by(strategy(), pair_cancelled(1, pair(1, 2, 1))),
        ],
    );
    assert_eq!(out.rows.flip_pair_events, vec![expected]);
}

/// Spec: EVENTS 5.6 (`cancelPairs` under `Internal` for three pairs as one Ops stream of CANCEL ops, each
/// `PairCancelled` after the Ops log: each leg's amount its `open` just before its Ops CANCEL, which settles Bob's
/// 500,000 of pair 2's ask as the leg's own claim row, not this row's; pair 3's reserved ask 0), 4.10 (an Ops CANCEL
/// as the `Cancelled` it mirrors)
#[test]
fn a_stream_cancels_three_pairs() {
    let mut chain = listed_with_clone();
    streamed(&mut chain);
    fill(&mut chain, (4, 1), false, 500_000);
    let cancelled = PairEventKind::Cancelled;
    let expected = vec![
        row(
            &chain,
            1,
            (1, cancelled),
            pair(1, 2, 1),
            (1_000_000, 1_000_000),
        ),
        row(
            &chain,
            2,
            (2, cancelled),
            pair(3, 4, 1),
            (2_000_000, 2_500_000),
        ),
        row(&chain, 3, (3, cancelled), pair(5, 6, 1), (4_000_000, 0)),
    ];
    let ops = stream(
        &[k()],
        &[
            cancel(0, 1),
            cancel(0, 2),
            cancel(0, 3),
            cancel(0, 4),
            cancel(0, 5),
        ],
    );
    let out = step(
        &mut chain,
        vec![
            by(book(), super::logs::ops(clone(), &ops)),
            by(strategy(), pair_cancelled(1, pair(1, 2, 1))),
            by(strategy(), pair_cancelled(2, pair(3, 4, 1))),
            by(strategy(), pair_cancelled(3, pair(5, 6, 1))),
        ],
    );
    assert_eq!(out.rows.flip_pair_events, expected);
}

/// Spec: EVENTS 5.6 (a `PairSet` or `PairCancelled` that fails its checks is an anomaly: no row), 1.5
#[test]
fn a_pair_log_that_fails_its_checks_writes_no_row() {
    let mut chain = hosted();
    let crossed = Pair {
        bid_tick: P2,
        ask_tick: P1,
        ..pair(1, 2, 1)
    };
    let out = chain
        .block_from(&[vec![
            by(strategy(), pair_set(1, crossed)),
            by(strategy(), pair_cancelled(2, pair(1, 2, 1))),
            by(strategy(), pair_cancelled(1, pair(1, 3, 1))),
        ]])
        .unwrap();
    assert_eq!(
        kinds(&out.rows.anomalies),
        vec![AnomalyKind::PairMismatch; 3]
    );
    assert_eq!(out.rows.flip_pair_events, vec![]);
}
