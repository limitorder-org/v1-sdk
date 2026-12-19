//! A ladder's call against its slot (TRANSACTIONS 3, "Ladders"; 5, check 5): a post of an empty slot, a modify of
//! exactly the changed indices under the request's mask, a cancel of exactly the dropped ones, no replace, changes with
//! drops refused; each built call signed by the checks before signing, which read the slot's resting sub-orders.

use super::*;
use crate::protocol::batch_word::BatchKind;

const ASK0: u32 = ASK + 10;
const BID1: u32 = BID - 10;

fn ask0() -> LadderOrder {
    LadderOrder {
        is_bid: false,
        tick: Tick(ASK0),
        amount: u(1_000_000),
    }
}

fn bid1(amount: u64) -> LadderOrder {
    LadderOrder {
        is_bid: true,
        tick: Tick(BID1),
        amount: u(amount),
    }
}

/// Alice's slot 7: an ask of 1,000,000 at index 0 and a bid of 2,000,000 at index 1, both resting.
fn slot() -> Chain {
    let mut chain = worked();
    post(
        &mut chain,
        alice(),
        7,
        [
            Some((ASK0, false, u(1_000_000))),
            Some((BID1, true, u(2_000_000))),
            None,
            None,
        ],
    );
    chain
}

fn ladder(orders: [Option<LadderOrder>; 4], mask: Option<u8>) -> Intent {
    intent(
        Action::Ladder {
            slot: Slot(7),
            orders,
            mask,
        },
        Funding::BookOnly,
    )
}

/// The batch call a build makes: its kind and mask.
fn kind_and_mask(b: &Build) -> (BatchKind, u8) {
    let Call::Book(BookCall::Op(MarketOp::Batch { p, .. })) = &b.main else {
        panic!("a manageBatchSubs: {:?}", b.main)
    };
    (p.kind, p.mask)
}

fn ladder_build(chain: &Chain, i: &Intent) -> Result<Build, BuildError> {
    build(
        &Overlay::new(&chain.state),
        i,
        &ConfirmedBounds::default(),
        &ctx(),
    )
}

fn signed(chain: &Chain, i: &Intent, b: &Build) -> Result<(), Refusal> {
    checked(verify_with(
        chain,
        i,
        &ConfirmedBounds::default(),
        b,
        None,
        Some(0b11),
    ))
}

/// Spec: TRANSACTIONS 3 ("Ladders": a modify of exactly the changed indices, built only when the request's mask is
/// them: a preview without one, refused with another, never corrected), 5 (check 5: a modify signed only under the
/// intent's mask); BACKEND_API 1.5 (a ladder's modify without its mask: a preview; another mask: -1100 `mask`)
#[test]
fn a_modify_is_built_only_under_the_mask_of_its_changes() {
    let chain = slot();
    let orders = [Some(ask0()), Some(bid1(3_000_000)), None, None];
    let b = ladder_build(&chain, &ladder(orders, Some(0b10))).unwrap();
    assert_eq!(kind_and_mask(&b), (BatchKind::Modify, 0b10));
    assert_eq!(signed(&chain, &ladder(orders, Some(0b10)), &b), Ok(()));
    assert_eq!(
        built(ladder_build(&chain, &ladder(orders, None))),
        Err(BuildError::Preview {
            missing: vec!["mask"]
        })
    );
    for wrong in [0b11, 0b01, 0b100] {
        assert_eq!(
            built(ladder_build(&chain, &ladder(orders, Some(wrong)))),
            Err(BuildError::Illegal(Illegal { parameter: "mask" })),
            "{wrong:#b}"
        );
    }
}

/// Spec: TRANSACTIONS 3 ("Ladders": a change of side is a modify, which settles a sub-order on its old side and rests
/// it on its new one, core OloBookBatches; more than half of the levels changed is a modify too: v1 builds no
/// replace), 5 (check 5)
#[test]
fn a_change_of_side_or_of_most_levels_is_a_modify() {
    let chain = slot();
    let flipped = LadderOrder {
        is_bid: false,
        tick: Tick(ASK0 + 10),
        amount: u(1_000_000),
    };
    let side = [Some(ask0()), Some(flipped), None, None];
    let b = ladder_build(&chain, &ladder(side, Some(0b10))).unwrap();
    assert_eq!(kind_and_mask(&b), (BatchKind::Modify, 0b10));
    assert_eq!(signed(&chain, &ladder(side, Some(0b10)), &b), Ok(()));
    let moved = LadderOrder {
        tick: Tick(ASK0 + 1),
        ..ask0()
    };
    let both = [Some(moved), Some(bid1(3_000_000)), None, None];
    let b = ladder_build(&chain, &ladder(both, Some(0b11))).unwrap();
    assert_eq!(kind_and_mask(&b), (BatchKind::Modify, 0b11));
    assert_eq!(signed(&chain, &ladder(both, Some(0b11)), &b), Ok(()));
}

/// Spec: TRANSACTIONS 3 ("Ladders": indices dropped and none changed, a cancel of exactly the dropped ones, the others
/// left as they are; a mask, when given, the cancel's sub-orders), 5 (check 5: a cancel's mask the resting sub-orders
/// less the indices the intent keeps, each kept one resting)
#[test]
fn dropping_some_levels_cancels_exactly_those() {
    let chain = slot();
    let keep_ask = [Some(ask0()), None, None, None];
    for mask in [None, Some(0b10)] {
        let i = ladder(keep_ask, mask);
        let b = ladder_build(&chain, &i).unwrap();
        assert_eq!(kind_and_mask(&b), (BatchKind::Cancel, 0b10), "{mask:?}");
        assert_eq!(signed(&chain, &i, &b), Ok(()), "{mask:?}");
    }
    assert_eq!(
        built(ladder_build(&chain, &ladder(keep_ask, Some(0b11)))),
        Err(BuildError::Illegal(Illegal { parameter: "mask" }))
    );
    let keep_bid = [None, Some(bid1(2_000_000)), None, None];
    let b = ladder_build(&chain, &ladder(keep_bid, None)).unwrap();
    assert_eq!(kind_and_mask(&b), (BatchKind::Cancel, 0b01));
    assert_eq!(signed(&chain, &ladder(keep_bid, None), &b), Ok(()));
    // A cancel that would also take a kept sub-order is not signed.
    let both = ladder_build(&chain, &ladder([None; 4], None)).unwrap();
    assert_eq!(kind_and_mask(&both), (BatchKind::Cancel, 0b11));
    assert!(signed(&chain, &ladder(keep_ask, None), &both).is_err());
}

/// Spec: TRANSACTIONS 3 ("Ladders": indices changed and others dropped, refused as two transactions, -1100 `type`: the
/// drops cancelled first, then the rest changed)
#[test]
fn changing_some_levels_and_dropping_others_is_refused() {
    let chain = slot();
    let moved = LadderOrder {
        tick: Tick(ASK0 + 1),
        ..ask0()
    };
    for mask in [None, Some(0b01), Some(0b11)] {
        assert_eq!(
            built(ladder_build(
                &chain,
                &ladder([Some(moved), None, None, None], mask)
            )),
            Err(BuildError::TwoTransactions),
            "{mask:?}"
        );
    }
}

/// Spec: TRANSACTIONS 5 (check 5: a replace is not signed: it settles every live sub-order and rests them all again,
/// each losing its place in its queue), 3 ("Ladders": v1 builds none)
#[test]
fn a_replace_is_not_signed() {
    let chain = slot();
    let orders = [Some(ask0()), Some(bid1(3_000_000)), None, None];
    let i = ladder(orders, Some(0b10));
    let mut b = ladder_build(&chain, &i).unwrap();
    let Call::Book(BookCall::Op(MarketOp::Batch { p, amounts, .. })) = &mut b.main else {
        panic!("a manageBatchSubs")
    };
    p.kind = BatchKind::Replace;
    p.mask = 0;
    *amounts = [u(1_000_000), u(3_000_000), U256::ZERO, U256::ZERO];
    p.ticks = [Tick(ASK0), Tick(BID1), Tick(0), Tick(0)];
    p.sides = [false, true, false, false];
    assert!(matches!(signed(&chain, &i, &b), Err(Refusal::Entry(_))));
}

/// Market 1 moved to version 2, its fee 100 ppm: the slots' sub-orders stay in version 1, each version's slot its own.
fn to_version_two(chain: &mut Chain) {
    let v2 = crate::state::test_support::logs::Config {
        version: 2,
        ..crate::derived::fixtures::market_config(1, 1, 2, 100)
    };
    chain.ok(&[vec![market_config_set(1, 2, v2.word())]]);
}

/// Alice's slot 7 of an ask of 1,000 at the ask's tick, index 0, which Bob buys whole: the 1,000 units of the pool
/// take at that tick (`a_claim_with_nothing_to_claim_is_refused`), its quote 2,346 and its fee 1.
fn filled_whole() -> Chain {
    let mut chain = worked();
    post(
        &mut chain,
        alice(),
        7,
        [Some((ASK, false, u(1_000))), None, None, None],
    );
    let bought = TakeEv {
        key: market_key(1, 1),
        taker: bob(),
        buy: true,
        count: 1,
        base: 1_000,
        quote: 2_346,
        fee: 1,
        fills: batch_fills(alice(), 7, &[(0, 0, 1_000)]),
    };
    chain.ok(&[vec![bought.ev()]]);
    chain
}

/// Spec: TRANSACTIONS 3 ("Ladders": a slot that rests in an older version, a sub-order there with open units, is
/// refused with -1100 `type` whatever the request, its sub-orders there cancelled first, each by its own cancel), 5
/// (check 5: a ladder's call carries the current version's tag); BACKEND_API 1.5 (-1100 `type`)
#[test]
fn a_slot_resting_in_an_older_version_is_refused_whatever_the_request() {
    let mut chain = slot();
    to_version_two(&mut chain);
    let same = [Some(ask0()), Some(bid1(2_000_000)), None, None];
    let moved = [Some(ask0()), Some(bid1(3_000_000)), None, None];
    for (orders, mask) in [
        ([None; 4], None),
        (same, None),
        (moved, None),
        (moved, Some(0b11)),
    ] {
        assert_eq!(
            built(ladder_build(&chain, &ladder(orders, mask))),
            Err(BuildError::TwoTransactions),
            "{orders:?}"
        );
    }
}

/// Spec: TRANSACTIONS 3 ("Ladders": sub-orders filled whole in an older version do not rest there and hold nothing of
/// the current one, the book keying each version's slot by its own market word, core `OloSlots.batchSlot`; a slot
/// empty in the current version is a post), 5 (check 5: a post names exactly the intent's orders, in the current
/// version, its tag the current one's as the SDK reads it)
#[test]
fn sub_orders_filled_whole_in_an_older_version_leave_the_current_slot_free() {
    let mut chain = filled_whole();
    to_version_two(&mut chain);
    let i = ladder([None, Some(bid1(2_000_000)), None, None], None);
    let b = ladder_build(&chain, &i).unwrap();
    assert_eq!(kind_and_mask(&b), (BatchKind::Post, 0));
    assert_eq!(
        checked(verify_with(
            &chain,
            &i,
            &ConfirmedBounds::default(),
            &b,
            None,
            Some(0)
        )),
        Ok(())
    );
}

/// Spec: TRANSACTIONS 3 ("Ladders": a sub-order filled whole holds its index until a claim pays it, the book counting it
/// live, so a slot whose sub-orders in the current version are all filled whole is not empty, core `OloBookBatches`
/// `SlotBusy`: an order named is a modify, which requires its mask, the sub-order filled whole left as it is), 5 (check
/// 5: a modify signed under the intent's mask)
#[test]
fn a_slot_of_sub_orders_filled_whole_is_modified_not_posted() {
    let chain = filled_whole();
    let orders = [None, Some(bid1(2_000_000)), None, None];
    assert_eq!(
        built(ladder_build(&chain, &ladder(orders, None))),
        Err(BuildError::Preview {
            missing: vec!["mask"]
        })
    );
    let i = ladder(orders, Some(0b10));
    let b = ladder_build(&chain, &i).unwrap();
    assert_eq!(kind_and_mask(&b), (BatchKind::Modify, 0b10));
    assert_eq!(
        checked(verify_with(
            &chain,
            &i,
            &ConfirmedBounds::default(),
            &b,
            None,
            Some(0)
        )),
        Ok(())
    );
}
