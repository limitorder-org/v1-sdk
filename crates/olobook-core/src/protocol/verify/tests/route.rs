//! TRANSACTIONS 5 on a take with flips, the one shape of `swapRoute` an SDK signs: OLO_ROUTER's exact-out recipe as one
//! hop whose list names a batch slot, then two pool entries, the second a leg that a flip grows; and on the recipient of
//! either router entry. Each refusal has one thing wrong.

use super::*;
use crate::protocol::ids::Slot;
use crate::protocol::intent::Illegal;
use crate::protocol::take_list::{BatchGroup, ListItem};

const STRATEGY: Address = Address::repeat_byte(0x5a);
const FRIEND: Address = Address::repeat_byte(0x55);
/// OLO_INDEXING 3.1: a batch segment of one group of one order, 3 + 23 + 4 bytes; then the pool segment's 3-byte header
/// and its entries of 8.
const FIRST_ENTRY: u16 = 33;
const LEG_ENTRY: u16 = 41;

fn market() -> Intent {
    intent(buy_quantity(1_111_000), Funding::Wallet)
}

fn flip(entry: u16) -> Flip {
    Flip {
        strategy: STRATEGY,
        pair_id: 7,
        rest_pos: Pos(2),
        probes: 7,
        entry,
        version_tag: 0,
    }
}

fn hop_of_flips(flips: Vec<Flip>) -> Hop {
    let s = recipe_swap();
    let slot = ListItem::Batch(BatchGroup {
        maker: BOOK,
        slot: Slot(1),
        mask: 1,
        ticks: vec![ASK - 1],
    });
    let entry = |pos| {
        ListItem::Pool(PoolEntry {
            pos: Pos(pos),
            tick: ASK,
        })
    };
    Hop {
        c: s.c,
        take: TakeParams {
            router: hop::FROM_PAYER | hop::TO_RECIPIENT | hop::FLIPS,
            ..s.take
        },
        keep: U256::ZERO,
        list: TakeList::of([slot, entry(1), entry(2)]).unwrap(),
        flips,
    }
}

fn route(hops: Vec<Hop>) -> Vec<UnsignedTx> {
    let s = recipe_swap();
    let call = Call::Router(RouterCall::SwapRoute {
        amounts: s.amounts,
        dest: s.dest,
        hops,
    });
    vec![
        approve(QUOTE, ROUTER, u(2_700_000)),
        tx(TxKind::Main, ROUTER, &call),
    ]
}

fn run(change: impl FnOnce(&mut Hop)) -> Result<Verified, Refusal> {
    let mut hop = hop_of_flips(vec![flip(LEG_ENTRY)]);
    change(&mut hop);
    check(&market(), &take_bounds(), &route(vec![hop]))
}

fn param(field: &'static str) -> Result<Verified, Refusal> {
    Err(Refusal::Param {
        field,
        nested: None,
    })
}

/// Spec: TRANSACTIONS 5 (check 5: a swapRoute of exactly one hop, its router bits FROM_PAYER, TO_RECIPIENT and FLIPS,
/// all three, its keep 0, at least one flip; its take word and list held as a swap's; check 8: the router's need is
/// amountIn)
#[test]
fn one_hop_with_flips_is_the_one_route_signed() {
    let ok = run(|_| ()).unwrap();
    assert_eq!(
        ok.needs,
        vec![Need {
            token: QUOTE,
            spender: ROUTER,
            amount: u(2_700_000)
        }]
    );
    let hop = hop_of_flips(vec![flip(LEG_ENTRY)]);
    let refused = check(&market(), &take_bounds(), &route(vec![hop.clone(), hop]));
    assert_eq!(refused, Err(Refusal::Entry("swapRoute")));
    for missing in [hop::FROM_PAYER, hop::TO_RECIPIENT] {
        assert_eq!(run(|h| h.take.router &= !missing), param("take word"));
    }
    // Without FLIPS the hop carries none (OLO_ROUTER, "Interface").
    let plain = run(|h| {
        h.take.router &= !hop::FLIPS;
        h.flips.clear();
    });
    assert_eq!(plain, param("take word"));
    assert_eq!(run(|h| h.take.router |= 0x08), param("take word"));
    assert_eq!(run(|h| h.keep = u(1)), param("keep"));
    assert_eq!(run(|h| h.flips.clear()), param("flips"));
}

/// Spec: TRANSACTIONS 5 (check 5: a swapRoute's version the market's current one, the only one whose hop runs flips),
/// even where the SDK proved the older version's tag
#[test]
fn a_hop_with_flips_is_of_the_current_version() {
    let newer = Tag {
        fee_ppm: 60,
        version: VersionNo(2),
        ..current()
    };
    let mut moved = facts();
    moved.market.current = newer;
    moved.older = Some(current());
    let txs = route(vec![hop_of_flips(vec![flip(LEG_ENTRY)])]);
    assert_eq!(
        verify_response(&market(), &take_bounds(), &moved, &txs),
        param("version")
    );
    let swap = swap_txs(recipe_swap());
    assert!(verify_response(&market(), &take_bounds(), &moved, &swap).is_ok());
}

/// Spec: TRANSACTIONS 5 (check 5: the entry of each flip the byte offset at which a pool entry of one of the list's
/// kind-0 segments starts, so that what the router rewrites is that entry's position and never a tick); OLO_INDEXING
/// 3.1 (the segments' layout)
#[test]
fn a_flips_entry_starts_a_pool_entry() {
    assert!(run(|h| h.flips[0].entry = FIRST_ENTRY).is_ok());
    // The list's first byte, the batch group, the pool segment's header, a byte into an entry, an entry's tick.
    for entry in [0, 3, 30, FIRST_ENTRY + 1, FIRST_ENTRY + 4] {
        assert_eq!(
            run(|h| h.flips[0].entry = entry),
            param("flip entry"),
            "{entry}"
        );
    }
    // The last leg's tick: 8 bytes from there run past the list, which is no router calldata at all.
    let past = run(|h| h.flips[0].entry = LEG_ENTRY + 4);
    assert!(matches!(past, Err(Refusal::Decode { index: 1, .. })));
    // One wrong among several.
    let mixed = run(|h| h.flips = vec![flip(FIRST_ENTRY), flip(LEG_ENTRY - 4)]);
    assert_eq!(mixed, param("flip entry"));
}

/// Spec: TRANSACTIONS 5 (check 5: a call carries no more flips than the intent's maxFlips, when it names one; the most
/// a builder puts in a call is its own choice, and no check knows it)
#[test]
fn a_call_carries_no_more_flips_than_the_intent_allows() {
    let two = route(vec![hop_of_flips(vec![flip(FIRST_ENTRY), flip(LEG_ENTRY)])]);
    let most = |max_flips| Intent {
        max_flips,
        ..market()
    };
    assert!(check(&most(Some(2)), &take_bounds(), &two).is_ok());
    assert_eq!(
        check(&most(Some(1)), &take_bounds(), &two),
        param("maxFlips")
    );
    assert_eq!(
        check(&most(Some(0)), &take_bounds(), &two),
        param("maxFlips")
    );
    let many = route(vec![hop_of_flips(vec![flip(LEG_ENTRY); 65])]);
    // The 64 of a quote and a build is no check's: an intent that names more, or none, is held to that alone.
    for allowed in [None, Some(65)] {
        assert!(check(&most(allowed), &take_bounds(), &many).is_ok());
    }
    assert_eq!(
        check(&most(Some(64)), &take_bounds(), &many),
        param("maxFlips")
    );
    // A swap carries none: any limit allows it.
    assert!(check(&most(Some(0)), &take_bounds(), &swap_txs(recipe_swap())).is_ok());
}

/// Spec: TRANSACTIONS 5 (check 5: a route's take word and list held as a swap's are; check 6: every entry within
/// limitTick, amountIn, amountOut, A above 0)
#[test]
fn a_routes_take_is_held_as_a_swaps() {
    let bound = |which| Err(Refusal::Bound { which });
    assert_eq!(run(|h| h.take.buy_base = false), param("side"));
    let past = run(|h| {
        let far = ListItem::Pool(PoolEntry {
            pos: Pos(3),
            tick: ASK + 1,
        });
        h.list = TakeList::of(h.list.items().chain([far])).unwrap();
    });
    assert_eq!(past, bound("limitTick"));
    // The router's auto amount, which a swap build sends (BACKEND_API 3.7): never signed.
    assert_eq!(run(|h| h.take.amount = U256::ZERO), bound("A > 0"));
    let tight = ConfirmedBounds {
        max_in: Some(u(2_699_999)),
        ..take_bounds()
    };
    let txs = route(vec![hop_of_flips(vec![flip(LEG_ENTRY)])]);
    assert_eq!(check(&market(), &tight, &txs), bound("maxIn"));
}

/// The recipe's swap and its route, each paying `to`.
fn paying(to: Address) -> [Vec<UnsignedTx>; 2] {
    let s = recipe_swap();
    let dest = Dest {
        recipient: to,
        ..s.dest
    };
    let hops = vec![hop_of_flips(vec![flip(LEG_ENTRY)])];
    let amounts = s.amounts;
    let calls = [
        RouterCall::Swap(Swap { dest, ..s }),
        RouterCall::SwapRoute {
            amounts,
            dest,
            hops,
        },
    ];
    calls.map(|call| {
        vec![
            approve(QUOTE, ROUTER, u(2_700_000)),
            tx(TxKind::Main, ROUTER, &Call::Router(call)),
        ]
    })
}

/// Spec: TRANSACTIONS 5 (check 7: a router call's recipient is the one the intent names, and without one the user, or 0,
/// which is the sender); OLO_ROUTER "Interface" (`dest`: a recipient of 0 is the sender)
#[test]
fn the_recipient_is_the_one_the_intent_names() {
    let names = |recipient| Intent {
        recipient,
        ..market()
    };
    let check = |i: Intent, to: Address| {
        paying(to).map(|txs| super::check(&i, &take_bounds(), &txs).map(|_| ()))
    };
    let refused = [Err(Refusal::Recipient), Err(Refusal::Recipient)];
    assert_eq!(check(names(Some(FRIEND)), FRIEND), [Ok(()), Ok(())]);
    assert_eq!(check(names(None), FRIEND), refused);
    // Named, the output may go to nobody else: not to a stranger, not to the user, by name or as 0.
    for other in [Address::repeat_byte(0x66), USER, Address::ZERO] {
        assert_eq!(check(names(Some(FRIEND)), other), refused, "{other}");
    }
    // The user, named or not, by its address or as 0.
    for named in [None, Some(USER)] {
        assert_eq!(check(names(named), USER), [Ok(()), Ok(())]);
        assert_eq!(check(names(named), Address::ZERO), [Ok(()), Ok(())]);
    }
    // The zero address names nobody (TRANSACTIONS 3, "Recipient"): 0 in the call is the user.
    assert_eq!(check(names(Some(Address::ZERO)), Address::ZERO), refused);
}

/// Spec: TRANSACTIONS 5 (checks 5 and 7: an intent that names a recipient, a maxFlips or native ETH for a request that
/// reads none is not signed), 1 (`recipient` and `maxFlips` are read by the router rows); BACKEND_API 3.6 (`nativeIn`
/// and `nativeOut` too)
#[test]
fn what_the_router_rows_alone_read_is_not_signed_elsewhere() {
    let p = TakeParams {
        tag: current(),
        ..recipe_swap().take
    };
    let op = MarketOp::Take {
        k: k(),
        list: list(&[(1, ASK)]),
        p,
    };
    let main = [tx(TxKind::Main, BOOK, &Call::Book(BookCall::Op(op)))];
    let from_the_book = intent(buy_quantity(1_111_000), Funding::BookOnly);
    assert!(check(&from_the_book, &book_bounds(), &main).is_ok());
    let mut named = [from_the_book; 4];
    named[0].recipient = Some(USER);
    named[1].max_flips = Some(0);
    named[2].native_in = true;
    named[3].native_out = true;
    let names = ["recipient", "maxFlips", "nativeIn", "nativeOut"];
    for (named, parameter) in named.iter().zip(names) {
        let refused = Err(Refusal::Illegal(Illegal { parameter }));
        assert_eq!(check(named, &book_bounds(), &main), refused);
    }
}
