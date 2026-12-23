//! TRANSACTIONS 5 on takes: the router's swap (checks 4-8) and the book's take (checks 4, 5, 6, 8).

use super::*;
use crate::protocol::calls::{Permit, Settlement};
use crate::protocol::ops_stream::OpsStream;

fn market() -> Intent {
    intent(buy_quantity(1_111_000), Funding::Wallet)
}

fn run(s: Swap) -> Result<Verified, Refusal> {
    check(&market(), &take_bounds(), &swap_txs(s))
}

fn param(field: &'static str) -> Result<Verified, Refusal> {
    Err(Refusal::Param {
        field,
        nested: None,
    })
}

fn bound(which: &'static str) -> Result<Verified, Refusal> {
    Err(Refusal::Bound { which })
}

fn with_take(take: TakeParams) -> Swap {
    Swap {
        take,
        ..recipe_swap()
    }
}

/// Spec: TRANSACTIONS 5 (check 4: the entry the row allows; a permit entry is refused; swapRoute, TRANSACTIONS 3)
#[test]
fn a_swaps_entry() {
    assert!(run(recipe_swap()).is_ok());
    let permit = Permit {
        token: QUOTE,
        value: u(1),
        deadline: u(1),
        v: 27,
        r: Default::default(),
        s: Default::default(),
    };
    let with_permit = Call::Router(RouterCall::SwapWithPermit(recipe_swap(), permit));
    assert_eq!(
        check(
            &market(),
            &take_bounds(),
            &[tx(TxKind::Main, ROUTER, &with_permit)]
        ),
        Err(Refusal::PermitEntry)
    );
    let s = recipe_swap();
    let route = Call::Router(RouterCall::SwapRoute {
        amounts: s.amounts,
        dest: s.dest,
        hops: vec![],
    });
    assert_eq!(
        check(
            &market(),
            &take_bounds(),
            &[tx(TxKind::Main, ROUTER, &route)]
        ),
        Err(Refusal::Entry("swapRoute"))
    );
}

/// Spec: TRANSACTIONS 5 (check 5: the market word names the request's market with the confirmed version's tag; the
/// side, the mode bits and FOK)
#[test]
fn a_swaps_parameters() {
    let id_bits: U256 = U256::from(u32::MAX) << 224usize;
    let market2 = (k() & !id_bits) | (U256::from(2u8) << 224usize);
    assert_eq!(
        run(Swap {
            c: config_of(market2, current()).unwrap(),
            ..recipe_swap()
        }),
        param("market word")
    );
    let v2 = Tag {
        version: VersionNo(2),
        ..current()
    };
    assert_eq!(
        run(Swap {
            c: config_of(k(), v2).unwrap(),
            ..recipe_swap()
        }),
        param("version")
    );
    let fee = Tag {
        fee_ppm: 60,
        ..current()
    };
    assert_eq!(
        run(Swap {
            c: config_of(k(), fee).unwrap(),
            ..recipe_swap()
        }),
        param("tag")
    );
    assert_eq!(
        run(with_take(TakeParams {
            buy_base: false,
            ..recipe_swap().take
        })),
        param("side")
    );
    let no_fok = TakeParams {
        mode: 0,
        max_left: U256::ZERO,
        ..recipe_swap().take
    };
    assert_eq!(run(with_take(no_fok)), param("mode"));
}

/// Spec: TRANSACTIONS 5 (check 6: every entry within limitTick; A > 0, A and maxLeft within the confirmed rounding,
/// BACKEND_API 3.5's table)
#[test]
fn a_swaps_take_bounds() {
    assert_eq!(
        run(Swap {
            list: list(&[(1, ASK + 1)]),
            ..recipe_swap()
        }),
        bound("limitTick")
    );
    let wide = TakeParams {
        amount: u(1_120_001),
        max_left: u(9_001),
        ..recipe_swap().take
    };
    assert_eq!(run(with_take(wide)), bound("maxExtraOut"));
    assert_eq!(
        run(with_take(TakeParams {
            max_left: u(9_001),
            ..recipe_swap().take
        })),
        bound("maxExtraOut")
    );
    let zero = TakeParams {
        amount: U256::ZERO,
        max_left: U256::ZERO,
        ..recipe_swap().take
    };
    assert_eq!(run(with_take(zero)), bound("A > 0"));
}

/// Spec: TRANSACTIONS 5 (check 6: amountIn ≤ maxIn, amountOut ≥ minOut and ≥ X, the deadline in the future and at most
/// the user's; a bound the user did not confirm means no signature), 1 (each refused by the bound's name)
#[test]
fn a_swaps_router_bounds() {
    let much = Amounts {
        amount_in: u(2_700_001),
        amount_out: u(1_111_000),
    };
    assert_eq!(
        run(Swap {
            amounts: much,
            ..recipe_swap()
        }),
        bound("maxIn")
    );
    let short = Amounts {
        amount_in: u(2_700_000),
        amount_out: u(1_110_999),
    };
    assert_eq!(
        run(Swap {
            amounts: short,
            ..recipe_swap()
        }),
        bound("amounts")
    );
    let past = Dest {
        deadline: 1_000,
        ..recipe_swap().dest
    };
    assert_eq!(
        run(Swap {
            dest: past,
            ..recipe_swap()
        }),
        bound("deadline")
    );
    let late = Dest {
        deadline: 5_001,
        ..recipe_swap().dest
    };
    assert_eq!(
        run(Swap {
            dest: late,
            ..recipe_swap()
        }),
        bound("deadline")
    );
    let unconfirmed = ConfirmedBounds {
        max_extra_out: None,
        ..take_bounds()
    };
    let refused = Err(Refusal::Unconfirmed {
        bound: "maxExtraOut",
    });
    assert_eq!(
        check(&market(), &unconfirmed, &swap_txs(recipe_swap())),
        refused
    );
    let no_version = ConfirmedBounds {
        version: None,
        ..take_bounds()
    };
    let refused = Err(Refusal::Unconfirmed { bound: "version" });
    assert_eq!(
        check(&market(), &no_version, &swap_txs(recipe_swap())),
        refused
    );
}

/// Spec: TRANSACTIONS 5 (check 7: a router call's recipient the user or 0, its unwrap bit as the user asked)
#[test]
fn a_swaps_recipient_and_unwrap() {
    assert!(
        run(Swap {
            dest: Dest {
                recipient: USER,
                ..recipe_swap().dest
            },
            ..recipe_swap()
        })
        .is_ok()
    );
    let thief = Dest {
        recipient: Address::repeat_byte(0x66),
        ..recipe_swap().dest
    };
    assert_eq!(
        run(Swap {
            dest: thief,
            ..recipe_swap()
        }),
        Err(Refusal::Recipient)
    );
    let unwrap = Dest {
        unwrap: true,
        ..recipe_swap().dest
    };
    assert_eq!(
        run(Swap {
            dest: unwrap,
            ..recipe_swap()
        }),
        Err(Refusal::Unwrap)
    );
}

/// Spec: TRANSACTIONS 5 (check 3: value 0, except a router swap of native ETH in, whose value is its amountIn; check 8:
/// it needs no approval); TRANSACTIONS 2 (native ETH in: msg.value = amountIn)
#[test]
fn a_native_swaps_value() {
    let mut weth = facts();
    weth.weth = Some(TokenId(2));
    let native = Intent {
        native_in: true,
        ..market()
    };
    let mut main = tx(
        TxKind::Main,
        ROUTER,
        &Call::Router(RouterCall::Swap(recipe_swap())),
    );
    main.value = u(2_700_000);
    assert!(verify_response(&native, &take_bounds(), &weth, std::slice::from_ref(&main)).is_ok());
    let with_approve = vec![approve(QUOTE, ROUTER, u(2_700_000)), main.clone()];
    let refused = verify_response(&native, &take_bounds(), &weth, &with_approve);
    assert!(matches!(refused, Err(Refusal::Approval(_))));
    main.value = u(2_699_999);
    let refused = verify_response(&native, &take_bounds(), &weth, std::slice::from_ref(&main));
    assert_eq!(refused, Err(Refusal::Value { index: 0 }));
}

/// Spec: TRANSACTIONS 5 (check 8: an approve's target is the token, its spender the expected contract, its amount at
/// most the need, unlimited only when the user asked); TRANSACTIONS 4 (the router's need is amountIn)
#[test]
fn a_swaps_approval() {
    let main = tx(
        TxKind::Main,
        ROUTER,
        &Call::Router(RouterCall::Swap(recipe_swap())),
    );
    let ok = check(
        &market(),
        &take_bounds(),
        &[approve(QUOTE, ROUTER, u(2_700_000)), main.clone()],
    )
    .unwrap();
    assert_eq!(
        ok.needs,
        vec![Need {
            token: QUOTE,
            spender: ROUTER,
            amount: u(2_700_000)
        }]
    );
    let run = |a: UnsignedTx, i: &Intent| check(i, &take_bounds(), &[a, main.clone()]);
    assert_eq!(
        run(approve(QUOTE, BOOK, u(2_700_000)), &market()),
        Err(Refusal::Approval("spender"))
    );
    assert_eq!(
        run(approve(QUOTE, ROUTER, u(2_700_001)), &market()),
        Err(Refusal::Approval("amount"))
    );
    let other = Err(Refusal::Approval("a token the main does not pay"));
    assert_eq!(run(approve(BASE, ROUTER, u(1)), &market()), other);
    let unlimited = Intent {
        approval: ApprovalMode::Unlimited,
        ..market()
    };
    assert!(run(approve(QUOTE, ROUTER, U256::MAX), &unlimited).is_ok());
}

fn take_call(p: TakeParams) -> Call {
    Call::Book(BookCall::Op(MarketOp::Take {
        k: k(),
        list: list(&[(1, ASK)]),
        p,
    }))
}

fn book_take(mode_byte: u8) -> TakeParams {
    TakeParams {
        mode: mode_byte,
        tag: current(),
        ..recipe_swap().take
    }
}

/// Spec: TRANSACTIONS 5 (check 5: settle flags matching funding; check 8: a book entry with AUTO needs the book's
/// allowance for its maxIn, TRANSACTIONS 4, here the ticks' bound of a base-mode buy); TRANSACTIONS 2 (book take rows)
#[test]
fn a_book_take_then_wallet() {
    let then = intent(buy_quantity(1_111_000), Funding::BookThenWallet);
    let main = tx(
        TxKind::Main,
        BOOK,
        &take_call(book_take(mode::FOK | mode::AUTO)),
    );
    // The ticks' bound: 1,120,000 at P 2.34567 is 2,627,150.4, so ceil 2,627,151 + ceil(131.36) = 2,627,283.
    let need = u(2_627_283);
    let ok = check(
        &then,
        &book_bounds(),
        &[approve(QUOTE, BOOK, need), main.clone()],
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
    let over = check(
        &then,
        &book_bounds(),
        &[approve(QUOTE, BOOK, need + u(1)), main],
    );
    assert_eq!(over, Err(Refusal::Approval("amount")));
    let wallet_bits = tx(
        TxKind::Main,
        BOOK,
        &take_call(book_take(mode::FOK | mode::WALLET)),
    );
    assert_eq!(check(&then, &book_bounds(), &[wallet_bits]), param("mode"));
}

/// Spec: TRANSACTIONS 5 (check 5: a book_only take carries no settle flag, its version's tag; check 8: no approval
/// without a flag); TRANSACTIONS 4 (a book entry without a settle flag: no allowance)
#[test]
fn a_book_only_take() {
    let only = intent(buy_quantity(1_111_000), Funding::BookOnly);
    let main = tx(TxKind::Main, BOOK, &take_call(book_take(mode::FOK)));
    assert!(check(&only, &book_bounds(), std::slice::from_ref(&main)).is_ok());
    let approved = check(
        &only,
        &book_bounds(),
        &[approve(QUOTE, BOOK, u(2_627_283)), main],
    );
    assert!(matches!(approved, Err(Refusal::Approval(_))));
    let old = TakeParams {
        tag: Tag {
            version: VersionNo(2),
            ..current()
        },
        ..book_take(mode::FOK)
    };
    assert_eq!(
        check(
            &only,
            &book_bounds(),
            &[tx(TxKind::Main, BOOK, &take_call(old))]
        ),
        param("version")
    );
}

/// Spec: TRANSACTIONS 5 (check 4: a form the checks do not know is refused; check 5: "the same check runs on every
/// operation nested in the call", takeAndPay, multicall and runBulk being forms no intent builds)
#[test]
fn forms_no_intent_builds_are_refused() {
    let only = intent(buy_quantity(1_111_000), Funding::BookOnly);
    let p = book_take(mode::FOK);
    let pay = Call::Book(BookCall::TakeAndPay {
        k: k(),
        list: list(&[(1, ASK)]),
        p,
        to: USER,
    });
    assert!(matches!(
        check(&only, &take_bounds(), &[tx(TxKind::Main, BOOK, &pay)]),
        Err(Refusal::Entry(_))
    ));
    let multicall = Call::Book(BookCall::Multicall {
        settle: 0,
        stream: OpsStream {
            header: vec![k()],
            ops: vec![],
        },
    });
    assert!(matches!(
        check(&only, &take_bounds(), &[tx(TxKind::Main, BOOK, &multicall)]),
        Err(Refusal::Entry(_))
    ));
    let clone = Intent {
        via: Some(CLONE),
        ..only
    };
    let op = MarketOp::Take {
        k: k(),
        list: list(&[(1, ASK)]),
        p,
    };
    let bulk = Call::Broker(BrokerCall::RunBulk {
        settlement: Settlement::Internal,
        ops: vec![op],
    });
    assert!(matches!(
        check(&clone, &take_bounds(), &[tx(TxKind::Main, CLONE, &bulk)]),
        Err(Refusal::Entry(_))
    ));
}

/// Spec: TRANSACTIONS 5 (check 4: a form the checks do not know is refused); IBROKER (a clone's
/// `claimToAmendRest(k, claimParams, modifyParams)`, three words, and `ownerSeries(bytes[])`, entries no intent builds)
#[test]
fn a_clones_entries_the_checks_do_not_know_are_refused() {
    let clone = Intent {
        via: Some(CLONE),
        ..intent(buy_quantity(1_111_000), Funding::BookOnly)
    };
    let raw = |signature: &str, words: &[U256]| {
        let mut data = alloy_primitives::keccak256(signature)[..4].to_vec();
        for word in words {
            data.extend(word.to_be_bytes::<32>());
        }
        UnsignedTx {
            kind: TxKind::Main,
            chain_id: 56,
            from: USER,
            to: CLONE,
            value: U256::ZERO,
            data,
        }
    };
    let amend_rest = raw(
        "claimToAmendRest(uint256,uint256,uint256)",
        &[k(), u(1), u(2)],
    );
    assert!(matches!(
        check(&clone, &take_bounds(), &[amend_rest]),
        Err(Refusal::Decode { index: 0, .. })
    ));
    // An empty array: its offset, 32, then its length, 0.
    let series = raw("ownerSeries(bytes[])", &[u(32), U256::ZERO]);
    assert!(matches!(
        check(&clone, &take_bounds(), &[series]),
        Err(Refusal::Decode { index: 0, .. })
    ));
}

/// Spec: TRANSACTIONS 5 (check 7: a router call's unwrap bit as the user asked, and set only on WETH out)
#[test]
fn the_unwrap_bit_is_the_users() {
    let mut weth_out = facts();
    // The recipe buys base: token 1 is the output.
    weth_out.weth = Some(TokenId(1));
    let unwrap = Swap {
        dest: Dest {
            unwrap: true,
            ..recipe_swap().dest
        },
        ..recipe_swap()
    };
    let wants = Intent {
        native_out: true,
        ..market()
    };
    let txs = swap_txs(unwrap);
    assert!(verify_response(&wants, &take_bounds(), &weth_out, &txs).is_ok());
    assert_eq!(
        verify_response(&market(), &take_bounds(), &weth_out, &txs),
        Err(Refusal::Unwrap)
    );
    assert_eq!(
        verify_response(&wants, &take_bounds(), &weth_out, &swap_txs(recipe_swap())),
        Err(Refusal::Unwrap)
    );
}

/// A wallet's FOK buy for 2,700,000 quote through the router (BACKEND_API 3.2: exact in, maxUnspent), and its bounds.
fn quote_buy() -> (Intent, ConfirmedBounds) {
    let q = 2_700_000u64;
    let buy = intent(
        Action::Order {
            side: Side::Buy,
            order_type: OrderType::Market,
            time_in_force: Some(TimeInForce::Fok),
            amount: Amount::QuoteOrderQty(u(q)),
        },
        Funding::Wallet,
    );
    let bounds = ConfirmedBounds {
        limit_tick: Some(Tick(ASK)),
        version: Some(VersionNo(1)),
        max_in: Some(u(q + 10)),
        min_out: Some(u(1)),
        max_unspent: Some(u(1_000)),
        deadline: Some(5_000),
        ..ConfirmedBounds::default()
    };
    (buy, bounds)
}

fn quote_swap(a: u64, max_left: u64, amount_in: u64) -> Vec<UnsignedTx> {
    let s = Swap {
        take: TakeParams {
            buy_base: true,
            amount: u(a),
            mode: mode::QUOTE | mode::FOK,
            max_left: u(max_left),
            router: 0,
            tag: Tag::default(),
        },
        amounts: Amounts {
            amount_in: u(amount_in),
            amount_out: u(1),
        },
        ..recipe_swap()
    };
    vec![
        approve(QUOTE, ROUTER, u(amount_in)),
        tx(TxKind::Main, ROUTER, &Call::Router(RouterCall::Swap(s))),
    ]
}

/// Spec: BACKEND_API 3.5 (the maxUnspent row: a quote buy's `A ≤ Q`, with FOK `A − maxLeft ≥ Q − maxUnspent`; on the
/// router `amountIn ≤ Q` too, the user's quote at most); TRANSACTIONS 5 (check 6)
#[test]
fn a_quote_buys_rounding_on_the_router() {
    let (buy, bounds) = quote_buy();
    let q = 2_700_000;
    assert!(check(&buy, &bounds, &quote_swap(q, 1_000, q)).is_ok());
    assert_eq!(
        check(&buy, &bounds, &quote_swap(q, 1_001, q)),
        bound("maxUnspent")
    );
    assert_eq!(
        check(&buy, &bounds, &quote_swap(q + 1, 0, q)),
        bound("maxUnspent")
    );
    // amountIn of Q + 1 is within maxIn (Q + 10), but past the user's quote.
    assert_eq!(
        check(&buy, &bounds, &quote_swap(q, 0, q + 1)),
        bound("amounts")
    );
}

/// Spec: TRANSACTIONS 5 (checks 4 and 5: a swap's take word is the request's, with no router bits, FLIPS among them,
/// and no tag, which the router writes itself); OLO_ROUTER Interface (a take word's bits 198-205 and its tag)
#[test]
fn a_swaps_take_word_carries_no_router_bits_or_tag() {
    let flips = TakeParams {
        router: 0x04,
        ..recipe_swap().take
    };
    assert_eq!(run(with_take(flips)), param("take word"));
    let tagged = TakeParams {
        tag: current(),
        ..recipe_swap().take
    };
    assert_eq!(run(with_take(tagged)), param("take word"));
}

/// Spec: TRANSACTIONS 5 ("The whole response first": an approve_reset only right before the approve, same token and
/// spender, amount 0; check 8: at most the need, or unlimited when the user asked)
#[test]
fn an_approve_reset_and_an_unlimited_approve() {
    let txs = swap_txs(recipe_swap());
    let reset = |token: Address, spender: Address| {
        tx(
            TxKind::ApproveReset,
            token,
            &Call::Approve {
                spender,
                amount: U256::ZERO,
            },
        )
    };
    let shape = |r: UnsignedTx| vec![r, txs[0].clone(), txs[1].clone()];
    assert!(check(&market(), &take_bounds(), &shape(reset(QUOTE, ROUTER))).is_ok());
    let refused = Err(Refusal::Approval("reset"));
    assert_eq!(
        check(&market(), &take_bounds(), &shape(reset(QUOTE, BOOK))),
        refused
    );
    assert_eq!(
        check(&market(), &take_bounds(), &shape(reset(BASE, ROUTER))),
        refused
    );
    let unlimited = Intent {
        approval: ApprovalMode::Unlimited,
        ..market()
    };
    let with = |amount: U256| vec![approve(QUOTE, ROUTER, amount), txs[1].clone()];
    assert!(check(&unlimited, &take_bounds(), &with(U256::MAX)).is_ok());
    assert_eq!(
        check(&unlimited, &take_bounds(), &with(u(2_700_001))),
        Err(Refusal::Approval("amount"))
    );
}

/// Spec: TRANSACTIONS 5 ("the SDK's own configuration also lists the output tokens its caller knows to take a fee on
/// transfer", empty unless the caller gives one; check 6: on a router call, a minOut above 0 on such an output token
/// is refused); TRANSACTIONS 2 ("Output tokens that take a fee on transfer": only its nominal amount is enforced)
#[test]
fn a_hard_min_out_on_a_fee_on_transfer_output_is_not_signed() {
    let txs = swap_txs(recipe_swap());
    let flagged = |token: u32| Facts {
        fee_on_transfer: BTreeSet::from([TokenId(token)]),
        ..facts()
    };
    assert!(verify_response(&market(), &take_bounds(), &facts(), &txs).is_ok());
    // The buy's output is the base, token 1; the quote, token 2, is its input.
    assert_eq!(
        verify_response(&market(), &take_bounds(), &flagged(1), &txs),
        bound("minOut")
    );
    assert!(verify_response(&market(), &take_bounds(), &flagged(2), &txs).is_ok());
    let none_held = ConfirmedBounds {
        min_out: Some(U256::ZERO),
        ..take_bounds()
    };
    assert!(verify_response(&market(), &none_held, &flagged(1), &txs).is_ok());
}

/// Spec: TRANSACTIONS 5 (check 8: all ones only when the user asked for unlimited)
#[test]
fn an_unlimited_approve_nobody_asked_for_is_not_signed() {
    let main = swap_txs(recipe_swap()).pop().unwrap();
    assert_eq!(
        check(
            &market(),
            &take_bounds(),
            &[approve(QUOTE, ROUTER, U256::MAX), main]
        ),
        Err(Refusal::Approval("amount"))
    );
}

/// Spec: TRANSACTIONS 5 (check 7: the unwrap bit is set only on WETH out; check 3: native ETH in stands for WETH alone)
#[test]
fn native_eth_stands_for_weth_alone() {
    let out = Intent {
        native_out: true,
        ..market()
    };
    let unwrap = Swap {
        dest: Dest {
            unwrap: true,
            ..recipe_swap().dest
        },
        ..recipe_swap()
    };
    let paid = Intent {
        native_in: true,
        ..market()
    };
    let mut main = tx(
        TxKind::Main,
        ROUTER,
        &Call::Router(RouterCall::Swap(recipe_swap())),
    );
    main.value = u(2_700_000);
    // The recipe buys token 1 with token 2.
    for weth in [None, Some(TokenId(2))] {
        let f = Facts { weth, ..facts() };
        assert_eq!(
            verify_response(&out, &take_bounds(), &f, &swap_txs(unwrap.clone())),
            Err(Refusal::Unwrap)
        );
    }
    for weth in [None, Some(TokenId(1))] {
        let f = Facts { weth, ..facts() };
        let r = verify_response(&paid, &take_bounds(), &f, std::slice::from_ref(&main));
        assert_eq!(r, Err(Refusal::Unverifiable("native input")));
    }
}
