//! The router replayed on OLO_INDEXING 6's worked market, held to OLO_ROUTER's recipes and its errors table.

use alloy_primitives::{Address, U256};

use super::*;
use crate::engine::fixtures::*;
use crate::protocol::ids::MarketId;
use crate::protocol::take_list::PoolEntry;
use crate::state::test_support::logs::*;

fn u(v: u64) -> U256 {
    U256::from(v)
}

fn c1(chain: &Chain) -> U256 {
    Overlay::new(&chain.state)
        .config_word((MarketId(1), crate::protocol::VersionNo(1)))
        .unwrap()
}

fn ctx() -> RouterContext {
    RouterContext {
        router: Address::repeat_byte(0x77),
        book: book(),
        weth: None,
        weth_address: None,
        sender: alice(),
        value: U256::ZERO,
        now: 1_000,
    }
}

fn word(buy: bool, amount: u64, mode_byte: u8, max_left: u64) -> TakeParams {
    TakeParams {
        buy_base: buy,
        amount: u(amount),
        mode: mode_byte,
        max_left: u(max_left),
        router: 0,
        tag: Tag::default(),
    }
}

fn swap(chain: &Chain, take: TakeParams, amount_in: u64, amount_out: u64, pos: u32) -> Swap {
    Swap {
        c: c1(chain),
        take,
        amounts: Amounts {
            amount_in: u(amount_in),
            amount_out: u(amount_out),
        },
        dest: Dest {
            recipient: Address::ZERO,
            deadline: 2_000,
            unwrap: false,
        },
        list: TakeList::pool([PoolEntry {
            pos: Pos(pos),
            tick: if take.buy_base { u32::MAX } else { 0 },
        }])
        .unwrap(),
    }
}

/// Spec: OLO_ROUTER "How an SDK builds a swap" (recipes: exact out buy, "max 2,700,000 / 1,111,000 | buy, base mode, B'
/// = 1,120,000, FOK maxLeft 9,000 | charged 2,627,283 Q; 1,120,000 B received"; exact out sell, "max 500,000 /
/// 1,111,000 | sell, quote mode, 1,134,447 ..., FOK maxLeft 23,447 | charged 480,000 B; 1,125,384 Q received"; exact
/// in, spend 1,111,000 Q: "charged 1,102,521 Q ...; 470,000 B received")
#[test]
fn swaps_charge_and_deliver_as_the_recipes() {
    let chain = worked();
    let mut view = Overlay::new(&chain.state);
    let buy = replay_swap(
        &mut view.clone(),
        &swap(
            &chain,
            word(true, 1_120_000, mode::FOK, 9_000),
            2_700_000,
            1_111_000,
            1,
        ),
        &ctx(),
    )
    .unwrap();
    assert_eq!((buy.charged, buy.received), (u(2_627_283), u(1_120_000)));
    let sell = replay_swap(
        &mut view.clone(),
        &swap(
            &chain,
            word(false, 1_134_447, mode::QUOTE | mode::FOK, 23_447),
            500_000,
            1_111_000,
            2,
        ),
        &ctx(),
    )
    .unwrap();
    assert_eq!((sell.charged, sell.received), (u(480_000), u(1_125_384)));
    // An auto amount: what is left of amountIn, input-sized (a buy's quote mode).
    let auto = replay_swap(
        &mut view,
        &swap(&chain, word(true, 0, mode::QUOTE, 0), 1_111_000, 0, 1),
        &ctx(),
    )
    .unwrap();
    assert_eq!((auto.charged, auto.received), (u(1_102_521), u(470_000)));
}

/// Spec: OLO_ROUTER Interface (errors: Expired, BadHop for a mode bit other than QUOTE and FOK, a tag, an auto amount
/// whose mode is not its side's; HopOverspent; InsufficientOutput; BadValue; NoHops; a route's last hop without
/// TO_RECIPIENT)
#[test]
fn what_the_router_refuses() {
    let chain = worked();
    let view = Overlay::new(&chain.state);
    let run = |s: &Swap, c: &RouterContext| replay_swap(&mut view.clone(), s, c);
    let ok = swap(
        &chain,
        word(true, 1_120_000, mode::FOK, 9_000),
        2_700_000,
        1_111_000,
        1,
    );
    assert!(run(&ok, &ctx()).is_ok());
    assert_eq!(
        run(
            &ok,
            &RouterContext {
                now: 2_001,
                ..ctx()
            }
        ),
        Err(RouterRefusal::Expired)
    );
    assert_eq!(
        run(
            &Swap {
                take: TakeParams {
                    mode: mode::WALLET,
                    ..ok.take
                },
                ..ok.clone()
            },
            &ctx()
        ),
        Err(RouterRefusal::BadHop(0))
    );
    let tagged = TakeParams {
        tag: Tag {
            version: crate::protocol::VersionNo(1),
            ..Tag::default()
        },
        ..ok.take
    };
    assert_eq!(
        run(
            &Swap {
                take: tagged,
                ..ok.clone()
            },
            &ctx()
        ),
        Err(RouterRefusal::BadHop(0))
    );
    let auto_base_buy = swap(&chain, word(true, 0, 0, 0), 2_700_000, 0, 1);
    assert_eq!(run(&auto_base_buy, &ctx()), Err(RouterRefusal::BadHop(0)));
    let mut v = view.clone();
    assert_eq!(
        replay_route(&mut v, ok.amounts, &ok.dest, &[], &ctx()),
        Err(RouterRefusal::NoHops)
    );
    let hop0 = Hop {
        c: ok.c,
        take: TakeParams {
            router: hop::FROM_PAYER,
            ..ok.take
        },
        keep: U256::ZERO,
        list: ok.list.clone(),
        flips: vec![],
    };
    assert_eq!(
        replay_route(&mut v, ok.amounts, &ok.dest, &[hop0], &ctx()),
        Err(RouterRefusal::BadHop(0))
    );
}

/// Spec: OLO_ROUTER Interface (errors: HopOverspent(i), take i paid more than its input's source held;
/// InsufficientOutput, what the swap delivered below amountOut; BadValue, msg.value with weth 0)
#[test]
fn what_the_router_refuses_after_the_take() {
    let chain = worked();
    let view = Overlay::new(&chain.state);
    let run = |s: &Swap, c: &RouterContext| replay_swap(&mut view.clone(), s, c);
    let ok = swap(
        &chain,
        word(true, 1_120_000, mode::FOK, 9_000),
        2_700_000,
        1_111_000,
        1,
    );
    let short = Swap {
        amounts: Amounts {
            amount_in: u(2_000_000),
            amount_out: u(1_111_000),
        },
        ..ok.clone()
    };
    assert_eq!(run(&short, &ctx()), Err(RouterRefusal::HopOverspent(0)));
    let more = Swap {
        amounts: Amounts {
            amount_in: u(2_700_000),
            amount_out: u(1_120_001),
        },
        ..ok.clone()
    };
    assert_eq!(
        run(&more, &ctx()),
        Err(RouterRefusal::InsufficientOutput {
            delivered: u(1_120_000),
            min: u(1_120_001)
        })
    );
    assert_eq!(
        run(
            &ok,
            &RouterContext {
                value: u(1),
                ..ctx()
            }
        ),
        Err(RouterRefusal::BadValue)
    );
}

/// Spec: OLO_ROUTER "Routes" (a split across versions of A/B: [A -> B, FROM_PAYER | TO_RECIPIENT, explicit], [the same,
/// auto: what is left of amountIn]; what the route delivered is the sum of the TO_RECIPIENT hops' outputs); "Takes"
/// (each version a take of its own, at its own fee)
#[test]
fn a_split_across_versions_sums_its_outputs() {
    let mut chain = worked();
    let v2 = crate::state::test_support::logs::Config {
        version: 2,
        ..crate::derived::fixtures::market_config(1, 1, 2, 100)
    };
    chain.ok(&[vec![market_config_set(1, 2, v2.word())]]);
    chain.ok(&[vec![placed(
        bob(),
        maker_word(ASK, false, u(1_000_000), 9, 2),
    )]]);
    let mut view = Overlay::new(&chain.state);
    let c2 = view
        .config_word((MarketId(1), crate::protocol::VersionNo(2)))
        .unwrap();
    let both = hop::FROM_PAYER | hop::TO_RECIPIENT;
    let first = Hop {
        c: c1(&chain),
        take: TakeParams {
            router: both,
            ..word(true, 500_000, 0, 0)
        },
        keep: U256::ZERO,
        list: TakeList::pool([PoolEntry {
            pos: Pos(1),
            tick: ASK,
        }])
        .unwrap(),
        flips: vec![],
    };
    let second = Hop {
        c: c2,
        take: TakeParams {
            router: both,
            ..word(true, 0, mode::QUOTE, 0)
        },
        keep: U256::ZERO,
        list: TakeList::pool([PoolEntry {
            pos: Pos(9),
            tick: ASK,
        }])
        .unwrap(),
        flips: vec![],
    };
    let amounts = Amounts {
        amount_in: u(2_000_000),
        amount_out: U256::ZERO,
    };
    let dest = Dest {
        recipient: Address::ZERO,
        deadline: 2_000,
        unwrap: false,
    };
    let out = replay_route(&mut view, amounts, &dest, &[first, second], &ctx()).unwrap();
    // Hop 0: 500,000 base at P 2.34567 and 50 ppm: Q = 1,172,835, fee ceil(58.64175) = 59, paid 1,172,894.
    assert_eq!(
        (out.takes[0].base, out.takes[0].quote_amount),
        (u(500_000), u(1_172_894))
    );
    // Hop 1 spends the 827,106 left in quote mode at 100 ppm: n1 = floor(827,106 × 10^6 / 1,000,100) = 827,023 and
    // n1 × 100 ≥ (827,106 − 827,023 − 1) × 10^6, so Q* = 827,023; floor(827,023 / 2.34567) = 352,574 units of q 0, Q
    // = 827,022.25458, quote 827,023, fee ceil(82.70) = 83: paid 827,106.
    assert_eq!(
        (out.takes[1].base, out.takes[1].quote_amount),
        (u(352_574), u(827_106))
    );
    assert_eq!((out.charged, out.received), (u(2_000_000), u(852_574)));
}
