//! The periphery's and the tokens' events (EVENTS.md 3.2 to 3.6), and any log to any source.

use super::*;

/// Spec: EVENTS 3.2 (Swept); EVENTS 2, 3.3 (Uncross is not a source: nothing decodes `Uncrossed`)
#[test]
fn router_events() {
    let swept = Swept {
        token: a(1),
        to: a(2),
        account: U256::from(3u8),
        wallet: U256::from(4u8),
    };
    let data = [wu(3), wu(4)].concat();
    assert_eq!(
        decode_router(&log(vec![t::SWEPT, at(1), at(2)], data)),
        Ok(RouterEvent::Swept(swept))
    );
    // An Uncross contract's event, as an earlier periphery build logged it.
    let uncrossed =
        alloy_primitives::keccak256("Uncrossed(address,address,address,uint256,address,uint256)");
    let unknown = decode_router(&log(
        vec![uncrossed, at(1), at(2), at(3)],
        [wu(9), wa(4), wu(1)].concat(),
    ));
    assert_eq!(
        unknown,
        Err(DecodeError::UnknownTopic {
            emitter: "router",
            topic0: Some(uncrossed)
        })
    );
}

/// Spec: EVENTS 3.4 (BrokerCreated and every clone event; the seat's bits 145-255 are zero)
#[test]
fn broker_events() {
    assert_eq!(
        decode_broker_factory(&log(vec![t::BROKER_CREATED, at(1), at(2)], vec![])),
        Ok(BrokerCreated {
            owner: a(1),
            clone: a(2)
        })
    );
    let clone = |topics, data| decode_clone(&log(topics, data));
    assert_eq!(
        clone(vec![t::CLONE_INITIALIZED, at(1)], vec![]),
        Ok(CloneEvent::Initialized { owner: a(1) })
    );
    assert_eq!(
        clone(vec![t::PAUSED_SET], wu(1)),
        Ok(CloneEvent::PausedSet { paused: true })
    );
    assert_eq!(
        clone(vec![t::PAUSED_SET], wu(2)),
        Err(DecodeError::Bool {
            event: "PausedSet",
            field: "paused"
        })
    );
    let seat = U256::from(1_800_000_000u64)
        | (U256::from(3u8) << 64)
        | (U256::from(63u8) << 128)
        | (U256::from(1u8) << 144);
    let expected = Seat {
        expiry: 1_800_000_000,
        generation: 3,
        actions: 63,
        all_markets: true,
    };
    assert_eq!(
        clone(vec![t::DELEGATE_ADDED, at(5)], w(seat)),
        Ok(CloneEvent::DelegateAdded {
            who: a(5),
            seat: expected
        })
    );
    let dirty = clone(
        vec![t::DELEGATE_ADDED, at(5)],
        w(seat | (U256::from(1u8) << 145)),
    );
    assert_eq!(
        dirty,
        Err(DecodeError::ReservedBits {
            event: "DelegateAdded",
            field: "seat"
        })
    );
}

/// Spec: EVENTS 3.4 (DelegateUpdated, DelegateRetired, MarketPermission, DelegateInflowSet)
#[test]
fn delegate_events() {
    let clone = |topics, data| decode_clone(&log(topics, data));
    let updated = clone(
        vec![t::DELEGATE_UPDATED, at(5)],
        [wu(0), wu(9), wu(77)].concat(),
    );
    assert_eq!(
        updated,
        Ok(CloneEvent::DelegateUpdated {
            who: a(5),
            all_markets: false,
            actions: 9,
            expiry: 77
        })
    );
    let retired = clone(vec![t::DELEGATE_RETIRED, at(5)], wu(3));
    assert_eq!(
        retired,
        Ok(CloneEvent::DelegateRetired {
            who: a(5),
            generation: 3
        })
    );
    let permission = clone(vec![t::MARKET_PERMISSION, at(5), ut(3), ut(8)], wu(1));
    let expected = MarketPermission {
        who: a(5),
        generation: 3,
        market_id: MarketId(8),
        allowed: true,
    };
    assert_eq!(permission, Ok(CloneEvent::MarketPermission(expected)));
    let inflow = clone(
        vec![t::DELEGATE_INFLOW_SET, at(5), at(6)],
        [wu(1_000), wu(3), wu(1)].concat(),
    );
    let expected = DelegateInflowSet {
        who: a(5),
        token: a(6),
        remaining: U256::from(1_000u32),
        generation: 3,
        set: true,
    };
    assert_eq!(inflow, Ok(CloneEvent::DelegateInflowSet(expected)));
}

/// Spec: EVENTS 3.4 (Deposited, Withdrew, Rescued, NoncesInvalidated)
#[test]
fn clone_flows() {
    let clone = |topics, data| decode_clone(&log(topics, data));
    let flow = CloneFlow {
        by: a(5),
        token: a(6),
        amount: U256::from(7u8),
    };
    assert_eq!(
        clone(vec![t::DEPOSITED, at(5), at(6)], wu(7)),
        Ok(CloneEvent::Deposited(flow))
    );
    assert_eq!(
        clone(vec![t::WITHDREW, at(5), at(6)], wu(7)),
        Ok(CloneEvent::Withdrew(flow))
    );
    assert_eq!(
        clone(vec![t::RESCUED, at(5), at(6)], wu(7)),
        Ok(CloneEvent::Rescued(flow))
    );
    let nonces = clone(vec![t::NONCES_INVALIDATED, at(5)], wu(11));
    assert_eq!(
        nonces,
        Ok(CloneEvent::NoncesInvalidated {
            signer: a(5),
            next: U256::from(11u8)
        })
    );
}

/// Spec: EVENTS 3.5 (StrategyCreated, Initialized, PolicySet of two words: a bool and a uint112)
#[test]
fn strategy_events() {
    assert_eq!(
        decode_flip_factory(&log(vec![t::STRATEGY_CREATED, at(1), at(2), at(3)], vec![])),
        Ok(StrategyCreated {
            owner: a(1),
            broker: a(2),
            strategy: a(3)
        })
    );
    let strategy = |topics, data| decode_strategy(&log(topics, data));
    assert_eq!(
        strategy(vec![t::STRATEGY_INITIALIZED, at(1), at(2)], vec![]),
        Ok(StrategyEvent::Initialized {
            owner: a(1),
            broker: a(2)
        })
    );
    let policy = [wu(1), wu(7)].concat();
    assert_eq!(
        strategy(vec![t::POLICY_SET], policy),
        Ok(StrategyEvent::PolicySet(Policy {
            enabled: true,
            min_eligible_filled: U256::from(7u8),
        }))
    );
    assert!(strategy(vec![t::POLICY_SET], [wu(2), wu(7)].concat()).is_err());
    let wide = [w(U256::ZERO), w(U256::from(1u8) << 112)].concat();
    assert_eq!(
        strategy(vec![t::POLICY_SET], wide),
        Err(DecodeError::UintOverflow {
            event: "PolicySet",
            field: "minEligibleFilled",
            bits: 112
        })
    );
}

/// Spec: EVENTS 3.5 (Flipped with the leg word; every reserved bit zero, the pair id a uint32)
#[test]
fn flipped_event() {
    let strategy = |topics, data| decode_strategy(&log(topics, data));
    // A leg: tick 26,250,100, a bid, 1,000 stored, position 9, market 2, version 3, its fills from version 2.
    let leg = U256::from(26_250_100u32)
        | (U256::from(1u8) << 26)
        | (U256::from(1_000u32) << 27)
        | (U256::from(9u8) << 144)
        | (U256::from(2u8) << 176)
        | (U256::from(3u8) << 208)
        | (U256::from(2u8) << 224);
    assert_eq!(
        strategy(vec![t::FLIPPED, at(1), ut(7)], w(leg)),
        Ok(StrategyEvent::Flipped {
            caller: a(1),
            pair_id: 7,
            leg: FlipLeg {
                tick: Tick(26_250_100),
                is_bid: true,
                stored: U256::from(1_000u32),
                pos: Pos(9),
                market_id: MarketId(2),
                version: VersionNo(3),
                from_version: VersionNo(2),
            }
        })
    );
    for bit in [139usize, 143, 240, 255] {
        let dirty = strategy(
            vec![t::FLIPPED, at(1), ut(7)],
            w(leg | (U256::from(1u8) << bit)),
        );
        assert_eq!(
            dirty,
            Err(DecodeError::ReservedBits {
                event: "Flipped",
                field: "leg"
            }),
            "bit {bit}"
        );
    }
    assert!(strategy(vec![t::FLIPPED, at(1), ut(1u64 << 32)], w(leg)).is_err());
}

/// Spec: EVENTS 3.5 (PairSet and PairCancelled with the pair word; every reserved bit zero, the pair id a uint32)
#[test]
fn pair_events() {
    let strategy = |topics, data| decode_strategy(&log(topics, data));
    // A pair: bid at position 4, tick 26,250,000; ask at position 5, tick 26,250,200; market 2, version 3.
    let pair = U256::from(4u8)
        | (U256::from(5u8) << 32)
        | (U256::from(26_250_000u32) << 64)
        | (U256::from(26_250_200u32) << 90)
        | (U256::from(2u8) << 176)
        | (U256::from(3u8) << 208);
    let word = PairWord {
        bid_pos: Pos(4),
        ask_pos: Pos(5),
        bid_tick: Tick(26_250_000),
        ask_tick: Tick(26_250_200),
        market_id: MarketId(2),
        version: VersionNo(3),
    };
    assert_eq!(
        strategy(vec![t::PAIR_SET, ut(6)], w(pair)),
        Ok(StrategyEvent::PairSet {
            pair_id: 6,
            pair: word
        })
    );
    assert_eq!(
        strategy(vec![t::PAIR_CANCELLED, ut(6)], w(pair)),
        Ok(StrategyEvent::PairCancelled {
            pair_id: 6,
            pair: word
        })
    );
    for (topic, event) in [
        (t::PAIR_SET, "PairSet"),
        (t::PAIR_CANCELLED, "PairCancelled"),
    ] {
        for bit in [116usize, 175, 224, 255] {
            assert_eq!(
                strategy(vec![topic, ut(6)], w(pair | (U256::from(1u8) << bit))),
                Err(DecodeError::ReservedBits {
                    event,
                    field: "pair"
                }),
                "{event} bit {bit}"
            );
        }
        assert!(strategy(vec![topic, ut(1u64 << 32)], w(pair)).is_err());
        assert!(strategy(vec![topic], w(pair)).is_err());
    }
}

/// Spec: EVENTS 3.6 (a Transfer that does not decode is dropped, not an error)
#[test]
fn transfers() {
    let expected = Transfer {
        token: a(0xee),
        from: a(1),
        to: a(2),
        value: U256::from(5u8),
    };
    assert_eq!(
        decode_transfer(&log(vec![t::TRANSFER, at(1), at(2)], wu(5))),
        Some(expected)
    );
    assert_eq!(
        decode_transfer(&log(vec![t::TRANSFER, at(1), at(2), ut(5)], vec![])),
        None,
        "ERC-721"
    );
    assert_eq!(
        decode_transfer(&log(vec![t::TRANSFER, at(1), at(2)], wu(5)[1..].to_vec())),
        None
    );
    let mut dirty = at(1);
    dirty.0[0] = 1;
    assert_eq!(
        decode_transfer(&log(vec![t::TRANSFER, dirty, at(2)], wu(5))),
        None
    );
    assert_eq!(
        decode_transfer(&log(vec![t::PLACED, at(1), at(2)], wu(5))),
        None
    );
}

/// Every source's topics, for the fuzzer.
fn topic0() -> impl Strategy<Value = B256> {
    let known = vec![
        t::PLACED,
        t::MODIFIED,
        t::CANCELLED,
        t::CLAIMED,
        t::OPS,
        t::TAKE,
        t::BATCH_UPDATED,
        t::MARKET_LISTED,
        t::POOL_WARMED,
        t::PAIR_FEE_FLOOR_SET,
        t::SWEPT,
        t::BROKER_CREATED,
        t::DELEGATE_ADDED,
        t::MARKET_PERMISSION,
        t::POLICY_SET,
        t::PAIR_SET,
        t::PAIR_CANCELLED,
        t::FLIPPED,
        t::STRATEGY_CREATED,
        t::TRANSFER,
    ];
    prop_oneof![
        proptest::sample::select(known),
        any::<[u8; 32]>().prop_map(B256::from)
    ]
}

proptest! {
    /// Spec: EVENTS 1.5 (any log, to any source: a decode error, never a panic)
    #[test]
    fn any_log_decodes_or_errs(
        first in topic0(),
        rest in proptest::collection::vec(any::<[u8; 32]>(), 0..4),
        data in proptest::collection::vec(any::<u8>(), 0..300),
    ) {
        let mut topics = vec![first];
        topics.extend(rest.into_iter().map(B256::from));
        let l = log(topics, data);
        let decoded = [
            decode_book(&l).is_ok(),
            decode_router(&l).is_ok(),
            decode_broker_factory(&l).is_ok(),
            decode_clone(&l).is_ok(),
            decode_flip_factory(&l).is_ok(),
            decode_strategy(&l).is_ok(),
            decode_transfer(&l).is_some(),
        ];
        prop_assert!(decoded.iter().filter(|ok| **ok).count() <= 1, "a log is at most one source's event");
    }
}

/// Spec: EVENTS 3.5; OLO_INDEXING 4.5 (`Flipped`'s leg: tick 0-25, a bid 26, stored 27-138, position 144-175,
/// market 176-207, version 208-223, the fills' version 224-239; `PairSet`'s and `PairCancelled`'s pair: bidPos 0-31,
/// askPos 32-63, bidTick 64-89, askTick 90-115, market 176-207, version 208-223); the words' other bits zero
#[test]
fn pair_model_words() {
    let u = |v: u64| U256::from(v);
    let leg = u(34_200_000)
        | (u(1) << 26)
        | (u(2_000_000) << 27)
        | (u(7) << 144)
        | (u(11) << 176)
        | (u(2) << 208)
        | (u(1) << 224);
    assert_eq!(
        flip_leg(leg),
        Some(FlipLeg {
            tick: Tick(34_200_000),
            is_bid: true,
            stored: u(2_000_000),
            pos: Pos(7),
            market_id: MarketId(11),
            version: VersionNo(2),
            from_version: VersionNo(1),
        })
    );
    assert_eq!(flip_leg(leg | (u(1) << 139)), None);
    assert_eq!(flip_leg(leg | (u(1) << 240)), None);
    let pair = u(7)
        | (u(8) << 32)
        | (u(34_199_000) << 64)
        | (u(34_201_000) << 90)
        | (u(11) << 176)
        | (u(2) << 208);
    assert_eq!(
        pair_word(pair),
        Some(PairWord {
            bid_pos: Pos(7),
            ask_pos: Pos(8),
            bid_tick: Tick(34_199_000),
            ask_tick: Tick(34_201_000),
            market_id: MarketId(11),
            version: VersionNo(2),
        })
    );
    // Bit 116 is the strategy's own LIVE bit, cleared in every event word.
    assert_eq!(pair_word(pair | (u(1) << 116)), None);
    assert_eq!(pair_word(pair | (u(1) << 224)), None);
}
