//! `Take` (EVENTS.md 4.11; OLO_INDEXING 3, 5.6): a pool fill, the exact sum's roundings and checks, the `takes` and
//! `fills` rows, and the take window (STATE.md 4.1). Tick 34,199,997 is P = 0.999997 (decade 37, mantissa
//! 999,997): a sell of 3 units sums Q = 2.999991, so its quote is `floor(Q) = 2` and its fee `ceil(Q × 300 / 10^6) =
//! 1`.

use alloy_primitives::U256;

use super::logs::*;
use super::market::{check, listed};
use crate::protocol::ids::{MarketId, Ordinal, Pos, Tick, VersionNo};
use crate::state::error::Check;
use crate::state::rows::RowOrder;
use crate::state::types::{PoolStatus, WindowTake};

const P: u32 = 34_199_997;

fn sell(units: u32, base: u64, quote: u64, fee: u64) -> TakeEv {
    TakeEv {
        key: market_key(1, 1),
        taker: bob(),
        buy: false,
        count: 1,
        base,
        quote,
        fee,
        fills: pool_fills(&[(1, 0, units)]),
    }
}

/// Alice's bid of 2,000,000 at P = 0.999997, worth 1,999,994 ≥ minQuote.
fn bid() -> Chain {
    let mut chain = listed();
    chain.ok(&[vec![placed(
        alice(),
        Word::new(P, true, 2_000_000, 1).word(),
    )]]);
    chain
}

/// Spec: EVENTS 4.11 (the fill moves open to unclaimed; the take's row and its fill's; the window); OI 5.6 (a sell's
/// quote floors, the fee ceils)
#[test]
fn a_sell_fills_a_bid() {
    let mut chain = bid();
    let out = chain.ok(&[vec![sell(3, 3, 2, 1).ev()]]);
    let record = chain
        .state
        .book()
        .position((MarketId(1), VersionNo(1), Pos(1)))
        .unwrap();
    assert_eq!(
        (record.open, record.unclaimed, record.filled_total),
        (U256::from(1_999_997u32), U256::from(3u8), U256::from(3u8))
    );
    assert_eq!(record.status, PoolStatus::PartiallyFilled);
    let at = Ordinal {
        block: 102,
        log_index: 0,
        sub_index: 0,
    };
    assert_eq!(
        record.last_fill.map(|fill| (fill.ordinal, fill.time)),
        Some((at, T0 + 36))
    );
    let [take] = out.rows.takes.as_slice() else {
        panic!("one take");
    };
    assert_eq!((take.taker, take.owner, take.is_buy), (bob(), bob(), false));
    assert_eq!(
        (take.base, take.quote, take.fee),
        (U256::from(3u8), U256::from(2u8), U256::from(1u8))
    );
    assert_eq!(
        (take.fill_count, take.first_tick, take.last_tick),
        (1, Tick(P), Tick(P))
    );
    let [fill] = out.rows.fills.as_slice() else {
        panic!("one fill");
    };
    assert_eq!(
        (fill.order, fill.incarnation, fill.maker, fill.owner),
        (RowOrder::Pool { pos: Pos(1) }, 1, alice(), alice())
    );
    assert_eq!(
        (fill.units, fill.q, fill.open_after, fill.unclaimed_after),
        (3, 0, U256::from(1_999_997u32), U256::from(3u8))
    );
    assert!(!fill.self_trade);
    let window = chain.state.book().window(MarketId(1)).unwrap();
    let expected = WindowTake {
        ordinal: at,
        time: T0 + 36,
        version: VersionNo(1),
        is_buy: false,
        base: U256::from(3u8),
        quote: U256::from(2u8),
        fee: U256::from(1u8),
        first_tick: Tick(P),
        last_tick: Tick(P),
    };
    assert_eq!(
        (
            window.takes.iter().copied().collect::<Vec<_>>(),
            window.before
        ),
        (vec![expected], None)
    );
    // EVENTS.md 4.11: the taker's base and quote pairs, the maker's none (its fill is not paid yet).
    let pair = |id| (bob(), crate::protocol::ids::TokenId(id));
    assert_eq!(out.touched, [pair(1), pair(2)].into());
}

/// Spec: EVENTS 4.11 (checks: a live order on the consumed side, the record's q, units open; the exact sum)
#[test]
fn take_checks() {
    let mut chain = bid();
    let fill = |chain: &mut Chain, take: TakeEv| check(chain.refused(&[vec![take.ev()]]));
    let what = |sub_index, what| Check::Fill { sub_index, what };
    assert_eq!(
        fill(
            &mut chain,
            TakeEv {
                buy: true,
                ..sell(3, 3, 3, 1)
            }
        ),
        what(0, "the order is on the side the take does not consume")
    );
    assert_eq!(
        fill(
            &mut chain,
            TakeEv {
                fills: pool_fills(&[(1, 1, 3)]),
                base: 30,
                ..sell(3, 30, 29, 1)
            }
        ),
        what(0, "the record's q is not the order's")
    );
    assert_eq!(
        fill(&mut chain, sell(2_000_001, 2_000_001, 1_999_994, 600)),
        what(0, "more units than the order has open")
    );
    assert_eq!(
        fill(
            &mut chain,
            TakeEv {
                fills: pool_fills(&[(2, 0, 3)]),
                ..sell(3, 3, 2, 1)
            }
        ),
        what(0, "the position is not live")
    );
    let sum = |what, logged: u8, expected: u8| Check::TakeSum {
        what,
        logged: U256::from(logged),
        expected: U256::from(expected),
    };
    assert_eq!(fill(&mut chain, sell(3, 4, 2, 1)), sum("base", 4, 3));
    assert_eq!(fill(&mut chain, sell(3, 3, 3, 1)), sum("quote", 3, 2));
    assert_eq!(fill(&mut chain, sell(3, 3, 2, 0)), sum("fee", 0, 1));
}

/// Spec: EVENTS 7.2 (self_trade: the fill's owner is the take's)
#[test]
fn a_maker_filling_itself_is_a_self_trade() {
    let mut chain = bid();
    let out = chain.ok(&[vec![
        TakeEv {
            taker: alice(),
            ..sell(3, 3, 2, 1)
        }
        .ev(),
    ]]);
    assert!(out.rows.fills[0].self_trade);
}

/// Spec: STATE 4.1 (a take at or before `block_time − 86,400` drops to `before`), 6.1, 6.3 (a rollback restores the
/// window); 9.1 (tags 25 and 27)
#[test]
fn the_window_drops_takes_after_a_day() {
    let mut chain = bid();
    chain.ok(&[vec![sell(3, 3, 2, 1).ev()]]);
    let after_take = (
        chain.state.book().window(MarketId(1)).cloned(),
        chain.state.hashes(),
    );
    // Block 103 at T0 + 48 + 86,388 = (T0 + 36) + 86,400: the take is exactly a day old.
    chain.waited = 86_388;
    chain.ok(&[vec![]]);
    let window = chain.state.book().window(MarketId(1)).unwrap();
    assert!(window.takes.is_empty());
    assert_eq!(window.before.map(|take| take.time), Some(T0 + 36));
    assert_eq!(chain.state.recompute_hashes(), Ok(chain.state.hashes()));
    chain.state.rollback_to(102).unwrap();
    assert_eq!(
        (
            chain.state.book().window(MarketId(1)).cloned(),
            chain.state.hashes()
        ),
        after_take
    );
}
