//! TRANSACTIONS 5 on an older version's tag: a tag of the current version
//! is `configOf`'s, an older one is signed only as the SDK proved it by the version's storage, and no bound or need
//! comes from a tag nothing proved; and the probe each entry gives for that proof.

use super::*;
use crate::protocol::ids::Slot;
use crate::protocol::intent::OrderRef;
use crate::protocol::params::{BatchParams, SettleParams};
use crate::protocol::take_list::{BatchGroup, ListItem};

fn param(field: &'static str) -> Result<Verified, Refusal> {
    Err(Refusal::Param {
        field,
        nested: None,
    })
}

fn v2(fee_ppm: u32, maker_bps: u32) -> Tag {
    Tag {
        maker_bps,
        fee_ppm,
        version: VersionNo(2),
    }
}

fn take(p: TakeParams) -> UnsignedTx {
    tx(
        TxKind::Main,
        BOOK,
        &Call::Book(BookCall::Op(MarketOp::Take {
            k: k(),
            list: list(&[(1, ASK)]),
            p,
        })),
    )
}

fn proved(tag: Tag) -> Facts {
    Facts {
        older: Some(tag),
        ..facts()
    }
}

const UNPROVED: Result<Verified, Refusal> = Err(Refusal::Unverifiable("an older version's tag"));

/// Spec: TRANSACTIONS 5 (checks 6 and 8: the bounds and the need from what the SDK verified, never from the response;
/// an older tag no read proves: no signature); TRANSACTIONS 2 ("a bound derived from the ticks": 1,120,000 × 2.34567 =
/// 2,627,150.4, quote 2,627,151, fee ceil(2,627,150.4 × 50 / 10^6) = 132, so 2,627,283)
#[test]
fn an_older_versions_take_is_signed_only_at_its_proved_tag() {
    let then = intent(buy_quantity(1_111_000), Funding::BookThenWallet);
    let bounds = ConfirmedBounds {
        version: Some(VersionNo(2)),
        ..take_bounds()
    };
    let honest = TakeParams {
        mode: mode::FOK | mode::AUTO,
        tag: v2(50, 5_000),
        ..recipe_swap().take
    };
    let inflated = TakeParams {
        tag: v2(1_000_000, 0),
        ..honest
    };
    assert_eq!(
        verify_response(&then, &bounds, &facts(), &[take(honest)]),
        UNPROVED
    );
    let at_proof = proved(v2(50, 5_000));
    let ok = verify_response(&then, &bounds, &at_proof, &[take(honest)]).unwrap();
    let need = Need {
        token: QUOTE,
        spender: BOOK,
        amount: u(2_627_283),
    };
    assert_eq!(ok.needs, vec![need]);
    assert_eq!(
        verify_response(&then, &bounds, &at_proof, &[take(inflated)]),
        param("tag")
    );
    let with_approve = [approve(QUOTE, BOOK, u(5_254_302)), take(inflated)];
    assert_eq!(
        verify_response(&then, &bounds, &at_proof, &with_approve),
        param("tag")
    );
    let other = proved(Tag {
        version: VersionNo(3),
        ..v2(50, 5_000)
    });
    assert_eq!(
        verify_response(&then, &bounds, &other, &[take(honest)]),
        UNPROVED
    );
}

/// Spec: TRANSACTIONS 5 (check 5: the order's version tag; a cancel of version 2's order with any fee in its tag is
/// signed only at the tag its storage proved, and an older tag no read proves gets no signature)
#[test]
fn an_older_orders_cancel_needs_its_tag_proved() {
    let order = OrderRef::Pool {
        version: VersionNo(2),
        pos: Pos(9),
    };
    let cancel = intent(Action::Cancel { order }, Funding::Wallet);
    let main = |tag: Tag| {
        let p = SettleParams {
            pos: Pos(9),
            flags: 0,
            tag,
        };
        [tx(
            TxKind::Main,
            BOOK,
            &Call::Book(BookCall::Op(MarketOp::Cancel { k: k(), p })),
        )]
    };
    let none = ConfirmedBounds::default();
    assert_eq!(check(&cancel, &none, &main(v2(999_999, 1))), UNPROVED);
    let at_proof = proved(v2(50, 5_000));
    assert_eq!(
        verify_response(&cancel, &none, &at_proof, &main(v2(999_999, 1))),
        param("tag")
    );
    assert!(verify_response(&cancel, &none, &at_proof, &main(v2(50, 5_000))).is_ok());
}

/// Spec: v1-core OloTypes.sol (`orderSlot` keys a position by the whole C, `batchSlot` a maker's slot): each entry
/// that names a tag gives the position or the slot whose storage proves it, a list its first item's
#[test]
fn each_entry_names_its_tag_and_where_to_prove_it() {
    let p = TakeParams {
        tag: v2(50, 5_000),
        ..recipe_swap().take
    };
    let book_take = Call::Book(BookCall::Op(MarketOp::Take {
        k: k(),
        list: list(&[(4, ASK), (5, ASK)]),
        p,
    }));
    assert_eq!(
        tag_claim(&book_take, USER),
        Some((v2(50, 5_000), Probe::Pool(Pos(4))))
    );
    let swap = Call::Router(RouterCall::Swap(recipe_swap()));
    assert_eq!(
        tag_claim(&swap, USER),
        Some((current(), Probe::Pool(Pos(1))))
    );
    let group = BatchGroup {
        maker: Address::repeat_byte(0x55),
        slot: Slot(3),
        mask: 0b1,
        ticks: vec![ASK],
    };
    let grouped = Call::Book(BookCall::Op(MarketOp::Take {
        k: k(),
        list: crate::protocol::take_list::TakeList::of([ListItem::Batch(group)]).unwrap(),
        p,
    }));
    let by_group = Probe::Batch {
        maker: Address::repeat_byte(0x55),
        slot: Slot(3),
    };
    assert_eq!(tag_claim(&grouped, USER), Some((v2(50, 5_000), by_group)));
    let batch = Call::Broker(BrokerCall::Op {
        op: MarketOp::Batch {
            k: k(),
            p: BatchParams {
                kind: crate::protocol::batch_word::BatchKind::Cancel,
                slot: Slot(7),
                flags: 0,
                mask: 0b1,
                ticks: [Tick(0); 4],
                sides: [false; 4],
                tag: v2(50, 5_000),
            },
            amounts: [U256::ZERO; 4],
        },
        settlement: None,
    });
    let by_clone = Probe::Batch {
        maker: CLONE,
        slot: Slot(7),
    };
    assert_eq!(tag_claim(&batch, CLONE), Some((v2(50, 5_000), by_clone)));
}
