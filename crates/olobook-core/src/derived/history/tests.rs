//! History rows (ALGORITHMS.md 10, 10.1), worked out by hand on market 1 (300 ppm, a 5,000 bps share; P2 is P = 2).

use alloy_primitives::{Address, B256, U256};
use num_bigint::{BigInt, BigUint};

use super::*;
use crate::derived::fixtures::*;
use crate::protocol::ids::{MarketId, Tick, VersionNo};
use crate::state::test_support::logs::*;

fn u(v: u64) -> U256 {
    U256::from(v)
}

fn r(num: i64, den: u64) -> Rational {
    Rational::new(BigInt::from(num), BigUint::from(den)).unwrap()
}

/// Spec: ALGORITHMS 10 (Fill: `(block, log_index, sub_index, 0, 0)`, side, price P(tick), base units × 10^q, quote
/// quoteDown(base, tick), rebate per fill; Market order: the take's `(block, log_index, fill_count, 0, 0)`, listed
/// before its fills in descending key order; `taker ≠ router`: a router take is no Market order, any other take is, a
/// contract's as a wallet's)
#[test]
fn a_fill_and_a_market_order() {
    let mut chain = listed();
    place(&mut chain, bob(), P2, false, 1_000_000, 2);
    take(&mut chain, alice(), true, 2, 500_000, 1_000_000, 300);
    let rows = chain.output(chain.number).rows.clone();
    let fill = fill_row(&chain.state, &rows.fills[0]).unwrap();
    let block = chain.number;
    assert_eq!(
        fill.key,
        FullKey {
            block,
            log_index: 0,
            sub_index: 0,
            seq: 0,
            rank: 0
        }
    );
    assert_eq!(
        (fill.is_bid, fill.price.clone(), fill.base, fill.quote),
        (false, r(2, 1), u(500_000), u(1_000_000))
    );
    assert_eq!(fill.rebate, u(150));
    let market = market_order_row(&chain.state, &rows.takes[0])
        .unwrap()
        .unwrap();
    assert_eq!(
        market.key,
        FullKey {
            block,
            log_index: 0,
            sub_index: 1,
            seq: 0,
            rank: 0
        }
    );
    assert!(market.key > fill.key);
    assert_eq!(
        (market.is_buy, market.base, market.quote, market.fee),
        (true, u(500_000), u(1_000_000), u(300))
    );
    let routed = TakeRow {
        taker: router(),
        ..rows.takes[0].clone()
    };
    assert_eq!(market_order_row(&chain.state, &routed).unwrap(), None);
    // A take by a contract that is not the router, an Uncross contract's (not a source, EVENTS.md 2, 3.3) or an uncross
    // by multicall alike, is its owner's Market order.
    let by_contract = TakeRow {
        taker: Address::repeat_byte(0x7e),
        ..rows.takes[0].clone()
    };
    assert_eq!(
        market_order_row(&chain.state, &by_contract)
            .unwrap()
            .map(|row| row.key),
        Some(market.key)
    );
}

/// Spec: ALGORITHMS 10 (a cancel of an order with fills: its Claimed's `claim` row gives a Claim row, base or quote
/// received and the rebate `maker_part`; its `cancel` row a Cancel row of rank 1 with the refund; the side not
/// received or refunded is null); API 6.3 (an amount or null); EVENTS 1.8, 4.8, 4.13
#[test]
fn a_cancel_after_fills_gives_a_claim_and_a_cancel_row() {
    let mut chain = listed();
    place(&mut chain, alice(), P2, false, 1_000_000, 2);
    take(&mut chain, bob(), true, 2, 400_000, 800_000, 240);
    // The cancel: Claimed of the 400,000 filled (proceeds 800,000), then Cancelled of the 600,000 open (OI 4.3).
    let word = |amount| Word::new(P2, false, amount, 2).word();
    chain.ok(&[vec![
        claimed(alice(), word(400_000), u(800_000)),
        cancelled(alice(), word(600_000)),
    ]]);
    let events = &chain.output(chain.number).rows.order_events;
    let rows: Vec<_> = events.iter().flat_map(settle_rows).collect();
    let block = chain.number;
    // proceeds quoteDown(400,000, 2) = 800,000 quote; part floor(240 × 0.5) = 120; refund the ask's 600,000 base.
    let claim = SettleHistory::Claim {
        key: FullKey {
            block,
            log_index: 0,
            sub_index: events[0].sub_index,
            seq: events[0].seq,
            rank: 0,
        },
        is_bid: false,
        base: None,
        quote: Some(u(800_000)),
        rebate: u(120),
    };
    let cancel = SettleHistory::Cancel {
        key: FullKey {
            block,
            log_index: 1,
            sub_index: events[1].sub_index,
            seq: events[1].seq,
            rank: 1,
        },
        is_bid: false,
        base: Some(u(600_000)),
        quote: None,
    };
    assert_eq!(rows, vec![claim, cancel]);
}

/// A router take of market 1 (base token 1, quote token 2) in one transaction, as `takes` holds it.
fn router_take(
    log_index: u32,
    buy: bool,
    in_from: Option<Address>,
    out_to: Option<Address>,
) -> TakeRow {
    TakeRow {
        block_number: 200,
        log_index,
        block_time: T0,
        tx_hash: B256::repeat_byte(0x99),
        market_id: MarketId(1),
        version: VersionNo(1),
        taker: router(),
        owner: alice(),
        is_buy: buy,
        base: u(500_000),
        quote: u(1_000_000),
        fee: u(300),
        fill_count: 2,
        first_tick: Tick(P2),
        last_tick: Tick(P2),
        in_from,
        out_to,
        flows_known: Some(true),
    }
}

/// Spec: ALGORITHMS 10.1 (pay side: tokenIn, amountIn = Σ paid over the takes with `in_from`, payer; receive side
/// with `out_to`; a party that is the router means native ETH, its address null; a side whose takes disagree is not
/// determined); EVENTS 7.3
#[test]
fn a_swap_rows_sides() {
    let chain = listed();
    let w = Address::repeat_byte(0x2e);
    // Two buys: each pays quote + fee = 1,000,300 of the quote token and gets 500,000 base.
    let takes = [
        router_take(3, true, Some(w), Some(w)),
        router_take(5, true, Some(w), Some(w)),
    ];
    let row = swap_row(&chain.state, &takes, &[]).unwrap();
    assert_eq!(
        row.key,
        FullKey {
            block: 200,
            log_index: 5,
            sub_index: 2,
            seq: 0,
            rank: 0
        }
    );
    assert_eq!((row.sender, row.flows_known), (alice(), true));
    let pay = SwapSide {
        token: quote_token(),
        amount: u(2_000_600),
        party: Some(w),
        native: false,
    };
    let receive = SwapSide {
        token: base_token(),
        amount: u(1_000_000),
        party: Some(w),
        native: false,
    };
    assert_eq!((row.pay, row.receive), (Some(pay), Some(receive)));
    // Native ETH in: in_from is the router. A sell's paid is its base, its got quote − fee = 999,700.
    let native = [router_take(3, false, Some(router()), Some(w))];
    let row = swap_row(&chain.state, &native, &[]).unwrap();
    let pay = SwapSide {
        token: base_token(),
        amount: u(500_000),
        party: None,
        native: true,
    };
    let receive = SwapSide {
        token: quote_token(),
        amount: u(999_700),
        party: Some(w),
        native: false,
    };
    assert_eq!((row.pay, row.receive), (Some(pay), Some(receive)));
    // Two payers: the pay side is not determined; the receive side is.
    let mixed = [
        router_take(3, true, Some(w), Some(w)),
        router_take(5, true, Some(bob()), Some(w)),
    ];
    let row = swap_row(&chain.state, &mixed, &[]).unwrap();
    assert_eq!(row.pay, None);
    assert!(row.receive.is_some());
}

/// Spec: ALGORITHMS 10.1 (flowsKnown is false when a router `account_mismatches` row's window `batch_from ..
/// block_number` holds a take's block, in any token; then both sides are null); SCHEMA 4.8
#[test]
fn a_router_mismatch_over_a_takes_block_hides_the_swaps_flows() {
    let chain = listed();
    let w = Address::repeat_byte(0x2e);
    let takes = [
        router_take(3, true, Some(w), Some(w)),
        router_take(5, true, Some(w), Some(w)),
    ];
    // A router mismatch over blocks 190 to 200: no flow there is trusted.
    let window = MismatchWindow {
        account: router(),
        token: crate::protocol::ids::TokenId(2),
        batch_from: 190,
        block: 200,
    };
    let row = swap_row(&chain.state, &takes, &[window]).unwrap();
    assert_eq!((row.flows_known, row.pay, row.receive), (false, None, None));
    // A window that starts at the take's block holds it too.
    let starting = MismatchWindow {
        batch_from: 200,
        block: 205,
        ..window
    };
    assert!(
        !swap_row(&chain.state, &takes, &[starting])
            .unwrap()
            .flows_known
    );
    // Another account's mismatch, or a window that ends before the take, changes nothing.
    let elsewhere = MismatchWindow {
        account: bob(),
        ..window
    };
    let earlier = MismatchWindow {
        block: 199,
        ..window
    };
    assert!(
        swap_row(&chain.state, &takes, &[elsewhere, earlier])
            .unwrap()
            .flows_known
    );
}

/// Spec: ALGORITHMS 10 (a bid's Claim row receives base, its proceeds; the quote side is null; the rebate
/// `maker_part`); API 6.3 (an amount or null); EVENTS 1.8, 4.7
#[test]
fn a_bids_claim_row_receives_base() {
    let mut chain = listed();
    place(&mut chain, bob(), P1, true, 1_000_000, 3);
    // Alice sells 400,000 into the bid at P = 1: quote floor(400,000), fee ceil(120) = 120.
    take(&mut chain, alice(), false, 3, 400_000, 400_000, 120);
    // Bob claims: proceeds 400,000 base; part floor(feeDown(400,000, P1, 300) × 0.5) = floor(120 / 2) = 60.
    let word = Word::new(P1, true, 400_000, 3).word();
    chain.ok(&[vec![claimed(bob(), word, u(400_000))]]);
    let events = &chain.output(chain.number).rows.order_events;
    let rows: Vec<_> = events.iter().flat_map(settle_rows).collect();
    let claim = SettleHistory::Claim {
        key: FullKey {
            block: chain.number,
            log_index: 0,
            sub_index: events[0].sub_index,
            seq: events[0].seq,
            rank: 0,
        },
        is_bid: true,
        base: Some(u(400_000)),
        quote: None,
        rebate: u(60),
    };
    assert_eq!(rows, vec![claim]);
}
