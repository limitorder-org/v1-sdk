//! Tests of the Ops stream parser (EVENTS.md 3.1.3; OLO_INDEXING 3.2), with streams assembled byte by byte.

use alloy_primitives::U256;

use super::*;

fn header(words: &[U256]) -> Vec<u8> {
    let mut bytes = vec![u8::try_from(words.len()).unwrap()];
    for word in words {
        bytes.extend(word.to_be_bytes::<32>());
    }
    bytes
}

fn u112(amount: u128) -> Vec<u8> {
    amount.to_be_bytes()[2..].to_vec()
}

fn place(c: u8, tick: u32, side: u8, amount: u128, pos: u32) -> Vec<u8> {
    [
        vec![1, c],
        tick.to_be_bytes().to_vec(),
        vec![side],
        u112(amount),
        pos.to_be_bytes().to_vec(),
    ]
    .concat()
}

/// Spec: EVENTS 3.1.3 (every op's layout; an op's index is its sub_index, EVENTS 1.2)
#[test]
fn parses_every_op() {
    let k = U256::from(0x1234u32);
    let c = U256::from(0x5678u32);
    let bytes = [
        header(&[k, c]),
        place(0, 26_250_000, 0x71, 1_000_000, 9),
        vec![2, 1, 0, 0, 0, 3],
        vec![3, 1, 0, 0, 0, 4],
        [
            vec![4, 0, 0, 0, 0, 9],
            26_250_010u32.to_be_bytes().to_vec(),
            u112(5),
        ]
        .concat(),
        [
            vec![5],
            7u32.to_be_bytes().to_vec(),
            1_000u128.to_be_bytes().to_vec(),
        ]
        .concat(),
        [
            vec![6],
            8u32.to_be_bytes().to_vec(),
            u128::MAX.to_be_bytes().to_vec(),
        ]
        .concat(),
    ]
    .concat();
    let stream = parse_ops(&bytes).unwrap();
    assert_eq!(stream.header, vec![k, c]);
    assert_eq!(
        stream.ops,
        vec![
            // Side 0x71: bit 0 a bid; bits 4-7 the probes, 7.
            Op::Place {
                word: 0,
                tick: Tick(26_250_000),
                is_bid: true,
                amount: U256::from(1_000_000u32),
                pos: Pos(9),
                probes: 7
            },
            Op::Cancel {
                word: 1,
                pos: Pos(3)
            },
            Op::Claim {
                word: 1,
                pos: Pos(4)
            },
            Op::Modify {
                word: 0,
                pos: Pos(9),
                new_tick: Tick(26_250_010),
                new_amount: U256::from(5u8)
            },
            Op::Deposit {
                token_id: TokenId(7),
                amount: U256::from(1_000u32)
            },
            Op::Withdraw {
                token_id: TokenId(8),
                amount: U256::from(u128::MAX)
            },
        ]
    );
    assert_eq!(
        parse_ops(&header(&[])),
        Ok(OpsStream {
            header: vec![],
            ops: vec![]
        })
    );
    // The encoder writes the same bytes back (OLO_INDEXING 3.2: the side byte isBid | probes << 4).
    assert_eq!(stream.encode().unwrap(), bytes);
}

/// Spec: OLO_INDEXING 3.2 (nM u8; amounts u112 for PLACE and MODIFY, u128 for DEPOSIT and WITHDRAW; probes in side
/// bits 4-7; an op names a header word by an index below nM)
#[test]
fn the_encoder_refuses_what_no_stream_holds() {
    let place = |word, amount, probes| OpsStream {
        header: vec![U256::ZERO],
        ops: vec![Op::Place {
            word,
            tick: Tick(1),
            is_bid: false,
            amount,
            pos: Pos(1),
            probes,
        }],
    };
    let max = (U256::from(1u8) << 112) - U256::from(1u8);
    assert!(place(0, max, 15).encode().is_ok());
    assert_eq!(
        place(0, max + U256::from(1u8), 0).encode(),
        Err(OpsEncodeError::Width {
            op: 0,
            field: "amount"
        })
    );
    assert_eq!(
        place(0, max, 16).encode(),
        Err(OpsEncodeError::Width {
            op: 0,
            field: "probes"
        })
    );
    assert_eq!(
        place(1, max, 0).encode(),
        Err(OpsEncodeError::WordIndex {
            op: 0,
            c: 1,
            words: 1
        })
    );
    let deposit = OpsStream {
        header: vec![],
        ops: vec![Op::Deposit {
            token_id: TokenId(1),
            amount: U256::from(1u8) << 128,
        }],
    };
    assert_eq!(
        deposit.encode(),
        Err(OpsEncodeError::Width {
            op: 0,
            field: "amount"
        })
    );
    let wide = OpsStream {
        header: vec![U256::ZERO; 256],
        ops: vec![],
    };
    assert_eq!(wide.encode(), Err(OpsEncodeError::Header { words: 256 }));
}

/// A TAKE op as EVENTS 3.1.3 lays it out: `7 | c u8 | flags u8 | amount u112 | maxLeft u80 | len u16 | list`, 29
/// bytes and the list.
fn take(c: u8, flags: u8, amount: u128, left: [u8; 10], len: u16, list: &[u8]) -> Vec<u8> {
    [
        vec![7, c, flags],
        u112(amount),
        left.to_vec(),
        len.to_be_bytes().to_vec(),
        list.to_vec(),
    ]
    .concat()
}

/// maxLeft's ten bytes holding a u80.
fn left80(value: u64) -> [u8; 10] {
    let mut left = [0u8; 10];
    left[2..].copy_from_slice(&value.to_be_bytes());
    left
}

/// Spec: EVENTS 3.1.3 (TAKE 0x07, 29 bytes and its list; flags bit 0 buyBase, 0x02 quote mode, 0x80 fill-or-kill with
/// maxLeft its tolerance; with REST 0x04 the probes at 0x70 and maxLeft's bytes `limitTick u32 | restPos u32` and two
/// the book does not read), 1.2 (every op counted in the index); OLO_INDEXING 3.2 (the list's length at op bytes 27-28)
#[test]
fn parses_take_ops_leading_the_stream() {
    let k = U256::from(0x1234u32);
    let c = U256::from(0x5678u32);
    // A buy in quote mode, fill-or-kill: flags 0x01 | 0x02 | 0x80.
    let buy = take(0, 0x83, 1_000_000, left80(5), 9, &[0xaa; 9]);
    // A sell with REST and 3 probes: flags 0x04 | 3 << 4; limit 26,250,000, rest position 7, bytes 25-26 0x0102.
    let mut rest_left = [0u8; 10];
    rest_left[..4].copy_from_slice(&26_250_000u32.to_be_bytes());
    rest_left[4..8].copy_from_slice(&7u32.to_be_bytes());
    rest_left[8..].copy_from_slice(&[1, 2]);
    let rest = take(1, 0x34, 2_000_000, rest_left, 3, &[1, 2, 3]);
    assert_eq!((buy.len(), &buy[27..29]), (29 + 9, &[0u8, 9][..]));
    assert_eq!(&rest[17..21], &26_250_000u32.to_be_bytes());
    let bytes = [header(&[k, c]), buy, rest, vec![2, 1, 0, 0, 0, 3]].concat();
    let stream = parse_ops(&bytes).unwrap();
    assert_eq!(
        stream.ops,
        vec![
            Op::Take(TakeOp {
                word: 0,
                buy_base: true,
                amount: U256::from(1_000_000u32),
                mode: TakeOpMode::Take {
                    quote_mode: true,
                    fill_or_kill: true,
                    max_left: U256::from(5u8)
                },
                list: vec![0xaa; 9],
            }),
            Op::Take(TakeOp {
                word: 1,
                buy_base: false,
                amount: U256::from(2_000_000u32),
                mode: TakeOpMode::Rest {
                    probes: 3,
                    limit: Tick(26_250_000),
                    rest_pos: Pos(7),
                    unread: 0x0102
                },
                list: vec![1, 2, 3],
            }),
            // The CANCEL is the stream's third op: index 2.
            Op::Cancel {
                word: 1,
                pos: Pos(3)
            },
        ]
    );
    assert_eq!(stream.encode().unwrap(), bytes);
    // Flags 0x75: a buy with REST and 7 probes, the widest REST; a TAKE with nothing after it.
    let widest = [header(&[k]), take(0, 0x75, 1, [0; 10], 0, &[])].concat();
    let parsed = parse_ops(&widest).unwrap();
    assert_eq!(
        parsed.ops,
        vec![Op::Take(TakeOp {
            word: 0,
            buy_base: true,
            amount: U256::from(1u8),
            mode: TakeOpMode::Rest {
                probes: 7,
                limit: Tick(0),
                rest_pos: Pos(0),
                unread: 0
            },
            list: vec![],
        })]
    );
    assert_eq!(parsed.encode().unwrap(), widest);
}

/// Spec: EVENTS 3.1.3 (decode errors: a TAKE after an op of another code; flags neither a subset of {0x01, 0x02, 0x80}
/// nor 0x04 with a subset of {0x01, 0x70}; an op cut short, a TAKE's list included; c ≥ nM)
#[test]
fn take_decode_errors() {
    let one = header(&[U256::from(1u8)]);
    let ok = take(0, 0x01, 1, [0; 10], 1, &[0]);
    assert_eq!(
        parse_ops(&[one.clone(), vec![2, 0, 0, 0, 0, 1], ok.clone()].concat()),
        Err(OpsError::TakeAfterOp { at: 39 })
    );
    assert!(parse_ops(&[one.clone(), ok.clone(), ok, vec![2, 0, 0, 0, 0, 1]].concat()).is_ok());
    assert_eq!(
        parse_ops(&[one.clone(), take(0, 0x01, 1, [0; 10], 10, &[0; 9])].concat()),
        Err(OpsError::Truncated { at: 33, code: 7 })
    );
    let mut cut = take(0, 0x01, 1, [0; 10], 0, &[]);
    cut.pop();
    assert_eq!(
        parse_ops(&[one.clone(), cut].concat()),
        Err(OpsError::Truncated { at: 33, code: 7 })
    );
    assert_eq!(
        parse_ops(&[one.clone(), take(1, 0x01, 1, [0; 10], 0, &[])].concat()),
        Err(OpsError::WordIndex {
            at: 33,
            c: 1,
            words: 1
        })
    );
    for flags in [0x08, 0x10, 0x40, 0x06, 0x84, 0x0c] {
        assert_eq!(
            parse_ops(&[one.clone(), take(0, flags, 1, [0; 10], 0, &[])].concat()),
            Err(OpsError::TakeFlags { at: 33, flags }),
            "flags {flags:#04x}"
        );
    }
}

/// Spec: EVENTS 3.1.3 (TAKE ops lead the stream; amount u112, maxLeft u80, the list's length a u16, REST's probes at
/// flag bits 4-6)
#[test]
fn the_encoder_refuses_a_take_no_stream_holds() {
    let op = |mode, amount, list: Vec<u8>| {
        Op::Take(TakeOp {
            word: 0,
            buy_base: false,
            amount,
            mode,
            list,
        })
    };
    let plain = |max_left| TakeOpMode::Take {
        quote_mode: false,
        fill_or_kill: true,
        max_left,
    };
    let rest = |probes| TakeOpMode::Rest {
        probes,
        limit: Tick(1),
        rest_pos: Pos(1),
        unread: 0,
    };
    let stream = |ops| OpsStream {
        header: vec![U256::ZERO],
        ops,
    };
    let one = U256::from(1u8);
    let max112 = (one << 112) - one;
    let max80 = (one << 80) - one;
    assert!(
        stream(vec![op(plain(max80), max112, vec![0; 65_535])])
            .encode()
            .is_ok()
    );
    let cancel = Op::Cancel {
        word: 0,
        pos: Pos(1),
    };
    assert_eq!(
        stream(vec![cancel, op(plain(one), one, vec![])]).encode(),
        Err(OpsEncodeError::TakeAfterOp { op: 1 })
    );
    let refused = |op: Op, field| {
        assert_eq!(
            stream(vec![op]).encode(),
            Err(OpsEncodeError::Width { op: 0, field })
        );
    };
    refused(op(plain(max80 + one), one, vec![]), "maxLeft");
    refused(op(plain(one), max112 + one, vec![]), "amount");
    refused(op(plain(one), one, vec![0; 65_536]), "list");
    assert!(stream(vec![op(rest(7), one, vec![])]).encode().is_ok());
    refused(op(rest(8), one, vec![]), "probes");
}

/// Spec: EVENTS 3.1.3 (decode errors: a code of 0 or above 7, an op cut short, a header past the data, c ≥ nM,
/// side bits 1-3)
#[test]
fn decode_errors() {
    let one = header(&[U256::from(1u8)]);
    assert_eq!(parse_ops(&[]), Err(OpsError::HeaderPastEnd { words: 0 }));
    assert_eq!(
        parse_ops(&[2, 0, 0]),
        Err(OpsError::HeaderPastEnd { words: 2 })
    );
    assert_eq!(
        parse_ops(&[one.clone(), vec![0]].concat()),
        Err(OpsError::UnknownCode { at: 33, code: 0 })
    );
    assert_eq!(
        parse_ops(&[one.clone(), vec![8]].concat()),
        Err(OpsError::UnknownCode { at: 33, code: 8 })
    );
    let mut cut = place(0, 1, 0, 1, 1);
    cut.pop();
    assert_eq!(
        parse_ops(&[one.clone(), cut].concat()),
        Err(OpsError::Truncated { at: 33, code: 1 })
    );
    let trailing = [one.clone(), vec![2, 0, 0, 0, 0, 1], vec![3, 0]].concat();
    assert_eq!(
        parse_ops(&trailing),
        Err(OpsError::Truncated { at: 39, code: 3 })
    );
    assert_eq!(
        parse_ops(&[one.clone(), vec![2, 1, 0, 0, 0, 1]].concat()),
        Err(OpsError::WordIndex {
            at: 33,
            c: 1,
            words: 1
        })
    );
    assert_eq!(
        parse_ops(&[one, place(0, 1, 0x02, 1, 1)].concat()),
        Err(OpsError::SideBits { at: 33, side: 0x02 })
    );
}

proptest::proptest! {
    /// Spec: EVENTS 1.5 (any bytes: a decode error, never a panic)
    #[test]
    fn any_bytes_parse_or_err(bytes in proptest::collection::vec(proptest::num::u8::ANY, 0..160)) {
        if let Ok(stream) = parse_ops(&bytes) {
            proptest::prop_assert!(stream.ops.len() <= bytes.len() / 6);
            // A stream that parses is canonical: its encoding is the bytes it came from.
            proptest::prop_assert_eq!(stream.encode().unwrap(), bytes);
        }
    }
}
