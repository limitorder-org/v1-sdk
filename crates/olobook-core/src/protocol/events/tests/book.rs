//! The book's events (EVENTS.md 3.1).

use super::*;

/// Spec: EVENTS 3.1 (Take: market key, taker, buyBase and count, amounts, fills)
#[test]
fn take() {
    let fills = [
        vec![0, 0, 0, 9],
        7u32.to_be_bytes().to_vec(),
        vec![4],
        3u32.to_be_bytes().to_vec(),
    ]
    .concat();
    let packed = U256::from(1u8) | (U256::from(1u8) << 8);
    let key = (5u64 << 16) | 2;
    let data = with_bytes(vec![w(packed), wu(30_000), wu(70_000), wu(4)], &fills);
    let event = decode_book(&log(vec![t::TAKE, ut(key), at(0xab)], data.clone())).unwrap();
    let expected = Take {
        market_id: MarketId(5),
        version: VersionNo(2),
        taker: a(0xab),
        buy_base: true,
        base_amount: U256::from(30_000u32),
        quote: U256::from(70_000u32),
        fee: U256::from(4u8),
        fills: vec![FillRecord::Pool {
            pos: Pos(7),
            q: 4,
            units: 3,
        }],
    };
    assert_eq!(event, BookEvent::Take(expected));
    let fault = FieldFault::BuyBase { byte: 2 };
    let two = with_bytes(
        vec![w(packed + U256::from(1u8)), wu(30_000), wu(70_000), wu(4)],
        &fills,
    );
    assert_eq!(
        decode_book(&log(vec![t::TAKE, ut(key), at(0xab)], two)),
        Err(DecodeError::Field {
            event: "Take",
            field: "packed",
            fault
        })
    );
    let wide = B256::from(U256::from(1u8) << 48);
    assert_eq!(
        decode_book(&log(vec![t::TAKE, wide, at(0xab)], data.clone())),
        Err(DecodeError::UintOverflow {
            event: "Take",
            field: "marketKey",
            bits: 48
        })
    );
    let counted = with_bytes(
        vec![
            w(U256::from(1u8) | (U256::from(2u8) << 8)),
            wu(30_000),
            wu(70_000),
            wu(4),
        ],
        &fills,
    );
    let source = FillsError::CountMismatch {
        count: U256::from(2u8),
        records: 1,
    };
    assert_eq!(
        decode_book(&log(vec![t::TAKE, ut(key), at(0xab)], counted)),
        Err(DecodeError::Fills {
            event: "Take",
            source
        })
    );
}

/// Spec: EVENTS 3.1, 3.1.3 (Ops: the maker and its stream)
#[test]
fn ops() {
    let stream = [vec![1], wu(9), vec![2, 0, 0, 0, 0, 4]].concat();
    let event = decode_book(&log(vec![t::OPS, at(0xaa)], with_bytes(vec![], &stream))).unwrap();
    let BookEvent::Ops(ops) = event else {
        panic!("an Ops")
    };
    assert_eq!(ops.maker, a(0xaa));
    assert_eq!(ops.stream.header, vec![U256::from(9u8)]);
    assert_eq!(
        ops.stream.ops,
        vec![Op::Cancel {
            word: 0,
            pos: Pos(4)
        }]
    );
    let bad = with_bytes(vec![], &[1]);
    assert_eq!(
        decode_book(&log(vec![t::OPS, at(0xaa)], bad)),
        Err(DecodeError::Ops {
            event: "Ops",
            source: OpsError::HeaderPastEnd { words: 1 }
        })
    );
}

/// Spec: EVENTS 3.1 (Claimed: packed word and proceeds; BatchUpdated: packed, W' and B')
#[test]
fn claimed_and_batch_updated() {
    let word = U256::from(26_250_000u32) | (U256::from(1_000u32) << 32) | (U256::from(7u8) << 144);
    let BookEvent::Claimed(claimed) = decode_book(&log(
        vec![t::CLAIMED, at(0xaa)],
        [w(word), wu(2_500)].concat(),
    ))
    .unwrap() else {
        panic!("a Claimed")
    };
    assert_eq!(
        (claimed.word.amount, claimed.word.pos, claimed.amount),
        (U256::from(1_000u32), Pos(7), U256::from(2_500u32))
    );
    let packed = U256::from(4u8)
        | (U256::from(1u8) << 8)
        | (U256::from(3u8) << 128)
        | (U256::from(1u8) << 144);
    let main = (U256::from(1u8) << 1) | (U256::from(26_250_000u32) << 2);
    let set = U256::from(1u8) << 255;
    let BookEvent::BatchUpdated(batch) = decode_book(&log(
        vec![t::BATCH_UPDATED, at(0xaa)],
        [w(packed), w(main), w(set)].concat(),
    ))
    .unwrap() else {
        panic!("a BatchUpdated")
    };
    assert_eq!(
        (batch.packed.slot, batch.word, batch.set),
        (Slot(3), main, set)
    );
    assert_eq!(batch.main.subs[0].tick, Tick(26_250_000));
}

/// Spec: EVENTS 3.1 (MarketListed, ProprietaryMarketListed, ProprietaryListerSet, MarketConfigSet, PoolWarmed)
#[test]
fn market_events() {
    let listed = decode_book(&log(
        vec![t::MARKET_LISTED, ut(3)],
        [wa(1), wa(2), wu(77)].concat(),
    ))
    .unwrap();
    let expected = MarketListed {
        market_id: MarketId(3),
        base: a(1),
        quote: a(2),
        config: U256::from(77u8),
    };
    assert_eq!(listed, BookEvent::MarketListed(expected));
    let wide = decode_book(&log(
        vec![t::MARKET_LISTED, ut(1 << 32)],
        [wa(1), wa(2), wu(77)].concat(),
    ));
    assert_eq!(
        wide,
        Err(DecodeError::UintOverflow {
            event: "MarketListed",
            field: "marketId",
            bits: 32
        })
    );
    let proprietary = decode_book(&log(
        vec![t::PROPRIETARY_MARKET_LISTED, ut(3), at(4)],
        wa(5),
    ))
    .unwrap();
    let expected = ProprietaryMarketListed {
        market_id: MarketId(3),
        lister: a(4),
        policy: a(5),
    };
    assert_eq!(proprietary, BookEvent::ProprietaryMarketListed(expected));
    let lister = decode_book(&log(vec![t::PROPRIETARY_LISTER_SET, at(4)], wu(1))).unwrap();
    assert_eq!(
        lister,
        BookEvent::ProprietaryListerSet(ProprietaryListerSet {
            lister: a(4),
            allowed: true
        })
    );
    let config = decode_book(&log(
        vec![t::MARKET_CONFIG_SET, ut(3)],
        [wu(2), wu(99)].concat(),
    ))
    .unwrap();
    let expected = MarketConfigSet {
        market_id: MarketId(3),
        version: VersionNo(2),
        config: U256::from(99u8),
    };
    assert_eq!(config, BookEvent::MarketConfigSet(expected));
}

/// Spec: EVENTS 3.1 (PoolWarmed: the market key's version, from, and n ≥ 1 below 2^64)
#[test]
fn pool_warmed() {
    let warm = decode_book(&log(
        vec![t::POOL_WARMED, ut((3 << 16) | 1)],
        [wu(10), wu(512)].concat(),
    ))
    .unwrap();
    let expected = PoolWarmed {
        market_id: MarketId(3),
        version: VersionNo(1),
        from: Pos(10),
        n: 512,
    };
    assert_eq!(warm, BookEvent::PoolWarmed(expected));
    let fault = Err(DecodeError::Field {
        event: "PoolWarmed",
        field: "n",
        fault: FieldFault::WarmCount,
    });
    assert_eq!(
        decode_book(&log(
            vec![t::POOL_WARMED, ut(1 << 16)],
            [wu(0), wu(0)].concat()
        )),
        fault
    );
    let huge = [wu(0), w(U256::from(1u8) << 64)].concat();
    assert_eq!(
        decode_book(&log(vec![t::POOL_WARMED, ut(1 << 16)], huge)),
        fault
    );
}

/// Spec: EVENTS 3.1 (Deposit, Withdraw, FeesCollected, Flash)
#[test]
fn money_events() {
    let deposit = decode_book(&log(vec![t::DEPOSIT, at(1), at(2)], wu(5))).unwrap();
    assert_eq!(
        deposit,
        BookEvent::Deposit(Deposit {
            user: a(1),
            token: a(2),
            amount: U256::from(5u8)
        })
    );
    let withdraw = decode_book(&log(
        vec![t::WITHDRAW, at(1), at(2)],
        [wa(3), wu(5)].concat(),
    ))
    .unwrap();
    let expected = Withdraw {
        user: a(1),
        token: a(2),
        to: a(3),
        amount: U256::from(5u8),
    };
    assert_eq!(withdraw, BookEvent::Withdraw(expected));
    let fees = decode_book(&log(
        vec![t::FEES_COLLECTED, at(0)],
        [wa(3), wu(5)].concat(),
    ))
    .unwrap();
    let expected = FeesCollected {
        token: Address::ZERO,
        to: a(3),
        amount: U256::from(5u8),
    };
    assert_eq!(fees, BookEvent::FeesCollected(expected));
    let flash = decode_book(&log(vec![t::FLASH, at(1), at(2)], wu(5))).unwrap();
    assert_eq!(
        flash,
        BookEvent::Flash(Flash {
            borrower: a(1),
            token: a(2),
            amount: U256::from(5u8)
        })
    );
}

/// Spec: EVENTS 3.1 (the settings; pair events name token0 < token1)
#[test]
fn settings_events() {
    let book = |topics, data| decode_book(&log(topics, data));
    assert_eq!(
        book(vec![t::FEE_RECIPIENT_SET], wa(9)),
        Ok(BookEvent::FeeRecipientSet(a(9)))
    );
    assert_eq!(
        book(vec![t::LISTING_FEE_SET], wu(1_000)),
        Ok(BookEvent::ListingFeeSet(U256::from(1_000u32)))
    );
    let wide_fee = book(vec![t::LISTING_FEE_SET], w(U256::from(1u8) << 80));
    assert_eq!(
        wide_fee,
        Err(DecodeError::UintOverflow {
            event: "ListingFeeSet",
            field: "fee",
            bits: 80
        })
    );
    assert_eq!(
        book(vec![t::GLOBAL_FEE_FLOOR_SET], wu(50)),
        Ok(BookEvent::GlobalFeeFloorSet(50))
    );
    assert_eq!(
        book(vec![t::GLOBAL_MAKER_SHARE_SET], wu(10_000)),
        Ok(BookEvent::GlobalMakerShareSet(10_000))
    );
    let pair = Pair {
        token0: a(1),
        token1: a(2),
    };
    assert_eq!(
        book(vec![t::PAIR_FEE_FLOOR_SET, at(1), at(2)], wu(70)),
        Ok(BookEvent::PairFeeFloorSet(pair, 70))
    );
    assert_eq!(
        book(vec![t::PAIR_FEE_FLOOR_LIFTED, at(1), at(2)], vec![]),
        Ok(BookEvent::PairFeeFloorLifted(pair))
    );
    assert_eq!(
        book(vec![t::PAIR_MAKER_SHARE_SET, at(1), at(2)], wu(5)),
        Ok(BookEvent::PairMakerShareSet(pair, 5))
    );
    assert_eq!(
        book(vec![t::PAIR_MAKER_SHARE_LIFTED, at(1), at(2)], vec![]),
        Ok(BookEvent::PairMakerShareLifted(pair))
    );
    let reversed = book(vec![t::PAIR_FEE_FLOOR_LIFTED, at(2), at(1)], vec![]);
    let fault = FieldFault::PairOrder;
    assert_eq!(
        reversed,
        Err(DecodeError::Field {
            event: "PairFeeFloorLifted",
            field: "token0",
            fault
        })
    );
    let same = book(vec![t::PAIR_MAKER_SHARE_SET, at(2), at(2)], wu(5));
    assert_eq!(
        same,
        Err(DecodeError::Field {
            event: "PairMakerShareSet",
            field: "token0",
            fault
        })
    );
    assert_eq!(
        book(vec![t::OWNER_PROPOSED, at(0)], vec![]),
        Ok(BookEvent::OwnerProposed(Address::ZERO))
    );
    assert_eq!(
        book(vec![t::OWNER_SET, at(7)], vec![]),
        Ok(BookEvent::OwnerSet(a(7)))
    );
}
