//! Periphery logs and the transaction epilogue (EVENTS.md 1.5, 2, 5, 7.3, 7.4): the checks that write anomalies and
//! change nothing, a log no source emits, unknown router flows and an unattributed broker transfer.

use alloy_primitives::{Address, U256};

use super::logs::*;
use super::market::config;
use super::periphery_logs::*;
use super::pool::P1;
use crate::protocol::topics as t;
use crate::state::DeploymentConfig;
use crate::state::error::{ApplyError, InputFault};
use crate::state::rows::AnomalyKind;

pub(super) fn owner() -> Address {
    Address::repeat_byte(0x0a)
}
pub(super) fn clone() -> Address {
    Address::repeat_byte(0xc1)
}
pub(super) fn factory() -> Address {
    Address::repeat_byte(0xf1)
}
pub(super) fn flip_factory() -> Address {
    Address::repeat_byte(0xf2)
}
pub(super) fn router() -> Address {
    Address::repeat_byte(0x77)
}

/// Market 1 listed on a deployment with every source.
fn sources() -> Chain {
    let mut chain = Chain::with(DeploymentConfig {
        chain_id: 56,
        book: book(),
        router: Some(router()),
        broker_factory: Some(factory()),
        flip_factory: Some(flip_factory()),
    });
    chain.ok(&[vec![
        global_fee_floor_set(50),
        global_maker_share_set(5_000),
        market_listed(1, base_token(), quote_token(), config(1, 1).word()),
    ]]);
    chain
}

/// Market 1 listed, and clone C of owner O registered, on a deployment with every source.
pub(super) fn deployed() -> Chain {
    let mut chain = sources();
    let created = vec![
        by(clone(), clone_initialized(owner())),
        by(factory(), broker_created(owner(), clone())),
    ];
    chain.block_from(&[created]).unwrap();
    chain
}

/// Spec: EVENTS 2.1 (`BrokerFactory.createWith` with a FlipStrategyFactory module: the strategy's PolicySet,
/// Initialized and StrategyCreated, then the clone's DelegateAdded per seat, its Initialized and BrokerCreated, in one
/// transaction; the prologue registers the clone, then the strategy, before the transaction's first log, so every log
/// finds what it names), 5.3, 5.4 (the seat as logged), 5.5 (a known clone's strategy and its policy)
#[test]
fn a_clone_created_with_its_strategy_seated() {
    let mut chain = sources();
    let s = Address::repeat_byte(0x5a);
    let out = chain
        .block_from(&[vec![
            by(s, policy_set(true, 70_000)),
            by(s, strategy_initialized(owner(), clone())),
            by(flip_factory(), strategy_created(owner(), clone(), s)),
            by(clone(), delegate_added(s, u64::MAX, 1, 9, true)),
            by(clone(), clone_initialized(owner())),
            by(factory(), broker_created(owner(), clone())),
        ]])
        .unwrap();
    assert!(out.rows.anomalies.is_empty());
    let book = chain.state.book();
    let broker = book.broker(clone()).unwrap();
    assert_eq!((broker.owner, broker.strategy), (owner(), Some(s)));
    let strategy = book.strategy(s).unwrap();
    assert_eq!(
        (
            strategy.broker,
            strategy.enabled,
            strategy.min_eligible_filled
        ),
        (clone(), true, alloy_primitives::U256::from(70_000))
    );
    let seat = book.delegate((clone(), s)).unwrap();
    assert_eq!(
        (seat.generation, seat.expiry, seat.actions, seat.all_markets),
        (1, u64::MAX, 9, true)
    );
}

pub(super) fn kinds(rows: &[crate::state::rows::AnomalyRow]) -> Vec<AnomalyKind> {
    rows.iter().map(|row| row.kind).collect()
}

/// Spec: EVENTS 5.4 (DelegateUpdated without a seat, DelegateRetired of another generation, Deposited above the cap:
/// anomalies, the seat unchanged); 1.5 (a periphery log never stops the block)
#[test]
fn delegate_checks_write_anomalies() {
    let mut chain = deployed();
    let who = Address::repeat_byte(0x5e);
    let token = quote_token();
    let updated = (
        vec![t::DELEGATE_UPDATED, who.into_word()],
        [U256::from(1u8), U256::from(9u8), U256::from(5u8)]
            .iter()
            .flat_map(|v| v.to_be_bytes::<32>())
            .collect(),
    );
    let out = chain.block_from(&[vec![by(clone(), updated)]]).unwrap();
    assert_eq!(kinds(&out.rows.anomalies), vec![AnomalyKind::SeatMissing]);
    chain
        .block_from(&[vec![by(clone(), delegate_added(who, 10, 2, 9, true))]])
        .unwrap();
    let retired = (
        vec![t::DELEGATE_RETIRED, who.into_word()],
        U256::from(1u8).to_be_bytes::<32>().to_vec(),
    );
    let inflow = {
        let topics = vec![t::DELEGATE_INFLOW_SET, who.into_word(), token.into_word()];
        let data = [U256::from(100u8), U256::from(2u8), U256::from(1u8)]
            .iter()
            .flat_map(|v| v.to_be_bytes::<32>())
            .collect();
        (topics, data)
    };
    let deposited = |amount: u8| {
        (
            vec![t::DEPOSITED, who.into_word(), token.into_word()],
            U256::from(amount).to_be_bytes::<32>().to_vec(),
        )
    };
    let out = chain
        .block_from(&[vec![
            by(clone(), retired),
            by(clone(), inflow),
            by(clone(), deposited(60)),
            by(clone(), deposited(50)),
        ]])
        .unwrap();
    assert_eq!(
        kinds(&out.rows.anomalies),
        vec![
            AnomalyKind::GenerationMismatch,
            AnomalyKind::InflowAboveRemaining
        ]
    );
    let seat = chain.state.book().delegate((clone(), who)).unwrap();
    assert!(!seat.retired);
    assert_eq!(
        seat.inflow.get(&token).map(|inflow| inflow.remaining),
        Some(U256::from(40u8))
    );
}

/// Spec: EVENTS 1.5 (a periphery log that does not decode: an anomaly; the block goes on), 2 (a log no source emits
/// is no input of the deployment)
#[test]
fn decode_errors_and_strangers() {
    let mut chain = deployed();
    let bad = (
        vec![t::PAUSED_SET],
        U256::from(2u8).to_be_bytes::<32>().to_vec(),
    );
    let out = chain
        .block_from(&[vec![by(clone(), bad), by(book(), global_fee_floor_set(60))]])
        .unwrap();
    assert_eq!(kinds(&out.rows.anomalies), vec![AnomalyKind::Decode]);
    assert_eq!(
        chain.state.book().settings().unwrap().global_fee_floor_ppm,
        60
    );
    let stranger = Address::repeat_byte(0x99);
    let error = chain
        .block_from(&[vec![by(stranger, (vec![t::PAUSED_SET], vec![0; 32]))]])
        .unwrap_err();
    assert!(
        matches!(error, ApplyError::Input { fault: InputFault::UnexpectedEmitter { address, .. }, .. } if address == stranger)
    );
}

/// Spec: EVENTS 5.5 (a known clone's second strategy: the registration keeps the first, the creation is an anomaly)
#[test]
fn a_second_strategy_of_a_clone() {
    let mut chain = deployed();
    let first = Address::repeat_byte(0x51);
    let second = Address::repeat_byte(0x52);
    chain
        .block_from(&[vec![by(
            flip_factory(),
            strategy_created(owner(), clone(), first),
        )]])
        .unwrap();
    let out = chain
        .block_from(&[vec![by(
            flip_factory(),
            strategy_created(owner(), clone(), second),
        )]])
        .unwrap();
    assert_eq!(
        kinds(&out.rows.anomalies),
        vec![AnomalyKind::RegistrationMismatch]
    );
    assert_eq!(
        chain.state.book().broker(clone()).unwrap().strategy,
        Some(first)
    );
}

/// A resting ask of 2,000,000 at P1, and a router buy of 500,000 of it (paid 500,150 QUOTE, got 500,000 BASE).
pub(super) fn router_buy() -> Ev {
    TakeEv {
        key: market_key(1, 1),
        taker: router(),
        buy: true,
        count: 1,
        base: 500_000,
        quote: 500_000,
        fee: 150,
        fills: pool_fills(&[(1, 0, 500_000)]),
    }
    .ev()
}

/// Spec: EVENTS 7.3 (a Transfer of W(L) neither step matches makes the flows unknown, and both addresses null; with
/// both matched they are known)
#[test]
fn router_flows_known_and_unknown() {
    let mut chain = deployed();
    chain.ok(&[vec![placed(
        alice(),
        Word::new(P1, false, 2_000_000, 1).word(),
    )]]);
    let payer = Address::repeat_byte(0x33);
    chain.senders.insert(Chain::tx(chain.number + 1, 0), payer);
    let known = chain
        .block_from(&[vec![
            by(quote_token(), transfer(payer, book(), 500_150)),
            by(base_token(), transfer(book(), payer, 500_000)),
            by(book(), router_buy()),
        ]])
        .unwrap();
    let take = &known.rows.takes[0];
    assert_eq!(
        (take.owner, take.flows_known, take.in_from, take.out_to),
        (payer, Some(true), Some(payer), Some(payer))
    );
    chain.senders.insert(Chain::tx(chain.number + 1, 0), payer);
    let unknown = chain
        .block_from(&[vec![
            by(quote_token(), transfer(payer, book(), 7)),
            by(quote_token(), transfer(payer, book(), 500_150)),
            by(base_token(), transfer(book(), payer, 500_000)),
            by(book(), router_buy()),
        ]])
        .unwrap();
    let take = &unknown.rows.takes[0];
    assert_eq!(
        (take.flows_known, take.in_from, take.out_to),
        (Some(false), None, None)
    );
    // No sender for a router take's transaction: the input is incomplete.
    let missing = chain
        .block_from(&[vec![by(book(), router_buy())]])
        .unwrap_err();
    assert!(matches!(
        missing,
        ApplyError::Input {
            fault: InputFault::MissingSender { .. },
            ..
        }
    ));
}

/// Spec: EVENTS 7.4 (a Transfer two callers' calls could have moved: the clone's row is not attributed, and counts
/// one unknown transfer instead of a total)
#[test]
fn an_ambiguous_transfer_is_not_attributed() {
    let mut chain = deployed();
    let deposit_op = [
        &[0u8, 5][..],
        &2u32.to_be_bytes(),
        &U256::from(5u8).to_be_bytes::<32>()[16..],
    ]
    .concat();
    let out = chain
        .block_from(&[vec![
            by(book(), ops(clone(), &deposit_op)),
            by(quote_token(), transfer(owner(), book(), 2_000_000)),
            by(
                book(),
                placed(owner(), Word::new(P1, true, 2_000_000, 1).word()),
            ),
        ]])
        .unwrap();
    let [row] = out.rows.broker_transfers.as_slice() else {
        panic!("one row");
    };
    assert_eq!(
        (row.clone, row.attributed, row.value_quote),
        (clone(), false, None)
    );
    assert_eq!(
        chain
            .state
            .book()
            .broker(clone())
            .unwrap()
            .unknown_transfers,
        1
    );
    assert_eq!(chain.state.book().hosting().count(), 0);
}

/// Spec: EVENTS 3.6 (a token's `Transfer(from, to, value)`, fetched by F8 and F9; one that does not decode, as an
/// ERC-721's four topics, is dropped), 6 (Transfers change no state); BACKEND_API 5.2 (the book's Transfers of an address
/// drop its cached wallet balance and allowance of that token at once)
#[test]
fn a_blocks_transfers_to_and_from_the_book_are_given_out_in_log_order() {
    let mut chain = deployed();
    let before = chain.state.hashes();
    let unlisted = Address::repeat_byte(0x5e);
    let nft = (
        vec![
            t::TRANSFER,
            alice().into_word(),
            book().into_word(),
            U256::from(9u8).into(),
        ],
        Vec::new(),
    );
    let out = chain
        .block_from(&[
            vec![
                by(quote_token(), transfer(alice(), book(), 500_150)),
                by(quote_token(), transfer(alice(), bob(), 7)),
            ],
            vec![
                by(unlisted, nft),
                by(base_token(), transfer(book(), bob(), 500_000)),
                by(unlisted, transfer(owner(), book(), 1)),
            ],
        ])
        .unwrap();
    let transfer_of = |token, from, to| crate::state::BookTransfer { token, from, to };
    assert_eq!(
        out.transfers,
        vec![
            transfer_of(quote_token(), alice(), book()),
            transfer_of(base_token(), book(), bob()),
            transfer_of(unlisted, owner(), book()),
        ]
    );
    // They change no state: the hashes are the previous block's.
    assert_eq!(out.hashes, before);
    // A block with none gives none.
    let out = chain.ok(&[vec![placed(
        alice(),
        Word::new(P1, false, 2_000_000, 1).word(),
    )]]);
    assert_eq!(out.transfers, Vec::new());
}
