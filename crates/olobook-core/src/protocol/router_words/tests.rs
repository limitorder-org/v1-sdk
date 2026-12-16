//! The router's words, worked out from OLO_ROUTER's Interface table.

use alloy_primitives::{address, uint};

use super::*;
use crate::protocol::params::{Tag, mode};
use crate::protocol::take_list::PoolEntry;

const C1: U256 = uint!(0x000000010001000c8000000000000000000000003d0900010000000200000001_U256);

/// Spec: OLO_ROUTER Interface (amounts: amountIn bits 0-127 | amountOut bits 128-255)
#[test]
fn amounts_pack_in_and_out() {
    let amounts = Amounts {
        amount_in: U256::from(1_000_300u64),
        amount_out: U256::from(499_000u64),
    };
    let word = amounts.encode().unwrap();
    assert_eq!(
        word,
        U256::from(1_000_300u64) | (U256::from(499_000u64) << 128)
    );
    assert_eq!(Amounts::decode(word), amounts);
    let wide = Amounts {
        amount_in: U256::from(1u8) << 128,
        ..amounts
    };
    assert_eq!(
        wide.encode(),
        Err(RouterWordError::Width { field: "amountIn" })
    );
}

/// Spec: OLO_ROUTER Interface (dest: the recipient bits 0-159, the deadline bits 160-223, UNWRAP_OUT bit 255; bits
/// 224-254 not read, so a strict reader refuses them)
#[test]
fn dest_packs_recipient_deadline_and_unwrap() {
    let dest = Dest {
        recipient: address!("00000000000000000000000000000000000000aa"),
        deadline: 1_800_000_000,
        unwrap: true,
    };
    let word = dest.encode();
    let expected =
        U256::from(0xaau8) | (U256::from(1_800_000_000u64) << 160) | (U256::from(1u8) << 255);
    assert_eq!(word, expected);
    assert_eq!(Dest::decode(word).unwrap(), dest);
    assert_eq!(
        Dest::decode(word | (U256::from(1u8) << 224)),
        Err(RouterWordError::DestBits)
    );
}

fn hop_of(router: u8, flips: Vec<Flip>) -> Hop {
    Hop {
        c: C1,
        take: TakeParams {
            buy_base: true,
            amount: U256::ZERO,
            mode: mode::QUOTE,
            max_left: U256::ZERO,
            router,
            tag: Tag::default(),
        },
        keep: U256::from(3u8),
        list: TakeList::pool([
            PoolEntry {
                pos: Pos(7),
                tick: u32::MAX,
            },
            PoolEntry {
                pos: Pos(8),
                tick: u32::MAX,
            },
        ])
        .unwrap(),
        flips,
    }
}

/// Spec: OLO_ROUTER Interface (hops: C 32 | take 32 | keep 14 | list length 2 | list; with FLIPS the flips' count 1 and
/// 38 bytes a flip: strategy 20 | the pair's id 4 | restPos 4 | probes 1 | entry 2 | the pair's version tag 7, its C's
/// bits 174-223); "Flips" (the entry the byte offset in the list of the pool entry that names the leg)
#[test]
fn a_hop_with_a_flip() {
    // A version tag: maker share 5,000 bps (bits 174-187 of C, the tag's 0-13), fee 1,200 ppm (188-207, 14-33), version
    // 2 (208-223, 34-49).
    let tag = 5_000 | (1_200 << 14) | (2 << 34);
    let flip = Flip {
        strategy: address!("00000000000000000000000000000000000000bb"),
        pair_id: 40,
        rest_pos: Pos(41),
        probes: 3,
        entry: 11,
        version_tag: tag,
    };
    let hops = vec![hop_of(
        hop::FROM_PAYER | hop::TO_RECIPIENT | hop::FLIPS,
        vec![flip],
    )];
    let bytes = encode_hops(&hops).unwrap();
    // 32 + 32 + 14 + 2 + 19 (a 3-byte segment header and two entries) + 1 + 38.
    assert_eq!(bytes.len(), 138);
    assert_eq!(&bytes[64..78], &[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 3]);
    assert_eq!(&bytes[78..80], &[0, 19]);
    assert_eq!(bytes[99], 1);
    assert_eq!(bytes.len() - 100, FLIP_BYTES);
    // The flip: strategy at 100, the pair's id at 120, restPos at 124, probes at 128, entry at 129, the tag at 131-137.
    assert_eq!(&bytes[120..124], &40u32.to_be_bytes());
    assert_eq!(&bytes[131..138], &tag.to_be_bytes()[1..]);
    assert_eq!(decode_hops(&bytes).unwrap(), hops);
    // A second hop without flips follows directly.
    let two = vec![hops[0].clone(), hop_of(hop::TO_RECIPIENT, vec![])];
    assert_eq!(decode_hops(&encode_hops(&two).unwrap()).unwrap(), two);
}

/// Spec: OLO_ROUTER Interface (BadHop: a hop whose list or flips run past the end of `hops`, a flip whose entry, 8
/// bytes from its offset, runs past the hop's list; any of bits 206-255 set in a take word; a flip's version tag 7
/// bytes)
#[test]
fn bad_hops_are_refused() {
    let flip = |entry| Flip {
        strategy: Address::ZERO,
        pair_id: 1,
        rest_pos: Pos(2),
        probes: 0,
        entry,
        version_tag: 0,
    };
    // The list is 19 bytes: an entry at 11 ends at 19, one at 12 runs past.
    let past = encode_hops(&[hop_of(hop::FLIPS, vec![flip(12)])]).unwrap();
    assert_eq!(
        decode_hops(&past),
        Err(RouterWordError::FlipEntry { hop: 0, entry: 12 })
    );
    let ok = encode_hops(&[hop_of(hop::FLIPS, vec![flip(11)])]).unwrap();
    assert_eq!(
        decode_hops(&ok[..ok.len() - 1]),
        Err(RouterWordError::HopPastEnd { hop: 0 })
    );
    assert_eq!(
        encode_hops(&[hop_of(0, vec![flip(11)])]),
        Err(RouterWordError::Flips { hop: 0 })
    );
    // A version tag is 7 bytes.
    let wide = Flip {
        version_tag: 1 << 56,
        ..flip(11)
    };
    assert_eq!(
        encode_hops(&[hop_of(hop::FLIPS, vec![wide])]),
        Err(RouterWordError::Width {
            field: "versionTag"
        })
    );
    let mut tagged = encode_hops(&[hop_of(0, vec![])]).unwrap();
    tagged[32] = 0x01;
    assert_eq!(
        decode_hops(&tagged),
        Err(RouterWordError::TakeTag { hop: 0 })
    );
}
