//! `Placed` (EVENTS.md 4.6): the record it creates, the terms it adds to the hashes (STATE.md 9.1), the checks that
//! refuse it and leave the state as it was (EVENTS.md 1.5).

use super::*;

/// Spec: EVENTS 4.6; EVENTS 1.6
#[test]
fn placed_creates_the_record() {
    let mut state = seeded();
    let out = apply(&mut state, 101, &[log(3, example_word())]).unwrap();
    assert_eq!(
        out.touched,
        BTreeSet::from([(maker(), TokenId(1)), (maker(), TokenId(2))])
    );
    let at = Ordinal {
        block: 101,
        log_index: 3,
        sub_index: 0,
    };
    let amount = U256::from(10_000_000_000_000_000_000u128);
    let expected = PoolOrder {
        pos: Pos(7),
        incarnation: 1,
        maker: maker(),
        owner: maker(),
        is_bid: false,
        tick: Tick(26_250_000),
        q: 10,
        placed_tick: Tick(26_250_000),
        placed_amount: amount,
        open: amount,
        unclaimed: U256::ZERO,
        filled_total: U256::ZERO,
        claimed_total: U256::ZERO,
        proceeds_base_total: U256::ZERO,
        proceeds_quote_total: U256::ZERO,
        refunded_base_total: U256::ZERO,
        refunded_quote_total: U256::ZERO,
        maker_part_total: U256::ZERO,
        status: PoolStatus::Open,
        modifications: 0,
        queue: Some(at),
        // STATE.md 5.2: no resting bid in the market, so the ask arrives resting.
        crossing: Some(false),
        svt: None,
        last_fill: None,
        created: at,
        created_tx: B256::with_last_byte(0xf3),
        created_time: TIME + 12,
        closed: None,
    };
    assert_eq!(
        state.book().position((MarketId(2), VersionNo(1), Pos(7))),
        Some(&expected)
    );
    assert_eq!(state.book().cursor().block, 101);
    assert_eq!(state.book().cursor().time, TIME + 12);
}

fn term(tag: u8, key: &[u8], value: &[u8]) -> U256 {
    let bytes: Vec<u8> = [&[tag][..], key, value].concat();
    U256::from_be_bytes(keccak256(bytes).0)
}

/// Tag 2 (the address) or 30 (the registration block, 100) of the seed's token `id`.
fn token(tag: u8, id: u32) -> U256 {
    let value = if tag == 2 {
        seeded_token_for_test(id).to_vec()
    } else {
        100u64.to_be_bytes().to_vec()
    };
    term(tag, &id.to_be_bytes(), &value)
}

/// Spec: STATE 9.1 (tags 0, 2, 3, 4, 6, 9, 20, 28, 29, 30, 33: keys, values and the two sums)
#[test]
fn hashes_are_the_sums_of_the_hand_assembled_terms() {
    let mut state = seeded();
    apply(&mut state, 101, &[log(3, example_word())]).unwrap();
    let m = market(1);
    let market_key = 2u32.to_be_bytes();
    let tag3 = [
        &m.key.to_be_bytes::<32>()[..],
        &1u32.to_be_bytes(),
        &2u32.to_be_bytes(),
        &1u32.to_be_bytes(),
        &m.min_quote.to_be_bytes::<32>(),
        &[0],
        &1u16.to_be_bytes(),
    ]
    .concat();
    let tag28 = [
        &[0u8, 0][..],
        &[0; 32],
        &100u64.to_be_bytes(),
        &0u32.to_be_bytes(),
        &0u32.to_be_bytes(),
        &[0x10; 32],
        &TIME.to_be_bytes(),
    ]
    .concat();
    let version_key = [&2u32.to_be_bytes()[..], &1u16.to_be_bytes()].concat();
    let tag4 = [300u32.to_be_bytes(), 5_000u32.to_be_bytes()].concat();
    let tag29 = [
        &[0u8][..],
        &100u64.to_be_bytes(),
        &1u32.to_be_bytes(),
        &0u32.to_be_bytes(),
        &[0x10; 32],
        &TIME.to_be_bytes(),
    ]
    .concat();
    let position_key = [&version_key[..], &7u32.to_be_bytes()].concat();
    // OLO_INDEXING 2: tick | q << 26 | open units << 33 | filled units << 63 | isBid << 93 | USED << 94 | owner << 96.
    let word: U256 = U256::from(26_250_000u32)
        | (U256::from(10u8) << 26)
        | (U256::from(1_000_000_000u32) << 33)
        | (U256::from(1u8) << 94)
        | (U256::from_be_slice(maker().as_slice()) << 96);
    let record = state
        .book()
        .position((MarketId(2), VersionNo(1), Pos(7)))
        .unwrap();
    // Tag 0: the constructor's settings (EVENTS.md 4.16): the deployer, no pending owner, a zero recipient, fee,
    // floor and share; tag 9: no native fees.
    let tag0 = [
        deployer().as_slice(),
        &[0],
        &[0; 20],
        &[0; 32],
        &0u32.to_be_bytes(),
        &0u32.to_be_bytes(),
    ]
    .concat();
    // Tag 33: the maker's two touched accounts (EVENTS.md 1.6), touched in block 101.
    let account = |token: u32| {
        let key = [maker().as_slice(), &token.to_be_bytes()].concat();
        term(33, &key, &101u64.to_be_bytes())
    };
    let book = term(0, &[], &tag0)
        + term(9, &[], &[0; 32])
        + token(2, 1)
        + token(2, 2)
        + term(3, &market_key, &tag3)
        + term(4, &version_key, &tag4)
        + term(6, &position_key, &word.to_be_bytes::<32>());
    let full = book
        + term(28, &market_key, &tag28)
        + term(29, &version_key, &tag29)
        + term(20, &position_key, &encode(record))
        + account(1)
        + account(2)
        + token(30, 1)
        + token(30, 2);
    assert_eq!(state.hashes().book, book);
    assert_eq!(state.hashes().full, full);
    assert_eq!(state.recompute_hashes(), Ok(state.hashes()));
}

/// Spec: EVENTS 4.6 (checks); EVENTS 1.5 (a failed check stops the block); CONTRIBUTING R10
#[test]
fn every_check_refuses_and_leaves_the_state() {
    let inconsistent = |log_index, check| ApplyError::Inconsistent {
        at: at(101, log_index),
        check: Box::new(check),
    };
    let unknown = placed_word(26_250_000, false, 10, U256::from(10u64.pow(19)), 7, 1, 3);
    refused(
        seeded(),
        101,
        &[log(0, unknown)],
        inconsistent(
            0,
            Check::UnknownMarket {
                market_id: MarketId(3),
            },
        ),
    );

    let mut two_versions = genesis();
    seed_market_for_test(&mut two_versions, 100, market(2), version(2)).unwrap();
    let current = VersionNo(2);
    refused(
        two_versions,
        101,
        &[log(0, example_word())],
        inconsistent(
            0,
            Check::NotCurrentVersion {
                version: VersionNo(1),
                current,
            },
        ),
    );

    let off_grid = placed_word(3_599_999, true, 0, U256::from(1_000_000u32), 7, 1, 2);
    let check = Check::NotMakerTick {
        tick: Tick(3_599_999),
        spacing: 1,
    };
    refused(seeded(), 101, &[log(0, off_grid)], inconsistent(0, check));

    // 1 wei at P = 2.5e-9 is worth less than minQuote 1e6.
    let small = placed_word(26_250_000, false, 0, U256::from(1u8), 7, 1, 2);
    let check = Check::BelowMinQuote {
        stored: U256::from(1u8),
        tick: Tick(26_250_000),
        min_quote: U256::from(1_000_000u32),
    };
    refused(seeded(), 101, &[log(0, small)], inconsistent(0, check));

    // A second Placed at a live position fails, and the first Placed of the same block is undone with it.
    let busy = inconsistent(1, Check::PositionLive { pos: Pos(7) });
    refused(
        seeded(),
        101,
        &[log(0, example_word()), log(1, example_word())],
        busy,
    );
    let mut live = seeded();
    apply(&mut live, 101, &[log(0, example_word())]).unwrap();
    let busy = ApplyError::Inconsistent {
        at: at(102, 0),
        check: Box::new(Check::PositionLive { pos: Pos(7) }),
    };
    refused(live, 102, &[log(0, example_word())], busy);
}

/// Spec: EVENTS 1.5 (a book decode error stops the block); EVENTS 3.1.1
#[test]
fn a_decode_error_refuses_the_block() {
    let reserved = example_word() | (U256::from(1u8) << 250);
    let source = DecodeError::ReservedBits {
        event: "Placed",
        field: "packed",
    };
    let expected = ApplyError::BookDecode {
        at: at(101, 1),
        source: Box::new(source),
    };
    refused(
        seeded(),
        101,
        &[
            log(
                0,
                placed_word(26_250_000, false, 10, U256::from(10u64.pow(19)), 8, 1, 2),
            ),
            log(1, reserved),
        ],
        expected,
    );
}

/// Spec: EVENTS 1.2 (logs in position order); EVENTS 2 (the sources)
#[test]
fn input_faults() {
    let input = |block, fault| ApplyError::Input { block, fault };
    refused(
        seeded(),
        100,
        &[],
        input(100, InputFault::NotAfterCursor { cursor: 100 }),
    );
    refused(
        seeded(),
        101,
        &[log(4, example_word()), log(4, example_word())],
        input(101, InputFault::LogOrder { log_index: 4 }),
    );
    let mut foreign = log(0, example_word());
    foreign.address = Address::repeat_byte(0x01);
    let fault = InputFault::UnexpectedEmitter {
        log_index: 0,
        address: foreign.address,
    };
    refused(seeded(), 101, &[foreign], input(101, fault));
}
