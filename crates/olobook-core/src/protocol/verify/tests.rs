//! TRANSACTIONS 5 on responses built by hand with this layer's encoders, one tampered field at a time: each check has a
//! response it passes and one it refuses. Market 1 (tokens 1 and 2, spacing 1, minQuote 1), its current version 1 at
//! 50 ppm and a 5,000 bps share; tick 34,334,567 is P 2.34567 (OLO_INDEXING 6's worked market).

mod account;
mod bounds;
mod ladder;
mod maker;
mod pair;
mod route;
mod swap;
mod versions;

use alloy_primitives::{Address, U256};

use super::*;
use crate::protocol::calls::{BookCall, BrokerCall, Call, RouterCall, Swap, encode_call};
use crate::protocol::ids::{Pos, Tick, VersionNo};
use crate::protocol::intent::{
    Action, Amount, ApprovalMode, Funding, OrderType, Side, TimeInForce,
};
use crate::protocol::params::{TakeParams, config_of, hop, mode};
use crate::protocol::router_words::{Amounts, Dest, Flip, Hop};
use crate::protocol::take_list::{PoolEntry, TakeList};

const USER: Address = Address::repeat_byte(0xaa);
const BOOK: Address = Address::repeat_byte(0xb0);
const ROUTER: Address = Address::repeat_byte(0x77);
const CLONE: Address = Address::repeat_byte(0xc1);
const BASE: Address = Address::repeat_byte(0x01);
const QUOTE: Address = Address::repeat_byte(0x02);
const ASK: u32 = 34_334_567;

fn u(v: u64) -> U256 {
    U256::from(v)
}

/// Market 1's K: baseId 1 | quoteId 2 << 32 | spacing 1 << 64 | minQuote 1 << 74 | marketId 1 << 224.
fn k() -> U256 {
    U256::from(1u8)
        | (U256::from(2u8) << 32)
        | (U256::from(1u8) << 64)
        | (U256::from(1u8) << 74)
        | (U256::from(1u8) << 224)
}

fn current() -> Tag {
    Tag {
        maker_bps: 5_000,
        fee_ppm: 50,
        version: VersionNo(1),
    }
}

fn facts() -> Facts {
    Facts {
        chain_id: 56,
        book: BOOK,
        router: ROUTER,
        weth: None,
        market: MarketFacts {
            id: MarketId(1),
            k: k(),
            base: TokenId(1),
            quote: TokenId(2),
            base_address: BASE,
            quote_address: QUOTE,
            current: current(),
        },
        clone: Some(CloneFacts {
            address: CLONE,
            factory_clone: true,
            owner: USER,
        }),
        order_side: None,
        hosting: None,
        live_mask: None,
        older: None,
        fee_on_transfer: BTreeSet::new(),
        now: 1_000,
    }
}

fn intent(action: Action, funding: Funding) -> Intent {
    Intent {
        chain_id: 56,
        from: USER,
        market: MarketId(1),
        action,
        funding,
        via: None,
        release: None,
        approval: ApprovalMode::Exact,
        native_in: false,
        native_out: false,
        recipient: None,
        max_flips: None,
    }
}

fn buy_quantity(x: u64) -> Action {
    Action::Order {
        side: Side::Buy,
        order_type: OrderType::Market,
        time_in_force: None,
        amount: Amount::Quantity(u(x)),
    }
}

fn limit_buy(x: u64, maker_only: bool) -> Action {
    let (order_type, time_in_force) = if maker_only {
        (OrderType::LimitMaker, None)
    } else {
        (OrderType::Limit, Some(TimeInForce::Gtc))
    };
    Action::Order {
        side: Side::Buy,
        order_type,
        time_in_force,
        amount: Amount::Quantity(u(x)),
    }
}

fn tx(kind: TxKind, to: Address, call: &Call) -> UnsignedTx {
    UnsignedTx {
        kind,
        chain_id: 56,
        from: USER,
        to,
        value: U256::ZERO,
        data: encode_call(call).unwrap(),
    }
}

fn approve(token: Address, spender: Address, amount: U256) -> UnsignedTx {
    tx(TxKind::Approve, token, &Call::Approve { spender, amount })
}

fn list(entries: &[(u32, u32)]) -> TakeList {
    TakeList::pool(entries.iter().map(|&(pos, tick)| PoolEntry {
        pos: Pos(pos),
        tick,
    }))
    .unwrap()
}

/// OLO_ROUTER's exact-out recipe: buy exactly 1,111,000 base with B' = 1,120,000, FOK maxLeft 9,000, amountIn
/// 2,700,000.
fn recipe_swap() -> Swap {
    Swap {
        c: config_of(k(), current()).unwrap(),
        take: TakeParams {
            buy_base: true,
            amount: u(1_120_000),
            mode: mode::FOK,
            max_left: u(9_000),
            router: 0,
            tag: Tag::default(),
        },
        amounts: Amounts {
            amount_in: u(2_700_000),
            amount_out: u(1_111_000),
        },
        dest: Dest {
            recipient: Address::ZERO,
            deadline: 2_000,
            unwrap: false,
        },
        list: list(&[(1, ASK)]),
    }
}

fn take_bounds() -> ConfirmedBounds {
    ConfirmedBounds {
        limit_tick: Some(Tick(ASK)),
        version: Some(VersionNo(1)),
        max_in: Some(u(2_700_000)),
        min_out: Some(u(1_111_000)),
        max_extra_out: Some(u(9_000)),
        deadline: Some(5_000),
        ..ConfirmedBounds::default()
    }
}

/// `take_bounds` for a take of the book's own entries, which read no deadline (TRANSACTIONS 1).
fn book_bounds() -> ConfirmedBounds {
    ConfirmedBounds {
        deadline: None,
        ..take_bounds()
    }
}

fn swap_txs(s: Swap) -> Vec<UnsignedTx> {
    vec![
        approve(QUOTE, ROUTER, u(2_700_000)),
        tx(TxKind::Main, ROUTER, &Call::Router(RouterCall::Swap(s))),
    ]
}

fn check(i: &Intent, b: &ConfirmedBounds, txs: &[UnsignedTx]) -> Result<Verified, Refusal> {
    verify_response(i, b, &facts(), txs)
}

/// Spec: TRANSACTIONS 5 ("The whole response first": groups of [approve_reset?, approve], then one main, last; an
/// approve_reset only right before the approve, same token and spender, amount 0; check 1, chainId and from);
/// BACKEND_API 3.6 (a group a token the main pulls from the wallet, then the main)
#[test]
fn the_response_is_accepted_whole_or_not_at_all() {
    let market = intent(buy_quantity(1_111_000), Funding::Wallet);
    let txs = swap_txs(recipe_swap());
    assert!(check(&market, &take_bounds(), &txs).is_ok());
    let reversed: Vec<_> = txs.iter().rev().cloned().collect();
    assert_eq!(
        check(&market, &take_bounds(), &reversed),
        Err(Refusal::Shape(
            "not [(approve_reset?, approve) per token, main]"
        ))
    );
    let two_mains = vec![txs[1].clone(), txs[1].clone()];
    assert!(matches!(
        check(&market, &take_bounds(), &two_mains),
        Err(Refusal::Shape(_))
    ));
    let reset = tx(
        TxKind::ApproveReset,
        QUOTE,
        &Call::Approve {
            spender: ROUTER,
            amount: U256::ZERO,
        },
    );
    assert!(
        check(
            &market,
            &take_bounds(),
            &[reset.clone(), txs[0].clone(), txs[1].clone()]
        )
        .is_ok()
    );
    let loose = tx(
        TxKind::ApproveReset,
        QUOTE,
        &Call::Approve {
            spender: ROUTER,
            amount: u(1),
        },
    );
    assert_eq!(
        check(
            &market,
            &take_bounds(),
            &[loose, txs[0].clone(), txs[1].clone()]
        ),
        Err(Refusal::Approval("reset"))
    );
    assert!(matches!(
        check(&market, &take_bounds(), &[reset, txs[1].clone()]),
        Err(Refusal::Shape(_))
    ));
    let mut chain = txs.clone();
    chain[1].chain_id = 1;
    assert_eq!(
        check(&market, &take_bounds(), &chain),
        Err(Refusal::Chain { index: 1 })
    );
    let mut sender = txs;
    sender[0].from = BOOK;
    assert_eq!(
        check(&market, &take_bounds(), &sender),
        Err(Refusal::Sender { index: 0 })
    );
}

/// Spec: TRANSACTIONS 5 (check 2: the configured book or router, or the user's clone whose code is the factory's clone
/// and whose owner() is from; check 3: value 0 except a native swap's amountIn; check 4: a form the checks do not
/// know is refused)
#[test]
fn the_target_and_the_value() {
    let market = intent(buy_quantity(1_111_000), Funding::Wallet);
    let mut elsewhere = swap_txs(recipe_swap());
    elsewhere[1].to = Address::repeat_byte(0x99);
    assert_eq!(
        check(&market, &take_bounds(), &elsewhere),
        Err(Refusal::Target { index: 1 })
    );
    let mut valued = swap_txs(recipe_swap());
    valued[1].value = u(1);
    assert_eq!(
        check(&market, &take_bounds(), &valued),
        Err(Refusal::Value { index: 1 })
    );
    let mut approve_value = swap_txs(recipe_swap());
    approve_value[0].value = u(1);
    assert_eq!(
        check(&market, &take_bounds(), &approve_value),
        Err(Refusal::Value { index: 0 })
    );
    // A book take's calldata sent to the router: no router entry.
    let book_take = Call::Book(BookCall::Op(MarketOp::Take {
        k: k(),
        list: list(&[(1, ASK)]),
        p: recipe_swap().take,
    }));
    let wrong = vec![tx(TxKind::Main, ROUTER, &book_take)];
    assert!(matches!(
        check(&market, &take_bounds(), &wrong),
        Err(Refusal::Decode { index: 0, .. })
    ));
    // A clone that is not the factory's, or not the user's.
    let clone_take = Intent {
        via: Some(CLONE),
        ..intent(buy_quantity(1_111_000), Funding::BookOnly)
    };
    let p = TakeParams {
        tag: current(),
        ..recipe_swap().take
    };
    let op = MarketOp::Take {
        k: k(),
        list: list(&[(1, ASK)]),
        p,
    };
    let main = vec![tx(
        TxKind::Main,
        CLONE,
        &Call::Broker(BrokerCall::Op {
            op,
            settlement: None,
        }),
    )];
    assert!(check(&clone_take, &book_bounds(), &main).is_ok());
    let mut bad = facts();
    bad.clone = Some(CloneFacts {
        address: CLONE,
        factory_clone: false,
        owner: USER,
    });
    assert_eq!(
        verify_response(&clone_take, &book_bounds(), &bad, &main),
        Err(Refusal::Target { index: 0 })
    );
    bad.clone = Some(CloneFacts {
        address: CLONE,
        factory_clone: true,
        owner: BOOK,
    });
    assert_eq!(
        verify_response(&clone_take, &book_bounds(), &bad, &main),
        Err(Refusal::Target { index: 0 })
    );
}

use crate::protocol::market_op::MarketOp;

/// Spec: TRANSACTIONS 5 (check 1: `chainId` is the configured chain's; the response is held to the user's own intent,
/// and an intent made for another chain is not this configuration's)
#[test]
fn an_intent_for_another_chain_is_refused() {
    let elsewhere = Intent {
        chain_id: 1,
        ..intent(buy_quantity(1_111_000), Funding::Wallet)
    };
    assert_eq!(
        check(&elsewhere, &take_bounds(), &swap_txs(recipe_swap())),
        Err(Refusal::Chain { index: 0 })
    );
}
