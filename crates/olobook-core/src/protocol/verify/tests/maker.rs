//! TRANSACTIONS 5 on a maker's entries: LIMIT's place and takeThenRest, amend, cancel and claim, and ladders.

use super::*;
use crate::protocol::batch_word::BatchKind;
use crate::protocol::calls::Settlement;
use crate::protocol::ids::Slot;
use crate::protocol::intent::{OrderRef, Release};
use crate::protocol::params::{BatchParams, ModifyParams, PlaceParams, RestParams, SettleParams};

const BID: u32 = 34_334_467;

fn param(field: &'static str) -> Result<Verified, Refusal> {
    Err(Refusal::Param {
        field,
        nested: None,
    })
}

fn place(p: PlaceParams) -> UnsignedTx {
    tx(
        TxKind::Main,
        BOOK,
        &Call::Book(BookCall::Op(MarketOp::Place { k: k(), p })),
    )
}

fn bid_place() -> PlaceParams {
    PlaceParams {
        is_bid: true,
        tick: Tick(BID),
        amount: u(1_000_000),
        pos: Pos(9),
        flags: 0x02 | 0x80,
    }
}

fn limit_bounds() -> ConfirmedBounds {
    ConfirmedBounds {
        limit_tick: Some(Tick(BID)),
        ..ConfirmedBounds::default()
    }
}

/// Spec: TRANSACTIONS 5 (check 5: side, amount, settle flags matching funding; check 6: a rest at limitTick; check 8:
/// the place's need is its escrow, a bid's quoteUp(stored, tick)); TRANSACTIONS 2 (LIMIT GTC that does not cross: place)
#[test]
fn a_limits_place() {
    let gtc = intent(limit_buy(1_000_000, false), Funding::Wallet);
    // quoteUp(1,000,000, P 2.34467) = 2,344,670.
    let need = u(2_344_670);
    let ok = check(
        &gtc,
        &limit_bounds(),
        &[approve(QUOTE, BOOK, need), place(bid_place())],
    )
    .unwrap();
    assert_eq!(
        ok.needs,
        vec![Need {
            token: QUOTE,
            spender: BOOK,
            amount: need
        }]
    );
    let run = |p: PlaceParams| check(&gtc, &limit_bounds(), &[place(p)]);
    let off = Err(Refusal::Bound {
        which: "rest at limitTick",
    });
    assert_eq!(
        run(PlaceParams {
            tick: Tick(BID - 1),
            ..bid_place()
        }),
        off
    );
    assert_eq!(
        run(PlaceParams {
            amount: u(999_999),
            ..bid_place()
        }),
        param("amount")
    );
    assert_eq!(
        run(PlaceParams {
            is_bid: false,
            ..bid_place()
        }),
        param("side")
    );
    assert_eq!(
        run(PlaceParams {
            flags: 0x04,
            ..bid_place()
        }),
        param("flags")
    );
}

fn take_then_rest() -> UnsignedTx {
    let p = RestParams {
        buy_base: true,
        amount: u(1_000_000),
        mode: 0,
        limit_tick: Tick(BID),
        pos: Pos(9),
        tag: current(),
    };
    tx(
        TxKind::Main,
        BOOK,
        &Call::Book(BookCall::Op(MarketOp::TakeThenRest {
            k: k(),
            list: list(&[(1, BID)]),
            p,
        })),
    )
}

/// Spec: TRANSACTIONS 2 (LIMIT GTC that crosses: takeThenRest; LIMIT_MAKER: place only); TRANSACTIONS 5 (check 4; with
/// no confirmed bounds for a take, the version among them, it does not sign)
#[test]
fn a_crossing_limits_take_then_rest() {
    let maker = intent(limit_buy(1_000_000, true), Funding::BookOnly);
    assert!(matches!(
        check(&maker, &limit_bounds(), &[take_then_rest()]),
        Err(Refusal::Entry(_))
    ));
    let gtc = intent(limit_buy(1_000_000, false), Funding::BookOnly);
    let refused = Err(Refusal::Unconfirmed { bound: "version" });
    assert_eq!(check(&gtc, &limit_bounds(), &[take_then_rest()]), refused);
    let confirmed = ConfirmedBounds {
        version: Some(VersionNo(1)),
        ..limit_bounds()
    };
    assert!(check(&gtc, &confirmed, &[take_then_rest()]).is_ok());
}

fn amend_intent(order: OrderRef) -> Intent {
    intent(
        Action::Amend {
            order,
            new_tick: Tick(BID),
            new_quantity: u(2_000_000),
        },
        Funding::Wallet,
    )
}

/// Spec: TRANSACTIONS 5 (check 5: the order, its version's tag, the flags; check 6: a modify's whole new escrow ≤
/// maxIn; a check the SDK cannot make, the order's side unread, refuses); OLO_INDEXING 3 (modify names the current
/// version)
#[test]
fn an_amend() {
    let order = OrderRef::Pool {
        version: VersionNo(1),
        pos: Pos(9),
    };
    let p = ModifyParams {
        pos: Pos(9),
        new_tick: Tick(BID),
        new_amount: u(2_000_000),
        flags: 0x02,
        tag: current(),
    };
    let main = [tx(
        TxKind::Main,
        BOOK,
        &Call::Book(BookCall::Op(MarketOp::Modify { k: k(), p })),
    )];
    // A bid's whole new escrow: quoteUp(2,000,000, P 2.34467) = 4,689,340.
    let bounds = ConfirmedBounds {
        max_in: Some(u(4_689_340)),
        ..ConfirmedBounds::default()
    };
    let mut sided = facts();
    sided.order_side = Some(true);
    assert!(verify_response(&amend_intent(order), &bounds, &sided, &main).is_ok());
    assert_eq!(
        check(&amend_intent(order), &bounds, &main),
        Err(Refusal::Unverifiable("the order's side"))
    );
    let tight = ConfirmedBounds {
        max_in: Some(u(4_689_339)),
        ..bounds
    };
    let refused = Err(Refusal::Bound { which: "maxIn" });
    assert_eq!(
        verify_response(&amend_intent(order), &tight, &sided, &main),
        refused
    );
    let old = OrderRef::Pool {
        version: VersionNo(2),
        pos: Pos(9),
    };
    assert_eq!(
        verify_response(&amend_intent(old), &bounds, &sided, &main),
        param("version")
    );
}

fn cancel(p: SettleParams) -> UnsignedTx {
    tx(
        TxKind::Main,
        BOOK,
        &Call::Book(BookCall::Op(MarketOp::Cancel { k: k(), p })),
    )
}

/// Spec: TRANSACTIONS 5 (check 5: the order's position and version tag, the release as asked); TRANSACTIONS 2 (cancel:
/// none into the book account, WALLET to the wallet)
#[test]
fn a_cancel_releases_as_asked() {
    let order = OrderRef::Pool {
        version: VersionNo(1),
        pos: Pos(9),
    };
    let to_wallet = Intent {
        release: Some(Release::Wallet),
        ..intent(Action::Cancel { order }, Funding::Wallet)
    };
    let p = SettleParams {
        pos: Pos(9),
        flags: 0x02,
        tag: current(),
    };
    let none = ConfirmedBounds::default();
    assert!(check(&to_wallet, &none, &[cancel(p)]).is_ok());
    assert_eq!(
        check(&to_wallet, &none, &[cancel(SettleParams { flags: 0, ..p })]),
        param("order")
    );
    assert_eq!(
        check(
            &to_wallet,
            &none,
            &[cancel(SettleParams { pos: Pos(8), ..p })]
        ),
        param("order")
    );
    let claim = tx(
        TxKind::Main,
        BOOK,
        &Call::Book(BookCall::Op(MarketOp::Claim { k: k(), p })),
    );
    assert!(matches!(
        check(&to_wallet, &none, &[claim]),
        Err(Refusal::Entry(_))
    ));
}

/// Spec: TRANSACTIONS 5 (check 5: "a Settlement matching where the user asked the release to go"); TRANSACTIONS 2
/// (through a Broker clone: cancel(k, params, Settlement), OwnerWallet to the owner)
#[test]
fn a_clones_cancel_names_its_settlement() {
    let order = OrderRef::Pool {
        version: VersionNo(1),
        pos: Pos(9),
    };
    let clone = Intent {
        via: Some(CLONE),
        release: Some(Release::Wallet),
        ..intent(Action::Cancel { order }, Funding::BookOnly)
    };
    let op = MarketOp::Cancel {
        k: k(),
        p: SettleParams {
            pos: Pos(9),
            flags: 0,
            tag: current(),
        },
    };
    let with = |s: Settlement| {
        tx(
            TxKind::Main,
            CLONE,
            &Call::Broker(BrokerCall::Op {
                op: op.clone(),
                settlement: Some(s),
            }),
        )
    };
    let none = ConfirmedBounds::default();
    assert!(check(&clone, &none, &[with(Settlement::OwnerWallet)]).is_ok());
    assert_eq!(
        check(&clone, &none, &[with(Settlement::Internal)]),
        param("settlement")
    );
}

fn rest_main(mode_bits: u8, limit: u32) -> UnsignedTx {
    let p = RestParams {
        buy_base: true,
        amount: u(1_000_000),
        mode: mode_bits,
        limit_tick: Tick(limit),
        pos: Pos(9),
        tag: current(),
    };
    tx(
        TxKind::Main,
        BOOK,
        &Call::Book(BookCall::Op(MarketOp::TakeThenRest {
            k: k(),
            list: list(&[(1, BID)]),
            p,
        })),
    )
}

/// Spec: TRANSACTIONS 5 (check 5: a takeThenRest's settle bits are the funding's and it carries no QUOTE or FOK, base
/// mode only; check 6: its rest at limitTick); OLO_INDEXING 3 (takeThenRest's mode: the settle
/// bits and the rest's probes in bits 4-6)
#[test]
fn a_take_then_rests_mode_and_rest() {
    let gtc = intent(limit_buy(1_000_000, false), Funding::BookOnly);
    let confirmed = ConfirmedBounds {
        version: Some(VersionNo(1)),
        ..limit_bounds()
    };
    assert!(check(&gtc, &confirmed, &[rest_main(0x30, BID)]).is_ok());
    for wrong in [mode::FOK, mode::QUOTE, mode::WALLET, mode::AUTO] {
        assert_eq!(
            check(&gtc, &confirmed, &[rest_main(wrong, BID)]),
            param("mode"),
            "mode {wrong:#x}"
        );
    }
    let off = Err(Refusal::Bound {
        which: "rest at limitTick",
    });
    assert_eq!(check(&gtc, &confirmed, &[rest_main(0, BID - 1)]), off);
}

fn sub_order_call(
    kind: BatchKind,
    slot: u16,
    mask: u8,
    one: Option<(Tick, bool, u64)>,
) -> UnsignedTx {
    let mut ticks = [Tick(0); 4];
    let mut sides = [false; 4];
    let mut amounts = [U256::ZERO; 4];
    if let Some((tick, is_bid, amount)) = one {
        (ticks[1], sides[1], amounts[1]) = (tick, is_bid, u(amount));
    }
    let flags = if kind == BatchKind::Modify { 0x02 } else { 0 };
    let p = BatchParams {
        kind,
        slot: Slot(slot),
        flags,
        mask,
        ticks,
        sides,
        tag: current(),
    };
    tx(
        TxKind::Main,
        BOOK,
        &Call::Book(BookCall::Op(MarketOp::Batch { k: k(), p, amounts })),
    )
}

const SUB: OrderRef = OrderRef::Batch {
    version: VersionNo(1),
    slot: Slot(7),
    index: 1,
};

/// Spec: TRANSACTIONS 5 (check 5: a sub-order's cancel names its slot and index, its version's tag; a batch claim the
/// intent's slot and version, a claim of the slot's every filled sub-order, and an intent that names a sub-order's
/// index for a claim refused); TRANSACTIONS 3 ("A batch claim names its slot"); TRANSACTIONS 2 (a sub-order's cancel
/// and claim are manageBatchSubs's)
#[test]
fn a_sub_orders_cancel_and_claim_name_its_slot() {
    let none = ConfirmedBounds::default();
    let cancel = intent(Action::Cancel { order: SUB }, Funding::Wallet);
    assert!(
        check(
            &cancel,
            &none,
            &[sub_order_call(BatchKind::Cancel, 7, 0b10, None)]
        )
        .is_ok()
    );
    assert_eq!(
        check(
            &cancel,
            &none,
            &[sub_order_call(BatchKind::Cancel, 8, 0b10, None)]
        ),
        param("batch")
    );
    assert_eq!(
        check(
            &cancel,
            &none,
            &[sub_order_call(BatchKind::Cancel, 7, 0b01, None)]
        ),
        param("mask")
    );
    let slot = OrderRef::Slot {
        version: VersionNo(1),
        slot: Slot(7),
    };
    let claim = intent(Action::Claim { order: slot }, Funding::Wallet);
    assert!(
        check(
            &claim,
            &none,
            &[sub_order_call(BatchKind::Claim, 7, 0, None)]
        )
        .is_ok()
    );
    assert_eq!(
        check(
            &claim,
            &none,
            &[sub_order_call(BatchKind::Claim, 8, 0, None)]
        ),
        param("batch")
    );
    // One sub-order's claim is no call of the book's: the same calldata, named by an index, is not signed.
    let by_index = intent(Action::Claim { order: SUB }, Funding::Wallet);
    assert_eq!(
        check(
            &by_index,
            &none,
            &[sub_order_call(BatchKind::Claim, 7, 0, None)]
        ),
        Err(Refusal::Illegal(Illegal {
            parameter: "order.kind"
        }))
    );
    // A slot is a claim's alone.
    let cancel_slot = intent(Action::Cancel { order: slot }, Funding::Wallet);
    assert_eq!(
        check(
            &cancel_slot,
            &none,
            &[sub_order_call(BatchKind::Cancel, 7, 0b1111, None)]
        ),
        Err(Refusal::Illegal(Illegal {
            parameter: "order.kind"
        }))
    );
}

/// Spec: TRANSACTIONS 5 (check 5: an amend of a sub-order is a modify of its index in its slot, its side the order's as
/// read on chain, the side bit of `batchOf`; check 6: the whole new escrow ≤ maxIn; the side unread: no signature);
/// BACKEND_API 1.5 (a slot for an amend: `order.kind`); OLO_INDEXING 1.2 (a bid's escrow quoteUp(2,000,000, P 2.34467)
/// = 4,689,340)
#[test]
fn a_sub_orders_amend() {
    let amend = amend_intent(SUB);
    let bounds = ConfirmedBounds {
        max_in: Some(u(4_689_340)),
        ..ConfirmedBounds::default()
    };
    let main = |slot: u16, is_bid: bool| {
        [sub_order_call(
            BatchKind::Modify,
            slot,
            0b10,
            Some((Tick(BID), is_bid, 2_000_000)),
        )]
    };
    let mut sided = facts();
    sided.order_side = Some(true);
    let ok = verify_response(&amend, &bounds, &sided, &main(7, true)).unwrap();
    assert_eq!(ok.needs[0].amount, u(4_689_340));
    assert_eq!(
        check(&amend, &bounds, &main(7, true)),
        Err(Refusal::Unverifiable("the order's side"))
    );
    assert_eq!(
        verify_response(&amend, &bounds, &sided, &main(8, true)),
        param("batch")
    );
    assert_eq!(
        verify_response(&amend, &bounds, &sided, &main(7, false)),
        param("batch orders")
    );
    let slot = amend_intent(OrderRef::Slot {
        version: VersionNo(1),
        slot: Slot(7),
    });
    assert_eq!(
        verify_response(&slot, &bounds, &sided, &main(7, true)),
        Err(Refusal::Illegal(Illegal {
            parameter: "order.kind"
        }))
    );
}
