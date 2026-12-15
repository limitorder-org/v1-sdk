//! The walk against OLO_INDEXING 3 and 6's worked market: 6/6 decimals, 50 ppm, an ask of 5e12 q 4 at tick 34,334,567
//! (P 2.34567) and a bid of 5e12 q 4 at 34,334,467 (P 2.34467); a unit is 1e4 wei.

use alloy_primitives::U256;

use super::*;
use crate::engine::fixtures::*;
use crate::protocol::VersionNo;
use crate::protocol::params::Tag;
use crate::protocol::take_list::PoolEntry;
use crate::state::test_support::logs::*;

fn u(v: u64) -> U256 {
    U256::from(v)
}

fn tag() -> Tag {
    Tag {
        maker_bps: 5_000,
        fee_ppm: 50,
        version: VersionNo(1),
    }
}

fn key(chain: &Chain) -> U256 {
    chain
        .state
        .book()
        .market(crate::protocol::MarketId(1))
        .unwrap()
        .key
}

fn params(buy: bool, amount: u64, mode_byte: u8, max_left: u64) -> TakeParams {
    TakeParams {
        buy_base: buy,
        amount: u(amount),
        mode: mode_byte,
        max_left: u(max_left),
        router: 0,
        tag: tag(),
    }
}

fn list(entries: &[(u32, u32)]) -> TakeList {
    TakeList::pool(entries.iter().map(|&(pos, tick)| PoolEntry {
        pos: Pos(pos),
        tick,
    }))
    .unwrap()
}

fn walk(chain: &Chain, p: &TakeParams, l: &TakeList) -> Result<TakeOutcome, TakeRefusal> {
    take(&mut Overlay::new(&chain.state), key(chain), p, l)
}

fn amounts(outcome: &TakeOutcome) -> (U256, U256) {
    (outcome.base, outcome.quote_amount)
}

fn ratio(num: u64, den: u64) -> crate::derived::Rational {
    crate::derived::Rational::new(num.into(), den.into()).unwrap()
}

/// Spec: ALGORITHMS 2 (a take's first and last fills' `P(t)`, `quote / base` before the fee, `(quote − fee) / base` for
/// a sell); BACKEND_API 3.4 (a quote's `fills`, each `{ tick, base, quote }`, and `averagePrice`), 3.6
/// (`estimated.averagePrice`); OLO_INDEXING 6 (worked: "sell 1,111,000 base | (1,110,000, 2,602,452); quote
/// 2,602,583, fee 131", the bid at 34,334,467, P 2.34467); API 3.3 (a fill's quote `quoteDown(base, tick)`)
#[test]
fn a_walked_takes_prices_and_fill_amounts_come_from_its_totals_and_fills() {
    let chain = worked();
    let sell = walk(&chain, &params(false, 1_111_000, 0, 0), &list(&[(2, 0)])).unwrap();
    let prices = take_prices(false, &sell).unwrap().unwrap();
    // P(34,334,467): d = 38, m = 234,467, 10^-5.
    let p = ratio(234_467, 100_000);
    assert_eq!((&prices.first, &prices.last), (&p, &p));
    assert_eq!(prices.average, ratio(2_602_583, 1_110_000));
    assert_eq!(prices.average_with_fee, ratio(2_602_452, 1_110_000));
    // Its one fill: 111 units of 10^4 at that tick, floor(1,110,000 × 2.34467) = floor(2,602,583.7).
    let fill = sell.fills[0];
    assert_eq!(
        crate::derived::rebates::fill_amounts(fill.tick, fill.q, fill.units),
        Ok((u(1_110_000), u(2_602_583)))
    );
}

/// Spec: ALGORITHMS 2 (`first_tick` the first fill's, `last_tick` the last's; `(quote + fee) / base` for a buy,
/// `(quote − fee) / base` for a sell); BACKEND_API 3.6 (`averagePrice` null when nothing fills)
#[test]
fn a_takes_prices_name_its_first_and_last_fills_and_its_side() {
    let fill = |tick: u32| SimFill {
        order: OrderKey::Pool((crate::protocol::MarketId(1), VersionNo(1), Pos(1))),
        owner: alice(),
        tick: Tick(tick),
        q: 10,
        units: 100_000_000,
    };
    // Base 2e18 for 5.1e9 quote at fee 2,550,000, filled at $2,500 then $2,600 (18 and 6 decimals: P 2.5e-9, 2.6e-9).
    let take = TakeOutcome {
        base: U256::from(2_000_000_000_000_000_000u64),
        quote: u(5_100_000_000),
        fee: u(2_550_000),
        quote_amount: u(5_102_550_000),
        fills: vec![fill(26_250_000), fill(26_260_000)],
    };
    let e18 = 1_000_000_000_000_000_000u64;
    let buy = take_prices(true, &take).unwrap().unwrap();
    assert_eq!(buy.first, ratio(25, 10_000_000_000));
    assert_eq!(buy.last, ratio(26, 10_000_000_000));
    assert_eq!(buy.average, ratio(5_100_000_000, 2 * e18));
    assert_eq!(buy.average_with_fee, ratio(5_102_550_000, 2 * e18));
    let sell = take_prices(false, &take).unwrap().unwrap();
    assert_eq!(sell.average, ratio(5_100_000_000, 2 * e18));
    assert_eq!(sell.average_with_fee, ratio(5_097_450_000, 2 * e18));
    assert_eq!(take_prices(true, &TakeOutcome::default()), Ok(None));
}

/// Spec: OLO_INDEXING 6 (worked: "sell 1,111,000 base | (1,110,000, 2,602,452); quote 2,602,583, fee 131"; "buy
/// 1,111,000 base | (1,110,000, 2,603,825)"; "B' = 1,120,000 -> (1,120,000, 2,627,283)"); 3 (base mode: x = min(open,
/// floor(remaining / 10^q)))
#[test]
fn base_mode_fills_whole_units() {
    let chain = worked();
    let sell = walk(&chain, &params(false, 1_111_000, 0, 0), &list(&[(2, 0)])).unwrap();
    assert_eq!(
        (sell.base, sell.quote, sell.fee, sell.quote_amount),
        (u(1_110_000), u(2_602_583), u(131), u(2_602_452))
    );
    let buy = walk(
        &chain,
        &params(true, 1_111_000, 0, 0),
        &list(&[(1, u32::MAX)]),
    )
    .unwrap();
    assert_eq!(amounts(&buy), (u(1_110_000), u(2_603_825)));
    let exact = walk(
        &chain,
        &params(true, 1_120_000, 0, 0),
        &list(&[(1, u32::MAX)]),
    )
    .unwrap();
    assert_eq!(amounts(&exact), (u(1_120_000), u(2_627_283)));
    assert_eq!(exact.fills.len(), 1);
    assert_eq!((exact.fills[0].units, exact.fills[0].q), (112, 4));
}

/// Spec: OLO_INDEXING 6 (worked: "buy with 1,111,000 quote | (470,000, 1,102,521)"; "sell for 1,111,000 quote |
/// (470,000, 1,101,938)"; "A' = 1,125,386 -> (480,000, 1,125,384); 1,125,385 sells 47 units"); 3 (quote mode: the
/// budget Q* and the most whole units it affords)
#[test]
fn quote_mode_fills_what_the_budget_affords() {
    let chain = worked();
    let buy = walk(
        &chain,
        &params(true, 1_111_000, mode::QUOTE, 0),
        &list(&[(1, u32::MAX)]),
    )
    .unwrap();
    assert_eq!(amounts(&buy), (u(470_000), u(1_102_521)));
    // The paid amount is a fixed point: sending it fills the same.
    let fixed = walk(
        &chain,
        &params(true, 1_102_521, mode::QUOTE, 0),
        &list(&[(1, u32::MAX)]),
    )
    .unwrap();
    assert_eq!(amounts(&fixed), (u(470_000), u(1_102_521)));
    let sell = walk(
        &chain,
        &params(false, 1_111_000, mode::QUOTE, 0),
        &list(&[(2, 0)]),
    )
    .unwrap();
    assert_eq!(amounts(&sell), (u(470_000), u(1_101_938)));
    let a = walk(
        &chain,
        &params(false, 1_125_386, mode::QUOTE, 0),
        &list(&[(2, 0)]),
    )
    .unwrap();
    assert_eq!(amounts(&a), (u(480_000), u(1_125_384)));
    let below = walk(
        &chain,
        &params(false, 1_125_385, mode::QUOTE, 0),
        &list(&[(2, 0)]),
    )
    .unwrap();
    assert_eq!(below.base, u(470_000));
}

/// Spec: OLO_INDEXING 6 (worked: "with a q-0 ask of 5,000 at tick 34,334,568 listed after the q-4 ask, a buy of
/// 1,111,000 base fills exactly (1,111,000, 2,606,171), and a quote-mode buy of 1,111,000 gets (473,614, 1,110,999)")
#[test]
fn a_finer_order_absorbs_the_residual() {
    let mut chain = worked();
    rest(&mut chain, alice(), ASK + 1, false, u(5_000), 3);
    let l = list(&[(1, u32::MAX), (3, u32::MAX)]);
    assert_eq!(
        amounts(&walk(&chain, &params(true, 1_111_000, 0, 0), &l).unwrap()),
        (u(1_111_000), u(2_606_171))
    );
    let quote = walk(&chain, &params(true, 1_111_000, mode::QUOTE, 0), &l).unwrap();
    assert_eq!(amounts(&quote), (u(473_614), u(1_110_999)));
}

/// Spec: OLO_INDEXING 3 (FOK: nothing filled reverts FokNotFilled iff amount > maxLeft; otherwise left, the base not
/// filled in base mode or `amount - quoteAmount` in quote mode, above maxLeft reverts; maxLeft 0 is strict); 6 ("buy
/// 1,111,000 base ... B' = 1,120,000 ... maxLeft 9,000"; "sent with maxLeft 23,458 (the ask's stop bound)")
#[test]
fn fill_or_kill_bounds_what_is_left() {
    let chain = worked();
    let asks = list(&[(1, u32::MAX)]);
    let fok = mode::FOK;
    assert_eq!(
        walk(&chain, &params(true, 1_111_000, fok, 999), &asks),
        Err(TakeRefusal::FokNotFilled)
    );
    assert!(walk(&chain, &params(true, 1_111_000, fok, 1_000), &asks).is_ok());
    assert!(walk(&chain, &params(true, 1_120_000, fok, 0), &asks).is_ok());
    // Quote mode: 1,111,000 - 1,102,521 = 8,479 left.
    assert!(
        walk(
            &chain,
            &params(true, 1_111_000, mode::QUOTE | fok, 8_479),
            &asks
        )
        .is_ok()
    );
    assert_eq!(
        walk(
            &chain,
            &params(true, 1_111_000, mode::QUOTE | fok, 8_478),
            &asks
        ),
        Err(TakeRefusal::FokNotFilled)
    );
    // Nothing fills (bids listed for a buy): FokNotFilled iff amount > maxLeft.
    let bids = list(&[(2, u32::MAX)]);
    assert_eq!(
        walk(&chain, &params(true, 5, fok, 4), &bids),
        Err(TakeRefusal::FokNotFilled)
    );
    assert_eq!(
        walk(&chain, &params(true, 5, fok, 5), &bids),
        Ok(TakeOutcome::default())
    );
}

/// Spec: OLO_INDEXING 3.1 (an order fills when it has open units, is on the side the take consumes and its tick is the
/// entry's or better for the taker; otherwise it is skipped; it fills at its own tick); 3 (a tag no version has fills
/// nothing, with no event)
#[test]
fn entries_skip_what_they_do_not_reach() {
    let chain = worked();
    // An entry bound below the ask's tick: skipped.
    assert_eq!(
        walk(
            &chain,
            &params(true, 1_000_000, 0, 0),
            &list(&[(1, ASK - 1)])
        )
        .unwrap(),
        TakeOutcome::default()
    );
    // At the ask's tick: it fills.
    assert_eq!(
        walk(&chain, &params(true, 10_000, 0, 0), &list(&[(1, ASK)]))
            .unwrap()
            .base,
        u(10_000)
    );
    // The taker's own side and a dead position: skipped.
    assert_eq!(
        walk(
            &chain,
            &params(false, 1_000_000, 0, 0),
            &list(&[(1, 0), (9, 0)])
        )
        .unwrap(),
        TakeOutcome::default()
    );
    // Another version's tag names no orders.
    let other = TakeParams {
        tag: Tag {
            version: VersionNo(2),
            ..tag()
        },
        ..params(true, 10_000, 0, 0)
    };
    assert_eq!(
        walk(&chain, &other, &list(&[(1, u32::MAX)])).unwrap(),
        TakeOutcome::default()
    );
    // An order named twice sees the earlier fill.
    let twice = walk(
        &chain,
        &params(true, 6_000_000_000_000, 0, 0),
        &list(&[(1, u32::MAX), (1, u32::MAX)]),
    )
    .unwrap();
    assert_eq!(twice.base, u(5_000_000_000_000));
}

/// Spec: OLO_INDEXING 3 (take: BadFlags for a mode bit other than WALLET, QUOTE, AUTO, CALLBACK and FOK; ZeroSize for
/// an amount of 0; SellBelowFee for a sell whose fee is at least its quote)
#[test]
fn what_the_book_refuses_first() {
    let chain = worked();
    let l = list(&[(2, 0)]);
    assert_eq!(
        walk(&chain, &params(false, 10_000, 0x10, 0), &l),
        Err(TakeRefusal::BadFlags)
    );
    assert_eq!(
        walk(&chain, &params(false, 0, 0, 0), &l),
        Err(TakeRefusal::ZeroSize)
    );
    // A sell of one unit at 50 ppm: quote floor(10,000 × 2.34467) = 23,446, fee ceil(1.1723...) = 2: it passes.
    assert_eq!(
        walk(&chain, &params(false, 10_000, 0, 0), &l)
            .unwrap()
            .quote_amount,
        u(23_444)
    );
}

/// Six fills at decades 5, 18, 31, 44, 57 and 70, each `(units, mantissa, decade)` at q 0: their exact sum aligned at
/// decade 5, Σ units × mantissa × 10^(decade − 5), is 2^235 exactly.
const AT_THE_LIMIT: [(u64, u32, u32); 6] = [
    (195_808, 989_696, 5),
    (10_401_145, 743_794, 18),
    (154_454_627, 142_671, 31),
    (110_392_901, 357_614, 44),
    (7_606_887, 930_398, 57),
    (1, 552_139, 70),
];

/// The fills accrued in order, the last one's mantissa `last`.
fn accrue_all(last: u32) -> Result<(), TakeRefusal> {
    let mut walk = Walk {
        remaining: U256::MAX,
        sum: U256::ZERO,
        low: 0,
        cap: U256::ZERO,
        quote_mode: false,
        buy: true,
        amount: U256::MAX,
        max_left: U256::ZERO,
        fee_ppm: 0,
        fok: false,
        fills: Vec::new(),
    };
    for (i, &(units, m, d)) in AT_THE_LIMIT.iter().enumerate() {
        let m = if i + 1 == AT_THE_LIMIT.len() { last } else { m };
        // P(t) = (100,000 + t mod 900,000) × 10^(t / 900,000 − 43): the tick of mantissa m at decade d.
        walk.accrue(u(units), Tick(d * 900_000 + m - 100_000))?;
    }
    Ok(())
}

/// Spec: OLO_INDEXING 3 (the exact sum is held below SUM_LIMIT = 2^235, AmountOverflow when it reaches it); v1-core
/// OloBookTakes.sol `_accrue` ("if (sum >= SUM_LIMIT) revert AmountOverflow();" after an add in another
/// decade); OLO_INDEXING 1.2 (P(t)'s mantissa and decade)
#[test]
fn a_sum_that_reaches_2_235_overflows() {
    let total = AT_THE_LIMIT.iter().fold(U256::ZERO, |acc, &(units, m, d)| {
        acc + u(units) * U256::from(m) * U256::from(10u8).pow(U256::from(d - 5))
    });
    assert_eq!(total, U256::from(1u8) << 235usize);
    assert_eq!(accrue_all(552_139), Err(TakeRefusal::AmountOverflow));
    // One mantissa step lower, the sum is 2^235 − 10^65: below the limit.
    assert_eq!(accrue_all(552_138), Ok(()));
}

/// Spec: OLO_ROUTER "How an SDK builds a swap" (the recipe "exact in, spend 1,111,000 Q | buy, quote mode | charged
/// 1,102,521 Q; 470,000 B received": 47 units of 10,000 at P 2.34567, quote ceil(1,102,464.9) = 1,102,465 and fee
/// ceil(55.12) = 56); OLO_INDEXING 3 (`_affordable`: one more unit costs 23,456.7 and its fee, past the 8,479 left);
/// BACKEND_API 4.2 (such a take filled its amount to its unit)
#[test]
fn a_quote_buy_stops_where_its_next_unit_would_pass_the_budget() {
    let ask = Tick(34_334_567);
    let fits =
        |units: u32| one_more_unit_fits(true, u(1_111_000), 50, &[(ask, 4, units)], (ask, 4));
    assert_eq!(fits(46), Ok(true));
    assert_eq!(fits(47), Ok(false));
    assert!(matches!(fits(48), Err(TakeRefusal::Arithmetic(_))));
    // A finer unit of 1 base wei still fits in what is left.
    assert_eq!(
        one_more_unit_fits(true, u(1_111_000), 50, &[(ask, 4, 47)], (ask, 0)),
        Ok(true)
    );
}
