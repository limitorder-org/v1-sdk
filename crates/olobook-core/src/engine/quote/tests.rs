//! Takes built on OLO_INDEXING 6's worked market (6/6 decimals, 50 ppm, an ask and a bid of 5e12, q 4, at P 2.34567 and
//! 2.34467), held to OLO_ROUTER's recipes ("checked to the wei by `test_recipes`") and OLO_INDEXING 6's table.

mod app;
mod backups;
mod better;
mod bounds;
mod dust;
mod flips;
mod picks;
mod speed;
mod subsets;

use alloy_primitives::U256;

use super::*;
use crate::derived::fixtures::{clone, owner, with_clone};
use crate::engine::fixtures::*;
use crate::protocol::params::mode;
use crate::state::test_support::logs::*;

fn u(v: u64) -> U256 {
    U256::from(v)
}

fn request(fixed: Fixed) -> TakeRequest {
    let mut req = TakeRequest::new(MarketId(1), fixed, None);
    req.fok = true;
    req
}

fn sent(q: &TakeQuote) -> (U256, U256, U256, U256) {
    (
        q.params.amount,
        q.params.max_left,
        q.outcome.base,
        q.outcome.quote_amount,
    )
}

/// Spec: OLO_ROUTER "How an SDK builds a swap" (recipes: "exact in, sell 1,111,000 B | sell, base mode, E = 1,110,000,
/// FOK maxLeft 0 | charged 1,110,000 B; 2,602,452 Q received"; "exact out, buy exactly 1,111,000 B | buy, base mode, B'
/// = 1,120,000, FOK maxLeft 9,000 | charged 2,627,283 Q; 1,120,000 B received"); BACKEND_API 3.2 (unsold base X − A;
/// extra base A − X)
#[test]
fn base_mode_recipes() {
    let chain = worked();
    let view = Overlay::new(&chain.state);
    let sell = quote(&view, &request(Fixed::BaseIn(u(1_111_000)))).unwrap();
    assert_eq!(
        sent(&sell),
        (u(1_110_000), U256::ZERO, u(1_110_000), u(2_602_452))
    );
    assert_eq!(
        (sell.residual, sell.complete, sell.params.mode),
        (u(1_000), true, mode::FOK)
    );
    let buy = quote(&view, &request(Fixed::BaseOut(u(1_111_000)))).unwrap();
    assert_eq!(
        sent(&buy),
        (u(1_120_000), u(9_000), u(1_120_000), u(2_627_283))
    );
    assert_eq!(buy.residual, u(9_000));
    assert_eq!(buy.list.encode().unwrap(), hex_list(&[(1, ASK)]));
}

/// Spec: OLO_ROUTER "How an SDK builds a swap" (recipes: "exact in, spend 1,111,000 Q | buy, quote mode, 1,111,000, FOK
/// maxLeft 23,458 (the ask's stop bound) | charged 1,102,521 Q (the paid fixed point); 470,000 B received"; "exact out,
/// receive 1,111,000 Q | sell, quote mode, 1,134,447 (it sells as A' = 1,125,386 does), FOK maxLeft 23,447 (the bid's
/// stop bound) | charged 480,000 B; 1,125,384 Q received"); OLO_INDEXING 6 (the stop bounds; A_w)
#[test]
fn quote_mode_recipes() {
    let chain = worked();
    let view = Overlay::new(&chain.state);
    let buy = quote(&view, &request(Fixed::QuoteIn(u(1_111_000)))).unwrap();
    assert_eq!(
        sent(&buy),
        (u(1_111_000), u(23_458), u(470_000), u(1_102_521))
    );
    assert_eq!(buy.params.mode, mode::QUOTE | mode::FOK);
    // The unspent quote: 1,111,000 − 1,102,521.
    assert_eq!(buy.residual, u(8_479));
    let sell = quote(&view, &request(Fixed::QuoteOut(u(1_111_000)))).unwrap();
    assert_eq!(
        sent(&sell),
        (u(1_134_447), u(23_447), u(480_000), u(1_125_384))
    );
    // The extra quote: 1,125,384 − 1,111,000.
    assert_eq!(sell.residual, u(14_384));
}

/// Spec: OLO_INDEXING 6 ("Absorbers: after the order a request stops in, list eligible orders of a smaller q ... Keep
/// one only if it lowers the residual"; worked: "with a q-0 ask of 5,000 at tick 34,334,568 listed after the q-4 ask, a
/// buy of 1,111,000 base fills exactly (1,111,000, 2,606,171)")
#[test]
fn an_absorber_takes_the_residual() {
    let mut chain = worked();
    rest(&mut chain, alice(), ASK + 1, false, u(5_000), 3);
    let view = Overlay::new(&chain.state);
    let buy = quote(&view, &request(Fixed::BaseOut(u(1_111_000)))).unwrap();
    assert_eq!(
        sent(&buy),
        (u(1_111_000), U256::ZERO, u(1_111_000), u(2_606_171))
    );
    assert_eq!(buy.residual, U256::ZERO);
    assert_eq!(
        buy.list.encode().unwrap(),
        hex_list(&[(1, ASK), (3, ASK + 1)])
    );
    // Without absorbers the coarse unit leaves 9,000 over; the finer ask is no backup either: the q-4 ask's own base
    // left past the quote covers the backups' need (as `BackupPolicy` counts it).
    let mut plain = request(Fixed::BaseOut(u(1_111_000)));
    plain.absorbers = None;
    let q = quote(&view, &plain).unwrap();
    assert_eq!((q.params.amount, q.residual), (u(1_120_000), u(9_000)));
    assert_eq!(q.list.encode().unwrap(), hex_list(&[(1, ASK)]));
}

/// Spec: OLO_INDEXING 6 ("Leave the taker's own orders out to avoid self-trades"; an entry's tick within the taker's
/// limit); TRANSACTIONS 3 ("Every list entry names a tick within the confirmed limitTick"); OLO_INDEXING 6 (a request
/// with nothing executable is refused)
#[test]
fn own_orders_and_orders_past_the_limit_are_left_out() {
    let mut chain = worked();
    rest(&mut chain, alice(), ASK - 5, false, u(10_000), 3);
    let view = Overlay::new(&chain.state);
    let mut req = request(Fixed::BaseIn(u(10_000)));
    req.fixed = Fixed::BaseOut(u(10_000));
    let q = quote(&view, &req).unwrap();
    assert_eq!(q.list.encode().unwrap()[3..7], 3u32.to_be_bytes());
    req.exclude.insert(alice());
    let q = quote(&view, &req).unwrap();
    assert_eq!(q.list.encode().unwrap()[3..7], 1u32.to_be_bytes());
    req.limit_tick = Some(Tick(ASK - 1));
    assert_eq!(quote(&view, &req), Err(EngineError::NothingExecutable));
}

/// `chain` with version 2 of market 1, its fee `fee_ppm` and its makers' share `maker_bps`, and Bob's ask of `amount`
/// at the worked ask's tick in it.
fn with_version_2(chain: &mut Chain, fee_ppm: u32, maker_bps: u32, amount: u64) {
    let v2 = Config {
        version: 2,
        maker_bps,
        ..crate::derived::fixtures::market_config(1, 1, 2, fee_ppm)
    };
    chain.ok(&[vec![market_config_set(1, 2, v2.word())]]);
    let ask = maker_word(ASK, false, u(amount), 1, 2);
    chain.ok(&[vec![placed(bob(), ask)]]);
}

/// Spec: BACKEND_API 3.4 ("One version": the take that fills more of the request's amount, dust aside, unless it gives
/// no more than the other; then the one that gives more for what it pays, then the higher version); OLO_INDEXING 6 (a
/// take fills one version, at its own fee)
#[test]
fn the_version_that_fills_most_then_gives_most_then_the_higher() {
    let version_of = |chain: &Chain, amount: u64| {
        let view = Overlay::new(&chain.state);
        quote(&view, &request(Fixed::BaseOut(u(amount)))).map(|q| q.version)
    };
    // Version 2 at twice version 1's 50 ppm, an ask of 2,000,000 at the same tick: both fill 1,500,000, and version 1
    // for less.
    let mut dearer = worked();
    with_version_2(&mut dearer, 100, 5_000, 2_000_000);
    assert_eq!(version_of(&dearer, 1_500_000), Ok(VersionNo(1)));
    // At the same fee and another share of it to its makers, the two pay alike: the higher version.
    let mut alike = worked();
    with_version_2(&mut alike, 50, 6_000, 2_000_000);
    assert_eq!(version_of(&alike, 1_500_000), Ok(VersionNo(2)));
    // 3,000,000 base: only version 1's ask holds it.
    assert_eq!(version_of(&alike, 3_000_000), Ok(VersionNo(1)));
}

/// Spec: OLO_INDEXING 6 ("Backups: list more orders than needed after the ones the quote fills, in case the front
/// ones move"; an exact output the book cannot meet is refused); the engine's own rule (`BackupPolicy::default()`:
/// cover 1 × the base the picks take, at most 16, 1% past the worst fill; a partly taken order's own base counts first)
#[test]
fn backups_follow_and_an_unmet_output_is_refused() {
    let mut chain = market(50);
    rest(&mut chain, bob(), ASK, false, u(1_000_000), 1);
    rest(&mut chain, alice(), ASK + 100, false, u(1_000_000), 2);
    rest(&mut chain, alice(), ASK + 900_000, false, u(1_000_000), 3);
    let view = Overlay::new(&chain.state);
    // 1,000,000 base takes position 1 whole: the need is 1,000,000. Position 2 (0.04% past the worst fill) covers it;
    // position 3, a decade up, is past 1%.
    let q = quote(&view, &request(Fixed::BaseOut(u(1_000_000)))).unwrap();
    assert_eq!(
        q.list.encode().unwrap(),
        hex_list(&[(1, ASK), (2, ASK + 100)])
    );
    assert_eq!(
        quote(&view, &request(Fixed::BaseOut(u(3_000_001)))),
        Err(EngineError::Incomplete)
    );
}

/// Spec: OLO_INDEXING 6 ("Backups: list more orders than needed after the ones the quote fills"); the engine's own
/// rule (`BackupPolicy::default()`: at most 16 orders, even when they cover less than the picks take)
#[test]
fn at_most_sixteen_backups_are_listed() {
    let mut chain = market(50);
    rest(&mut chain, bob(), ASK, false, u(17_000_000), 1);
    for i in 1..=17u32 {
        rest(&mut chain, alice(), ASK + i, false, u(100_000), i + 1);
    }
    let view = Overlay::new(&chain.state);
    // Position 1 fills the request whole; seventeen asks of 100,000 follow, a cover of 1,700,000 < 17,000,000, so the
    // count ends the backups: positions 2 to 17, not 18.
    let q = quote(&view, &request(Fixed::BaseOut(u(17_000_000)))).unwrap();
    let want: Vec<(u32, u32)> = std::iter::once((1, ASK))
        .chain((1..=16u32).map(|i| (i + 1, ASK + i)))
        .collect();
    assert_eq!(q.list.encode().unwrap(), hex_list(&want));
}

/// Spec: OLO_INDEXING 6 ("Backups: list more orders than needed after the ones the quote fills"), 2 (a pool word's
/// owner field: the maker's whole address, a clone's for its order); the engine's own rule (at most a share of the
/// cover from one maker, the cap per maker address; each backup counted toward its maker's share, one past its cap
/// skipped)
#[test]
fn a_backup_makers_share_is_counted_per_maker_address() {
    let mut chain = market(50);
    with_clone(&mut chain);
    rest(&mut chain, bob(), ASK, false, u(1_000_000), 1);
    rest(&mut chain, clone(), ASK + 1, false, u(1_000_000), 2);
    rest(&mut chain, owner(), ASK + 2, false, u(1_000_000), 3);
    rest(&mut chain, alice(), ASK + 3, false, u(1_000_000), 4);
    let view = Overlay::new(&chain.state);
    let mut req = request(Fixed::BaseOut(u(1_000_000)));
    req.backups.maker_share = (1, 2);
    // Position 1 fills the request whole: a cover of 1,000,000, at most 500,000 of it from one maker. The clone's ask
    // gives 500,000, its owner's own ask (another maker address) the other 500,000; Alice's is not needed.
    let q = quote(&view, &req).unwrap();
    assert_eq!(
        q.list.encode().unwrap(),
        hex_list(&[(1, ASK), (2, ASK + 1), (3, ASK + 2)])
    );
}

fn hex_list(entries: &[(u32, u32)]) -> Vec<u8> {
    TakeList::pool(
        entries
            .iter()
            .map(|&(pos, tick)| crate::protocol::take_list::PoolEntry {
                pos: crate::protocol::Pos(pos),
                tick,
            }),
    )
    .unwrap()
    .encode()
    .unwrap()
}

/// Spec: BACKEND_API 3.3 (`maxFlips`, 0 to 64), 1.5 (one above it is refused by its name): never cut to 64 in silence,
/// whichever way the take is asked for
#[test]
fn a_quote_that_allows_more_flips_than_a_take_carries_is_refused() {
    let chain = worked();
    let view = Overlay::new(&chain.state);
    let of = |max_flips| TakeRequest {
        max_flips,
        ..request(Fixed::BaseIn(u(1_111_000)))
    };
    let one = VersionNo(1);
    for asked in [quote(&view, &of(64)), quote_version(&view, &of(64), one)] {
        assert!(asked.is_ok());
    }
    let refused = Err(EngineError::TooManyFlips(65));
    assert_eq!(quote(&view, &of(65)), refused);
    assert_eq!(quote_version(&view, &of(65), one), refused);
    assert_eq!(quote_by_price(&view, &of(65), one), refused);
}
