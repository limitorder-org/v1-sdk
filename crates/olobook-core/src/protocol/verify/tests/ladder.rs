//! TRANSACTIONS 5 on ladders: the intent's slot for every kind, a modify only for an intent that names its mask, and a
//! cancel of exactly the slot's live sub-orders as the SDK read them (`batchOf`).

use super::*;
use crate::protocol::batch_word::BatchKind;
use crate::protocol::ids::Slot;
use crate::protocol::intent::LadderOrder;
use crate::protocol::params::BatchParams;

const BID: u32 = 34_334_467;

fn param(field: &'static str) -> Result<Verified, Refusal> {
    Err(Refusal::Param {
        field,
        nested: None,
    })
}

fn ladder_on(slot: u16, orders: [Option<LadderOrder>; 4], mask: Option<u8>) -> Intent {
    intent(
        Action::Ladder {
            slot: Slot(slot),
            orders,
            mask,
        },
        Funding::Wallet,
    )
}

fn ladder_intent(orders: [Option<LadderOrder>; 4], mask: Option<u8>) -> Intent {
    ladder_on(7, orders, mask)
}

fn batch_on(
    slot: u16,
    kind: BatchKind,
    mask: u8,
    orders: [Option<LadderOrder>; 4],
    tag: Tag,
) -> UnsignedTx {
    let mut ticks = [Tick(0); 4];
    let mut sides = [false; 4];
    let mut amounts = [U256::ZERO; 4];
    for (i, o) in orders.iter().enumerate() {
        if let Some(o) = o {
            (ticks[i], sides[i], amounts[i]) = (o.tick, o.is_bid, o.amount);
        }
    }
    let p = BatchParams {
        kind,
        slot: Slot(slot),
        flags: 0x02,
        mask,
        ticks,
        sides,
        tag,
    };
    tx(
        TxKind::Main,
        BOOK,
        &Call::Book(BookCall::Op(MarketOp::Batch { k: k(), p, amounts })),
    )
}

fn batch(kind: BatchKind, mask: u8, orders: [Option<LadderOrder>; 4], tag: Tag) -> UnsignedTx {
    batch_on(7, kind, mask, orders, tag)
}

fn ask() -> LadderOrder {
    LadderOrder {
        tick: Tick(ASK),
        is_bid: false,
        amount: u(1_000_000),
    }
}

fn bid() -> LadderOrder {
    LadderOrder {
        tick: Tick(BID),
        is_bid: true,
        amount: u(1_000_000),
    }
}

/// The facts with slot 7's live sub-orders as read.
fn live(mask: u8) -> Facts {
    Facts {
        live_mask: Some(mask),
        ..facts()
    }
}

/// Spec: TRANSACTIONS 5 (check 5 on a ladder: a post naming exactly the intent's orders, a replace not signed; check 8:
/// each token's need is the sum of its new escrows, TRANSACTIONS 2's ladder row)
#[test]
fn a_ladders_post_and_no_replace() {
    let both = [Some(ask()), Some(bid()), None, None];
    let none = ConfirmedBounds::default();
    let post = check(
        &ladder_intent(both, None),
        &none,
        &[batch(BatchKind::Post, 0, both, Tag::default())],
    )
    .unwrap();
    // The ask escrows 1,000,000 base; the bid quoteUp(1,000,000, P 2.34467) = 2,344,670 quote.
    let needs = vec![
        Need {
            token: BASE,
            spender: BOOK,
            amount: u(1_000_000),
        },
        Need {
            token: QUOTE,
            spender: BOOK,
            amount: u(2_344_670),
        },
    ];
    assert_eq!(post.needs, needs);
    let more = [Some(ask()), Some(bid()), Some(ask()), None];
    let refused = check(
        &ladder_intent(both, None),
        &none,
        &[batch(BatchKind::Post, 0, more, Tag::default())],
    );
    assert_eq!(refused, param("batch orders"));
    // TRANSACTIONS 5: a replace is not signed (3, "Ladders": it costs every live sub-order its place in its queue).
    assert_eq!(
        check(
            &ladder_intent(both, None),
            &none,
            &[batch(BatchKind::Replace, 0, both, current())]
        ),
        Err(Refusal::Entry("a replace"))
    );
}

/// Spec: TRANSACTIONS 5 (check 5 on a ladder: a modify is signed only if the intent names its mask, the mask matches
/// the calldata, and every index in the mask matches the intent, otherwise it is refused; a cancel of the resting
/// sub-orders less those the intent keeps, the intent's mask its mask when it names one), 3 ("Ladders")
#[test]
fn a_ladders_modify_and_cancel() {
    let none = ConfirmedBounds::default();
    let raised = LadderOrder {
        amount: u(3_000_000),
        ..bid()
    };
    let modify = [batch(
        BatchKind::Modify,
        0b10,
        [None, Some(raised), None, None],
        current(),
    )];
    let both = [Some(ask()), Some(bid()), None, None];
    let refused = Err(Refusal::Unverifiable("a modify without the intent's mask"));
    assert_eq!(check(&ladder_intent(both, None), &none, &modify), refused);
    let wanted = [Some(ask()), Some(raised), None, None];
    assert!(check(&ladder_intent(wanted, Some(0b10)), &none, &modify).is_ok());
    assert_eq!(
        check(&ladder_intent(wanted, Some(0b11)), &none, &modify),
        param("mask")
    );
    let dropped = [Some(ask()), None, None, None];
    let emptied = param("a modify cannot empty an order");
    assert_eq!(
        check(&ladder_intent(dropped, Some(0b10)), &none, &modify),
        emptied
    );
    assert_eq!(
        check(&ladder_intent(both, Some(0b10)), &none, &modify),
        param("batch orders")
    );
    let cancel = [batch(BatchKind::Cancel, 0b11, [None; 4], current())];
    let emptying = ladder_intent([None; 4], None);
    assert!(verify_response(&emptying, &none, &live(0b11), &cancel).is_ok());
    // An intent that keeps both cancels neither.
    assert_eq!(
        verify_response(&ladder_intent(both, None), &none, &live(0b11), &cancel),
        param("mask")
    );
    // A partial cancel: the resting sub-orders less the one the intent keeps.
    let partial = [batch(BatchKind::Cancel, 0b10, [None; 4], current())];
    assert!(verify_response(&ladder_intent(dropped, None), &none, &live(0b11), &partial).is_ok());
    assert_eq!(
        verify_response(
            &ladder_intent(dropped, Some(0b11)),
            &none,
            &live(0b11),
            &partial
        ),
        param("mask")
    );
}

/// Spec: TRANSACTIONS 5 (check 5: a ladder's parameters are the intent's, its slot among them: a post, a replace, a
/// modify or a cancel of slot 8 for an intent on slot 7 is refused)
#[test]
fn every_ladder_kind_names_the_intents_slot() {
    let none = ConfirmedBounds::default();
    let both = [Some(ask()), Some(bid()), None, None];
    let post = batch_on(8, BatchKind::Post, 0, both, Tag::default());
    assert_eq!(
        check(&ladder_on(7, both, None), &none, &[post]),
        param("slot")
    );
    let replace = batch_on(8, BatchKind::Replace, 0, both, current());
    assert_eq!(
        check(&ladder_on(7, both, None), &none, &[replace]),
        param("slot")
    );
    let raised = LadderOrder {
        amount: u(3_000_000),
        ..bid()
    };
    let modify = batch_on(
        8,
        BatchKind::Modify,
        0b10,
        [None, Some(raised), None, None],
        current(),
    );
    let wanted = [Some(ask()), Some(raised), None, None];
    assert_eq!(
        check(&ladder_on(7, wanted, Some(0b10)), &none, &[modify]),
        param("slot")
    );
    let cancel = batch_on(8, BatchKind::Cancel, 0b11, [None; 4], current());
    assert_eq!(
        verify_response(
            &ladder_on(7, [None; 4], None),
            &none,
            &live(0b11),
            &[cancel]
        ),
        param("slot")
    );
}

/// Spec: TRANSACTIONS 5 (check 5: a ladder that empties the slot cancels exactly its live sub-orders; the live
/// sub-orders unread: no signature)
#[test]
fn a_ladder_cancel_cancels_exactly_the_live_orders() {
    let none = ConfirmedBounds::default();
    let emptying = ladder_intent([None; 4], None);
    let only_first = [batch(BatchKind::Cancel, 0b0001, [None; 4], current())];
    assert_eq!(
        verify_response(&emptying, &none, &live(0b0011), &only_first),
        param("mask")
    );
    assert!(verify_response(&emptying, &none, &live(0b0001), &only_first).is_ok());
    assert_eq!(
        check(&emptying, &none, &only_first),
        Err(Refusal::Unverifiable("the slot's resting sub-orders"))
    );
}

/// A ladder posting an ask and a bid from the wallet: its needs are 1,000,000 base (the ask's stored amount) and
/// quoteUp(1,000,000, P 2.34467) = 2,344,670 quote (OLO_INDEXING 1.2).
fn both_sides() -> (Intent, UnsignedTx) {
    let both = [Some(ask()), Some(bid()), None, None];
    (
        ladder_intent(both, None),
        batch(BatchKind::Post, 0, both, Tag::default()),
    )
}

fn reset(token: Address, spender: Address) -> UnsignedTx {
    tx(
        TxKind::ApproveReset,
        token,
        &Call::Approve {
            spender,
            amount: U256::ZERO,
        },
    )
}

/// Spec: TRANSACTIONS 4 (each token the main pulls from the wallet below its need gets `approve(spender, need)`, after
/// `approve(spender, 0)` for a token that must be reset first; a token whose allowance covers its need gets none) and
/// BACKEND_API 3.6 (the response: one group `[approve_reset?, approve?]` a token, the base token's first, the main
/// last); TRANSACTIONS 5 (check 8: at most the need)
#[test]
fn a_two_token_ladder_approves_each_token_in_its_own_group() {
    let (intent, main) = both_sides();
    let none = ConfirmedBounds::default();
    let (base_need, quote_need) = (u(1_000_000), u(2_344_670));
    let ok = |txs: Vec<UnsignedTx>| check(&intent, &none, &txs).map(|v| v.needs.len());
    assert_eq!(
        ok(vec![
            approve(BASE, BOOK, base_need),
            approve(QUOTE, BOOK, quote_need),
            main.clone()
        ]),
        Ok(2)
    );
    assert_eq!(
        ok(vec![
            reset(BASE, BOOK),
            approve(BASE, BOOK, base_need),
            reset(QUOTE, BOOK),
            approve(QUOTE, BOOK, quote_need),
            main.clone()
        ]),
        Ok(2)
    );
    assert_eq!(
        ok(vec![approve(QUOTE, BOOK, quote_need), main.clone()]),
        Ok(2)
    );
    assert_eq!(
        ok(vec![approve(BASE, BOOK, u(999_999)), main.clone()]),
        Ok(2)
    );
    assert_eq!(ok(vec![main]), Ok(2));
}

/// Spec: BACKEND_API 3.6 and TRANSACTIONS 4 (a group per token the main pulls from
/// the wallet, each once, base before quote; refused when a token appears twice, when the groups are out of order, or
/// when either token's group does not match its own need, the other one right); TRANSACTIONS 5 ("The whole response
/// first": an approve_reset only right before an approve of its token and spender, the main last)
#[test]
fn each_tokens_group_is_held_to_its_own_need_and_place() {
    let (intent, main) = both_sides();
    let none = ConfirmedBounds::default();
    let (base_need, quote_need) = (u(1_000_000), u(2_344_670));
    let run = |txs: Vec<UnsignedTx>| check(&intent, &none, &txs);
    let shape = |why: &'static str| Err(Refusal::Shape(why));
    let base = approve(BASE, BOOK, base_need);
    let quote = approve(QUOTE, BOOK, quote_need);
    assert_eq!(
        run(vec![quote.clone(), base.clone(), main.clone()]),
        shape("the groups' order")
    );
    assert_eq!(
        run(vec![quote.clone(), quote.clone(), main.clone()]),
        shape("a token twice")
    );
    assert_eq!(
        run(vec![
            reset(BASE, BOOK),
            base.clone(),
            base.clone(),
            main.clone()
        ]),
        shape("a token twice")
    );
    let over = approve(QUOTE, BOOK, quote_need + u(1));
    assert_eq!(
        run(vec![base.clone(), over, main.clone()]),
        Err(Refusal::Approval("amount"))
    );
    let elsewhere = approve(BASE, ROUTER, base_need);
    assert_eq!(
        run(vec![elsewhere, quote.clone(), main.clone()]),
        Err(Refusal::Approval("spender"))
    );
    let quote_elsewhere = approve(QUOTE, ROUTER, quote_need);
    assert_eq!(
        run(vec![base.clone(), quote_elsewhere, main.clone()]),
        Err(Refusal::Approval("spender"))
    );
    assert_eq!(
        run(vec![reset(QUOTE, BOOK), base.clone(), main.clone()]),
        Err(Refusal::Approval("reset"))
    );
    assert_eq!(
        run(vec![base.clone(), reset(QUOTE, BOOK), main.clone()]),
        shape("not [(approve_reset?, approve) per token, main]")
    );
    assert_eq!(
        run(vec![base, main, quote]),
        shape("not [(approve_reset?, approve) per token, main]")
    );
}

/// Spec: BACKEND_API 3.6 (a token the main does not pull from the wallet has no
/// group: book_only pulls nothing); TRANSACTIONS 4 (a book entry without a settle flag needs no allowance)
#[test]
fn a_ladder_from_the_book_account_has_no_group() {
    let both = [Some(ask()), Some(bid()), None, None];
    let book_only = Intent {
        funding: Funding::BookOnly,
        ..ladder_intent(both, None)
    };
    let mut post = batch(BatchKind::Post, 0, both, Tag::default());
    let Call::Book(BookCall::Op(MarketOp::Batch { k, mut p, amounts })) =
        crate::protocol::calls::decode_call(crate::protocol::calls::Target::Book, &post.data)
            .unwrap()
    else {
        panic!("a batch")
    };
    p.flags = 0;
    post.data = crate::protocol::calls::encode_call(&Call::Book(BookCall::Op(MarketOp::Batch {
        k,
        p,
        amounts,
    })))
    .unwrap();
    let none = ConfirmedBounds::default();
    assert!(check(&book_only, &none, std::slice::from_ref(&post)).is_ok());
    assert_eq!(
        check(
            &book_only,
            &none,
            &[approve(BASE, BOOK, u(1_000_000)), post]
        ),
        Err(Refusal::Approval("a token the main does not pay"))
    );
}
