//! A batch slot's records as calls and takes end them, and the checks of a take's batch fills, worked by hand
//! (EVENTS.md 4.11, 4.12). Alice posts asks of 2,000,000 (index 0) and 1,000,000 (index 1) at P1 in slot 3.

use alloy_primitives::U256;

use super::batch::{call, key};
use super::logs::*;
use super::market::{check, listed};
use super::pool::P1;
use crate::state::error::Check;
use crate::state::types::{BatchOrder, BatchStatus};

fn posted() -> Chain {
    let mut chain = listed();
    let word = main_word(&[(0, P1, 0, 2_000_000, false), (1, P1, 0, 1_000_000, false)]);
    let set = settlement_word(&[(0, 2_000_000), (1, 1_000_000)]);
    chain.ok(&[vec![call(0, 0b0011, word, set)]]);
    chain
}

fn record(chain: &Chain, i: usize) -> BatchOrder {
    chain.state.book().slot(key()).unwrap().orders[i]
        .clone()
        .unwrap()
}

/// A take of alice's slot 3 at P = 1: `units × 10^q` base, as much quote, the fee ceil(quote × 300 / 10^6).
fn take(buy: bool, (index, q, units): (u8, u8, u32)) -> TakeEv {
    let base = u64::from(units) * 10u64.pow(u32::from(q));
    TakeEv {
        key: market_key(1, 1),
        taker: bob(),
        buy,
        count: 1,
        base,
        quote: base,
        fee: (base * 300).div_ceil(1_000_000),
        fills: batch_fills(alice(), 3, &[(index, q, units)]),
    }
}

/// Spec: EVENTS 4.11 (a batch fill: the sub-order live, its side the one the take consumes, its q the record's, the
/// units at most its open units)
#[test]
fn a_batch_fill_is_checked() {
    let mut chain = posted();
    let refused = |chain: &mut Chain, t: TakeEv| check(chain.refused(&[vec![t.ev()]]));
    let fill = |what| Check::Fill { sub_index: 0, what };
    assert_eq!(
        refused(&mut chain, take(true, (2, 0, 1_000_000))),
        fill("the sub-order is not live")
    );
    assert_eq!(
        refused(&mut chain, take(false, (0, 0, 1_000_000))),
        fill("the sub-order is on the side the take does not consume")
    );
    assert_eq!(
        refused(&mut chain, take(true, (0, 1, 100_000))),
        fill("the record's q is not the sub-order's")
    );
    assert_eq!(
        refused(&mut chain, take(true, (1, 0, 1_000_001))),
        fill("more units than the sub-order has open")
    );
}

/// Spec: EVENTS 4.12 ("Records": an S index without fills ends `cancelled`, refunding its open; a K index paid with
/// `open_i = 0` ends `settled`), 1.8 (an ended batch record has no queue place)
#[test]
fn batch_records_end_cancelled_or_settled() {
    let mut chain = posted();
    let left = main_word(&[(0, P1, 0, 2_000_000, false)]);
    let set = settlement_word(&[(0, 2_000_000), (1, 1_000_000)]);
    let out = chain.ok(&[vec![call(3, 0b0010, left, set)]]);
    let cancelled = record(&chain, 1);
    assert_eq!(
        (cancelled.status, cancelled.queue, cancelled.open),
        (BatchStatus::Cancelled, None, U256::ZERO)
    );
    assert_eq!(cancelled.refunded_base_total, U256::from(1_000_000u32));
    assert_eq!(out.rows.order_events[0].refund, U256::from(1_000_000u32));

    chain.ok(&[vec![take(true, (0, 0, 2_000_000)).ev()]]);
    let empty = main_word(&[]);
    let set = settlement_word(&[(1, 1_000_000)]);
    chain.ok(&[vec![call(4, 0b0001, empty, set)]]);
    let settled = record(&chain, 0);
    assert_eq!(
        (settled.status, settled.queue, settled.open),
        (BatchStatus::Settled, None, U256::ZERO)
    );
    assert_eq!(
        (settled.claimed_total, settled.unclaimed),
        (U256::from(2_000_000u32), U256::ZERO)
    );
    assert!(settled.closed.is_some());
}
