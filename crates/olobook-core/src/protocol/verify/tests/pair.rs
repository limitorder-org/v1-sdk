//! TRANSACTIONS 5 on an amend of a Flip to Make leg: the chain decides whether the order is one, a leg is signed only as
//! its strategy's `amendPair`, naming the order's pair, the intent's tick and quantity and the other leg as it is, and any
//! other order only as the clone's `amend`. Pair 12: the bid leg at P 2.34467 in position 9, the ask leg at P 2.34567 in
//! position 20.

use super::*;
use crate::protocol::calls::AmendPair;
use crate::protocol::intent::{OrderRef, Release};
use crate::protocol::params::ModifyParams;

const STRATEGY: Address = Address::repeat_byte(0x5a);
const BID: u32 = 34_334_467;
/// P 2.34466: the bid's new tick.
const LOWER: u32 = 34_334_466;
/// P 2.34568: the ask's new tick.
const HIGHER: u32 = 34_334_568;

fn param(field: &'static str) -> Result<Verified, Refusal> {
    Err(Refusal::Param {
        field,
        nested: None,
    })
}

const NOT_ITS_CALL: Result<Verified, Refusal> = Err(Refusal::Entry(
    "a Flip to Make leg not amended by its strategy's amendPair",
));

const PAIR: PairFacts = PairFacts {
    id: 12,
    live: true,
    bid_pos: Pos(9),
    ask_pos: Pos(20),
    bid_tick: Tick(BID),
    ask_tick: Tick(ASK),
};

/// The facts of an amend of the clone's order on the side `is_bid` names, resting at `tick` in a position bound to
/// `pair`.
fn read(is_bid: bool, tick: u32, pair: Option<PairFacts>) -> Facts {
    Facts {
        order_side: Some(is_bid),
        hosting: Some(HostingFacts {
            strategy: Some(STRATEGY),
            order_tick: Tick(tick),
            pair,
        }),
        ..facts()
    }
}

/// The user's amend through the clone of the order in `pos`, from the clone's account, then the wallet.
fn amend_of(pos: u32, new_tick: u32, quantity: u64) -> Intent {
    let order = OrderRef::Pool {
        version: VersionNo(1),
        pos: Pos(pos),
    };
    Intent {
        via: Some(CLONE),
        ..intent(
            Action::Amend {
                order,
                new_tick: Tick(new_tick),
                new_quantity: u(quantity),
            },
            Funding::BookThenWallet,
        )
    }
}

/// The amend of the ask leg to P 2.34568 with 2,000,000.
fn the_asks() -> (Intent, Facts, AmendPair) {
    let call = AmendPair {
        c: config_of(k(), current()).unwrap(),
        pair_id: 12,
        bid_tick: Tick(BID),
        bid_amount: U256::ZERO,
        ask_tick: Tick(HIGHER),
        ask_amount: u(2_000_000),
        flags: 0x74,
    };
    (
        amend_of(20, HIGHER, 2_000_000),
        read(false, ASK, Some(PAIR)),
        call,
    )
}

fn bounds(max_in: u64) -> ConfirmedBounds {
    ConfirmedBounds {
        max_in: Some(u(max_in)),
        ..ConfirmedBounds::default()
    }
}

fn main_to(to: Address, call: AmendPair) -> UnsignedTx {
    tx(TxKind::Main, to, &Call::Strategy(call))
}

/// The clone's `amend` that the same intent would get, were its order no leg.
fn the_clones(pos: u32, new_tick: u32, quantity: u64) -> UnsignedTx {
    let p = ModifyParams {
        pos: Pos(pos),
        new_tick: Tick(new_tick),
        new_amount: u(quantity),
        flags: 0x04,
        tag: current(),
    };
    let op = MarketOp::Modify { k: k(), p };
    let call = BrokerCall::Op {
        op,
        settlement: None,
    };
    tx(TxKind::Main, CLONE, &Call::Broker(call))
}

/// Spec: TRANSACTIONS 5 (check 2: for an amend of a leg the clone's FlipStrategy; check 5: an `amendPair`'s pair, sides
/// and AUTO; check 6: maxIn against the order's side's whole new escrow), 4 (the approval's spender is the clone, never
/// the strategy)
#[test]
fn a_legs_amend_is_signed_as_its_strategys() {
    let (ask, seen, call) = the_asks();
    // An ask's escrow is its base.
    let txs = [approve(BASE, CLONE, u(2_000_000)), main_to(STRATEGY, call)];
    let ok = verify_response(&ask, &bounds(2_000_000), &seen, &txs).unwrap();
    assert_eq!(ok.main, Call::Strategy(call));
    let needs = vec![Need {
        token: BASE,
        spender: CLONE,
        amount: u(2_000_000),
    }];
    assert_eq!(ok.needs, needs);
    assert_eq!(
        verify_response(&ask, &bounds(1_999_999), &seen, &txs[1..]),
        Err(Refusal::Bound { which: "maxIn" })
    );
    // The strategy pulls nothing: an approval of it is no part of this.
    let to_strategy = [
        approve(BASE, STRATEGY, u(2_000_000)),
        main_to(STRATEGY, call),
    ];
    assert_eq!(
        verify_response(&ask, &bounds(2_000_000), &seen, &to_strategy),
        Err(Refusal::Approval("spender"))
    );
    // The bid: quoteUp(2,000,000, P 2.34466) = 4,689,320 of quote.
    let bid = amend_of(9, LOWER, 2_000_000);
    let call = AmendPair {
        bid_tick: Tick(LOWER),
        bid_amount: u(2_000_000),
        ask_tick: Tick(ASK),
        ask_amount: U256::ZERO,
        ..call
    };
    let seen = read(true, BID, Some(PAIR));
    let run = |max_in: u64| {
        let txs = [approve(QUOTE, CLONE, u(4_689_320)), main_to(STRATEGY, call)];
        verify_response(&bid, &bounds(max_in), &seen, &txs)
    };
    assert_eq!(run(4_689_320).unwrap().needs[0].token, QUOTE);
    assert_eq!(run(4_689_319), Err(Refusal::Bound { which: "maxIn" }));
}

/// The amend of the ask leg signed with `change` made to its call.
fn changed(change: impl Fn(&mut AmendPair)) -> Result<Verified, Refusal> {
    let (ask, seen, mut call) = the_asks();
    change(&mut call);
    verify_response(&ask, &bounds(9_000_000), &seen, &[main_to(STRATEGY, call)])
}

/// Spec: TRANSACTIONS 5 (check 5: an `amendPair`'s pair is the order's, the order's side has the intent's tick and
/// amount, the other side the pair's own tick and amount 0, the word the market's current C)
#[test]
fn a_pairs_amend_that_does_anything_else_is_refused() {
    assert!(changed(|_| ()).is_ok());
    assert_eq!(changed(|c| c.c ^= U256::from(1u8)), param("market word"));
    assert_eq!(changed(|c| c.pair_id = 13), param("pair"));
    assert_eq!(changed(|c| c.ask_tick.0 += 1), param("order"));
    assert_eq!(changed(|c| c.ask_amount = u(2_000_001)), param("order"));
    assert_eq!(changed(|c| c.ask_amount = U256::ZERO), param("order"));
    assert_eq!(changed(|c| c.bid_tick.0 += 1), param("other leg"));
    assert_eq!(changed(|c| c.bid_tick.0 -= 1), param("other leg"));
    assert_eq!(changed(|c| c.bid_amount = u(1)), param("other leg"));
}

/// Spec: TRANSACTIONS 5 (check 5: AUTO as `funding`; an `amendPair`'s probes are not checked)
#[test]
fn a_pairs_amend_settles_as_the_funding_says() {
    assert_eq!(changed(|c| c.flags = 0x70), param("flags"));
    assert_eq!(changed(|c| c.flags = 0x76), param("flags"));
    assert!(changed(|c| c.flags = 0x04).is_ok());
    // From the clone's account alone: no AUTO.
    let (ask, seen, call) = the_asks();
    let account = Intent {
        funding: Funding::BookOnly,
        ..ask
    };
    let run = |flags: u8| {
        let main = main_to(STRATEGY, AmendPair { flags, ..call });
        verify_response(&account, &bounds(9_000_000), &seen, &[main])
    };
    assert!(run(0x70).is_ok());
    assert_eq!(run(0x74), param("flags"));
}

/// Spec: TRANSACTIONS 3 ("Amending a leg": the order's amount is always written, never 0, so that the calldata holds what
/// it spends), 5 (check 6)
#[test]
fn an_amount_of_nothing_is_not_signed() {
    // To the strategy 0 is what rests: at a higher bid tick it would spend what the calldata does not hold.
    let (_, _, call) = the_asks();
    let bid = amend_of(9, BID + 1, 0);
    let call = AmendPair {
        bid_tick: Tick(BID + 1),
        ask_tick: Tick(ASK),
        ask_amount: U256::ZERO,
        ..call
    };
    let seen = read(true, BID, Some(PAIR));
    assert_eq!(
        verify_response(&bid, &bounds(9_000_000), &seen, &[main_to(STRATEGY, call)]),
        Err(Refusal::Entry("an amendPair without the order's amount"))
    );
}

/// Spec: TRANSACTIONS 5 (check 2: that strategy alone, only for an amend of a leg, and none for a clone that has none,
/// or where it was not read; check 4: a leg's entry is its strategy's `amendPair`, never the clone's `amend`)
#[test]
fn a_leg_is_signed_for_its_strategy_alone() {
    let (ask, seen, call) = the_asks();
    let run =
        |facts: &Facts, main: UnsignedTx| verify_response(&ask, &bounds(9_000_000), facts, &[main]);
    let target = Err(Refusal::Target { index: 0 });
    assert_eq!(
        run(&seen, main_to(Address::repeat_byte(0x5b), call)),
        target
    );
    // The clone's `amend` would take the order out of its pair.
    assert_eq!(run(&seen, the_clones(20, HIGHER, 2_000_000)), NOT_ITS_CALL);
    // A clone without a strategy: nothing is a leg.
    let mut without = seen.clone();
    without.hosting = Some(HostingFacts {
        strategy: None,
        order_tick: Tick(ASK),
        pair: None,
    });
    assert_eq!(run(&without, main_to(STRATEGY, call)), target);
    assert!(run(&without, the_clones(20, HIGHER, 2_000_000)).is_ok());
    // Not read: neither form is signed.
    let mut unread = seen.clone();
    unread.hosting = None;
    let refused = Err(Refusal::Unverifiable(
        "whether the order is a Flip to Make leg",
    ));
    assert_eq!(run(&unread, main_to(STRATEGY, call)), refused);
    assert_eq!(run(&unread, the_clones(20, HIGHER, 2_000_000)), refused);
    // The clone is still held to be the user's, and the factory's.
    for (factory_clone, owner) in [(false, USER), (true, Address::repeat_byte(0xab))] {
        let mut foreign = seen.clone();
        foreign.clone = Some(CloneFacts {
            address: CLONE,
            factory_clone,
            owner,
        });
        assert_eq!(run(&foreign, main_to(STRATEGY, call)), target);
    }
    // Any other intent through the clone has no business with the strategy.
    let cancel = Intent {
        action: Action::Cancel {
            order: OrderRef::Pool {
                version: VersionNo(1),
                pos: Pos(20),
            },
        },
        ..ask
    };
    assert_eq!(
        verify_response(
            &cancel,
            &ConfirmedBounds::default(),
            &seen,
            &[main_to(STRATEGY, call)]
        ),
        target
    );
}

/// Spec: TRANSACTIONS 5 (check 4: the clone's `amend` when the order is no leg, the strategy's `amendPair` then
/// refused), 3 ("Amending a leg": a leg is the order at the position, the side and the tick of the live pair its position
/// is bound to)
#[test]
fn an_order_that_is_no_leg_is_signed_as_the_clones_alone() {
    let (ask, _, call) = the_asks();
    let plain = [
        // Bound to no pair; to one that has ended, or lives in another version.
        read(false, ASK, None),
        read(
            false,
            ASK,
            Some(PairFacts {
                live: false,
                ..PAIR
            }),
        ),
        // The pair names another position, or another tick, on the order's side.
        read(
            false,
            ASK,
            Some(PairFacts {
                ask_pos: Pos(21),
                ..PAIR
            }),
        ),
        read(
            false,
            ASK,
            Some(PairFacts {
                ask_tick: Tick(ASK + 1),
                ..PAIR
            }),
        ),
        read(false, ASK + 1, Some(PAIR)),
        // The pair names the position on the other side only.
        read(true, ASK, Some(PAIR)),
    ];
    for facts in plain {
        let run = |main: UnsignedTx| {
            let bounds = bounds(9_000_000);
            verify_response(&ask, &bounds, &facts, &[main])
        };
        assert_eq!(
            run(main_to(STRATEGY, call)),
            Err(Refusal::Target { index: 0 }),
            "{facts:?}"
        );
        assert!(run(the_clones(20, HIGHER, 2_000_000)).is_ok(), "{facts:?}");
    }
}

/// Spec: TRANSACTIONS 5 (the facts are read on the SDK's own node, and the pair is the order's as the chain has it: a
/// build that names another one is refused, and the clone's `amend` with it)
#[test]
fn the_chains_pair_is_the_one_signed_for() {
    // The build names pair 11; on the chain the position is pair 12's.
    let (ask, seen, call) = the_asks();
    let run = |main: UnsignedTx| verify_response(&ask, &bounds(9_000_000), &seen, &[main]);
    let another = AmendPair {
        pair_id: 11,
        ..call
    };
    assert_eq!(run(main_to(STRATEGY, another)), param("pair"));
    assert_eq!(run(the_clones(20, HIGHER, 2_000_000)), NOT_ITS_CALL);
}

/// Spec: TRANSACTIONS 5 (an amend names an order of the market's current version), 2 ("Payouts": an amend through a clone
/// settles into its account, so a release asked to the wallet is refused)
#[test]
fn a_legs_amend_of_an_older_version_or_to_the_wallet_is_refused() {
    let (ask, seen, call) = the_asks();
    let Action::Amend {
        new_tick,
        new_quantity,
        ..
    } = ask.action
    else {
        panic!("an amend")
    };
    let older = Intent {
        action: Action::Amend {
            order: OrderRef::Pool {
                version: VersionNo(2),
                pos: Pos(20),
            },
            new_tick,
            new_quantity,
        },
        ..ask
    };
    let run = |intent: &Intent| {
        verify_response(
            intent,
            &bounds(9_000_000),
            &seen,
            &[main_to(STRATEGY, call)],
        )
    };
    assert_eq!(run(&older), param("version"));
    let to_wallet = Intent {
        release: Some(Release::Wallet),
        ..ask
    };
    assert_eq!(
        run(&to_wallet),
        Err(Refusal::Illegal(Illegal {
            parameter: "release"
        }))
    );
}
