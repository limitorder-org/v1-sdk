//! TRANSACTIONS 1's table of the bounds each request reads, and the comparison of a confirmed bound with what a call
//! holds: missing, unenforceable, exceeded by one unit, met exactly.

use alloy_primitives::Address;

use super::*;
use crate::protocol::ids::{MarketId, Pos, Tick, VersionNo};
use crate::protocol::intent::{Amount, ApprovalMode, OrderRef, OrderType, Side, TimeInForce};
use alloy_primitives::U256;

fn u(v: u64) -> U256 {
    U256::from(v)
}

fn intent(action: Action, funding: Funding) -> Intent {
    Intent {
        chain_id: 56,
        from: Address::repeat_byte(0xaa),
        market: MarketId(1),
        action,
        funding,
        via: None,
        release: None,
        approval: ApprovalMode::Exact,
        native_in: false,
        unwrap_out: false,
    }
}

fn order(side: Side, order_type: OrderType, tif: Option<TimeInForce>, amount: Amount) -> Action {
    Action::Order {
        side,
        order_type,
        time_in_force: tif,
        amount,
    }
}

/// Spec: TRANSACTIONS 1 ("The bounds each request reads": the router's take requires limitTick, maxIn and minOut and
/// takes a deadline; a book take requires limitTick and takes maxIn and minOut; a LIMIT requires limitTick and takes
/// maxIn; an amend requires maxIn; a deposit takes maxIn; a cancel, a claim, a ladder and a withdrawal read none; a
/// take reads the one rounding BACKEND_API 3.5 names for it)
#[test]
fn each_request_reads_its_row_of_the_table() {
    use Read::{Optional, Required, Unread};
    let quantity = Amount::Quantity(u(10));
    let buy = order(Side::Buy, OrderType::Market, None, quantity);
    let row = |action, funding| {
        let r = reads(&intent(action, funding)).unwrap();
        (r.limit_tick, r.max_in, r.min_out, r.deadline, r.rounding)
    };
    assert_eq!(
        row(buy, Funding::Wallet),
        (
            Required,
            Required,
            Required,
            Optional,
            Some(Fixed::BaseOut(u(10)))
        )
    );
    assert_eq!(
        row(buy, Funding::BookOnly),
        (
            Required,
            Optional,
            Optional,
            Unread,
            Some(Fixed::BaseOut(u(10)))
        )
    );
    let gtc = order(
        Side::Sell,
        OrderType::Limit,
        Some(TimeInForce::Gtc),
        quantity,
    );
    assert_eq!(
        row(gtc, Funding::Wallet),
        (Required, Optional, Unread, Unread, None)
    );
    let pool = OrderRef::Pool {
        version: VersionNo(1),
        pos: Pos(7),
    };
    let amend = Action::Amend {
        order: pool,
        new_tick: Tick(9),
        new_quantity: u(1),
    };
    assert_eq!(
        row(amend, Funding::BookOnly),
        (Unread, Required, Unread, Unread, None)
    );
    let token = Address::repeat_byte(0x01);
    let deposit = Action::Deposit {
        token,
        amount: u(1),
    };
    assert_eq!(
        row(deposit, Funding::Wallet),
        (Unread, Optional, Unread, Unread, None)
    );
    for none in [
        Action::Cancel { order: pool },
        Action::Claim { order: pool },
        Action::Withdraw {
            token,
            amount: u(1),
        },
    ] {
        assert_eq!(
            row(none, Funding::Wallet),
            (Unread, Unread, Unread, Unread, None)
        );
    }
}

fn held(limit: Option<(Tick, bool)>, spend: Spend, min_out: Option<U256>) -> Held {
    Held {
        limit,
        spend,
        min_out,
        deadline: None,
        take: None,
    }
}

/// Spec: TRANSACTIONS 1 (a required bound missing; a bound the request does not read refused; each held to what the
/// call enforces, to the unit: maxIn the most spent, minOut the least received, limitTick a buy's highest tick, a
/// sell's lowest), 5 (check 6)
#[test]
fn a_confirmed_bound_is_missing_unread_exceeded_or_met() {
    let limit = Reads {
        limit_tick: Read::Required,
        max_in: Read::Optional,
        min_out: Read::Unread,
        deadline: Read::Unread,
        rounding: None,
    };
    let bid = held(
        Some((Tick(100), true)),
        Spend::Market {
            base: U256::ZERO,
            quote: u(500),
        },
        None,
    );
    let at = |limit_tick: u32, max_in: Option<u64>| ConfirmedBounds {
        limit_tick: Some(Tick(limit_tick)),
        max_in: max_in.map(u),
        ..ConfirmedBounds::default()
    };
    assert_eq!(compare(&limit, &at(100, Some(500)), &bid), Ok(()));
    assert_eq!(compare(&limit, &at(100, None), &bid), Ok(()));
    assert_eq!(
        compare(&limit, &at(100, Some(499)), &bid),
        Err(Mismatch::Exceeded("maxIn"))
    );
    assert_eq!(
        compare(&limit, &at(99, Some(500)), &bid),
        Err(Mismatch::Exceeded("limitTick"))
    );
    assert_eq!(
        compare(&limit, &ConfirmedBounds::default(), &bid),
        Err(Mismatch::Missing(vec!["limitTick"]))
    );
    let min_out = ConfirmedBounds {
        min_out: Some(U256::ZERO),
        ..at(100, None)
    };
    assert_eq!(
        compare(&limit, &min_out, &bid),
        Err(Mismatch::Unenforceable("minOut"))
    );
    let ask = held(Some((Tick(100), false)), bid.spend, None);
    assert_eq!(compare(&limit, &at(100, None), &ask), Ok(()));
    assert_eq!(
        compare(&limit, &at(101, None), &ask),
        Err(Mismatch::Exceeded("limitTick"))
    );
}

/// Spec: TRANSACTIONS 1 (`maxIn` bounds one token: a call that can spend two holds none)
#[test]
fn a_max_in_over_two_tokens_is_unenforceable() {
    let reads = Reads {
        limit_tick: Read::Unread,
        max_in: Read::Optional,
        min_out: Read::Unread,
        deadline: Read::Unread,
        rounding: None,
    };
    let both = held(
        None,
        Spend::Market {
            base: u(1),
            quote: u(1),
        },
        None,
    );
    let max_in = ConfirmedBounds {
        max_in: Some(U256::MAX),
        ..ConfirmedBounds::default()
    };
    assert_eq!(
        compare(&reads, &max_in, &both),
        Err(Mismatch::Unenforceable("maxIn"))
    );
}

/// Spec: BACKEND_API 3.5 (exact out `X ≤ A ≤ X + maxExtraOut`, with FOK `maxLeft ≤ A − X`; a base sell `X − A ≤
/// maxUnsold`); TRANSACTIONS 1 (a take reads the rounding named for it, and the other two not)
#[test]
fn a_take_reads_its_one_rounding() {
    let reads = Reads {
        limit_tick: Read::Unread,
        max_in: Read::Unread,
        min_out: Read::Unread,
        deadline: Read::Unread,
        rounding: Some(Fixed::BaseOut(u(1_111_000))),
    };
    let take = Held {
        take: Some(held::TakeAmounts {
            amount: u(1_120_000),
            max_left: u(9_000),
            fok: true,
        }),
        ..held(
            None,
            Spend::Market {
                base: U256::ZERO,
                quote: U256::ZERO,
            },
            None,
        )
    };
    let extra = |v: u64| ConfirmedBounds {
        max_extra_out: Some(u(v)),
        version: Some(VersionNo(1)),
        ..ConfirmedBounds::default()
    };
    assert_eq!(compare(&reads, &extra(9_000), &take), Ok(()));
    assert_eq!(
        compare(&reads, &extra(8_999), &take),
        Err(Mismatch::Exceeded("maxExtraOut"))
    );
    assert_eq!(
        compare(&reads, &ConfirmedBounds::default(), &take),
        Err(Mismatch::Missing(vec!["maxExtraOut", "version"]))
    );
    let both = ConfirmedBounds {
        max_unsold: Some(U256::ZERO),
        ..extra(9_000)
    };
    assert_eq!(
        compare(&reads, &both, &take),
        Err(Mismatch::Unenforceable("maxUnsold"))
    );
}

/// Spec: TRANSACTIONS 5 (check 6: a base sell's A within the confirmed rounding, BACKEND_API 3.5's table: `A ≤ X` and
/// `X − A ≤ maxUnsold`)
#[test]
fn a_base_sell_never_sells_more_than_its_quantity() {
    let x = u(1_000_000);
    let reads = Reads {
        limit_tick: Read::Unread,
        max_in: Read::Unread,
        min_out: Read::Unread,
        deadline: Read::Unread,
        rounding: Some(Fixed::BaseIn(x)),
    };
    let bounds = ConfirmedBounds {
        max_unsold: Some(u(10_000)),
        version: Some(VersionNo(1)),
        ..ConfirmedBounds::default()
    };
    let sell = |a: U256| {
        let take = Held {
            take: Some(held::TakeAmounts {
                amount: a,
                max_left: U256::ZERO,
                fok: false,
            }),
            ..held(
                None,
                Spend::Market {
                    base: a,
                    quote: U256::ZERO,
                },
                None,
            )
        };
        compare(&reads, &bounds, &take)
    };
    assert_eq!(sell(x), Ok(()));
    assert_eq!(sell(u(990_000)), Ok(()));
    assert_eq!(sell(u(1_000_001)), Err(Mismatch::Exceeded("maxUnsold")));
    assert_eq!(sell(u(989_999)), Err(Mismatch::Exceeded("maxUnsold")));
}
