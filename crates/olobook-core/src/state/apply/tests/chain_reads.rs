//! A verification's chain reads (STATE.md 9.2): which views are read, in which order, with which calldata, and the
//! answers the state expects, a pair's floor and share as a listing meets them (OLO_INDEXING 1.7). Market 1 of the
//! reducer tests (300 ppm, share 5,000 bps, the global floor 50 ppm and share 5,000 bps, the listing fee 10^16 wei):
//! Alice's ask at position 7 sold 500,000 and claimed (fee 150, her part 75, the pot `150 − 75` = 75 in token 2 at the
//! claim, OLO_INDEXING 5.4), her ask at position 8 cancelled, her slot 3 posted and her slot 4 posted then cancelled.

use alloy_primitives::{Address, U256, keccak256};

use super::batch::call;
use super::logs::*;
use super::market::{config, listed};
use super::pool::{P1, buy};
use crate::protocol::ids::{MarketId, Pos, Slot, VersionNo};
use crate::state::chain_reads::{chain_reads, selector};
use crate::state::types::{BookSettings, PairDefaults, PairTerms};

fn word(value: U256) -> Vec<u8> {
    value.to_be_bytes::<32>().to_vec()
}

fn small(value: u64) -> Vec<u8> {
    word(U256::from(value))
}

fn address(value: Address) -> Vec<u8> {
    value.into_word().to_vec()
}

fn next_owner() -> Address {
    Address::repeat_byte(0x0e)
}

/// `address(1)`, the global pair's second token.
fn one() -> Address {
    Address::with_last_byte(1)
}

/// The scenario of this module's header (blocks 100 to 106).
fn verified() -> Chain {
    let mut chain = listed();
    chain.ok(&[vec![
        fee_recipient_set(bob()),
        owner_proposed(next_owner()),
        pair_fee_floor_set(base_token(), quote_token(), 400),
    ]]);
    chain.ok(&[
        vec![placed(alice(), Word::new(P1, false, 2_000_000, 7).word())],
        vec![placed(alice(), Word::new(P1, false, 1_000_000, 8).word())],
    ]);
    chain.ok(&[
        vec![buy(7, 500_000)],
        vec![cancelled(
            alice(),
            Word::new(P1, false, 1_000_000, 8).word(),
        )],
    ]);
    let sold = Word::new(P1, false, 500_000, 7).word();
    chain.ok(&[vec![claimed(alice(), sold, U256::from(500_000u32))]]);
    let ask = |amount| main_word(&[(0, P1, 0, amount, false)]);
    chain.ok(&[
        vec![call(
            0,
            0b0001,
            ask(2_000_000),
            settlement_word(&[(0, 2_000_000)]),
        )],
        vec![batch_updated(
            alice(),
            batch_packed(0, 0b0001, 4, 1, 1),
            ask(1_000_000),
            settlement_word(&[(0, 1_000_000)]),
        )],
    ]);
    chain.ok(&[vec![batch_updated(
        alice(),
        batch_packed(3, 0b0001, 4, 1, 1),
        main_word(&[]),
        settlement_word(&[(0, 1_000_000)]),
    )]]);
    chain
}

/// Spec: STATE 9.2 (the views read: `owner`, `pendingOwner`, `feeRecipient`, `listingFeeCurrent`, `pairDefaultsOf`,
/// `balanceOf`, `configOf`, `orderWord`, `batchOf`); each selector the first four bytes of keccak256 of its signature
#[test]
fn every_views_selector_is_its_signatures() {
    let table = [
        (selector::OWNER, "owner()"),
        (selector::PENDING_OWNER, "pendingOwner()"),
        (selector::FEE_RECIPIENT, "feeRecipient()"),
        (selector::LISTING_FEE_CURRENT, "listingFeeCurrent()"),
        (
            selector::PAIR_DEFAULTS_OF,
            "pairDefaultsOf(address,address)",
        ),
        (selector::BALANCE_OF, "balanceOf(uint256,address)"),
        (selector::CONFIG_OF, "configOf(uint32)"),
        (selector::ORDER_WORD, "orderWord(uint256,uint32)"),
        (selector::BATCH_OF, "batchOf(uint256,address,uint16)"),
    ];
    for (selector, signature) in table {
        assert_eq!(
            selector[..],
            keccak256(signature.as_bytes())[..4],
            "{signature}"
        );
    }
}

/// Spec: OLO_INDEXING 1.7 (a listing meets the pair's own floor and share when set, 0 included, else the global ones);
/// EVENTS 4.1
#[test]
fn a_pairs_terms_are_its_own_where_set_and_the_global_ones_where_not() {
    let settings = BookSettings {
        owner: Address::ZERO,
        pending_owner: None,
        fee_recipient: Address::ZERO,
        listing_fee: U256::ZERO,
        global_fee_floor_ppm: 50,
        global_maker_bps: 10_000,
        native_fees: U256::ZERO,
    };
    let own = |floor: Option<u32>, share: Option<u32>| PairDefaults {
        floor_ppm: floor.unwrap_or(0),
        floor_set: floor.is_some(),
        maker_bps: share.unwrap_or(0),
        share_set: share.is_some(),
    };
    let terms = |own| {
        let PairTerms {
            floor_ppm,
            floor_set,
            maker_bps,
            share_set,
        } = PairTerms::of(own, &settings);
        (floor_ppm, floor_set, maker_bps, share_set)
    };
    assert_eq!(terms(None), (50, false, 10_000, false));
    // Pairs with a floor of their own and no share of their own.
    assert_eq!(
        terms(Some(own(Some(400), None))),
        (400, true, 10_000, false)
    );
    assert_eq!(terms(Some(own(None, Some(0)))), (50, false, 0, true));
    assert_eq!(
        terms(Some(own(Some(0), Some(7_000)))),
        (0, true, 7_000, true)
    );
}

/// Spec: STATE 9.2 (the settings, `pairDefaultsOf` of each known pair and of `(address(0), address(1))`, every fee
/// pot, every market's `configOf`, every live position's `orderWord` and every live slot's `batchOf`, compared with the
/// state's); EVENTS 4.6, 1.7 (live); OLO_INDEXING 1.7 (`pairDefaultsOf` gives the global floor and share of a pair with
/// none of its own); STATE 9.2 and 8.1 (`balanceOf` of every registered token, 0 included: a token with no pot entry
/// expects 0)
#[test]
fn a_verification_reads_every_view_of_the_list_in_order() {
    let chain = verified();
    let reads = chain_reads(&chain.state);
    assert_eq!(reads.unanswered, Vec::<String>::new());
    let alice = format!("{:#x}", alice());
    let what: Vec<&str> = reads.reads.iter().map(|r| r.what.as_str()).collect();
    assert_eq!(
        what,
        [
            "owner".to_owned(),
            "pendingOwner".to_owned(),
            "feeRecipient".to_owned(),
            "listingFeeCurrent".to_owned(),
            format!("pairDefaultsOf({:#x},{:#x})", base_token(), quote_token()),
            format!("pairDefaultsOf({:#x},{:#x})", Address::ZERO, one()),
            "balanceOf(1,0)".to_owned(),
            "balanceOf(2,0)".to_owned(),
            "configOf(1)".to_owned(),
            "orderWord(1:1,7)".to_owned(),
            format!("batchOf(1:1,{alice},3)"),
        ]
    );
    let answers: Vec<Vec<u8>> = reads.reads.iter().map(|r| r.expected.clone()).collect();
    let pair = [
        small(400),
        small(50),
        small(1),
        small(5_000),
        small(5_000),
        small(0),
    ]
    .concat();
    // The global pair: no floor or share of its own, the global ones.
    let global = [
        small(50),
        small(50),
        small(0),
        small(5_000),
        small(5_000),
        small(0),
    ]
    .concat();
    assert_eq!(
        answers[..9],
        [
            address(deployer()),
            address(next_owner()),
            address(bob()),
            small(10_000_000_000_000_000),
            pair,
            global,
            small(0),
            small(75),
            word(config(1, 1).word()),
        ]
    );
}

/// Spec: STATE 9.2 (each read by `eth_call` of the book's view: the selector, then each argument as a word); OLO_INDEXING
/// 1.1, 2 (a version's C: K with its tag); the answers the state's own words, `batchOf` its main word then its
/// settlement word
#[test]
fn each_reads_calldata_is_its_selector_and_its_arguments() {
    let chain = verified();
    let reads = chain_reads(&chain.state).reads;
    let c = word(config(1, 1).word());
    let calldata: Vec<Vec<u8>> = reads.iter().map(|r| r.calldata.clone()).collect();
    assert_eq!(
        calldata,
        [
            selector::OWNER.to_vec(),
            selector::PENDING_OWNER.to_vec(),
            selector::FEE_RECIPIENT.to_vec(),
            selector::LISTING_FEE_CURRENT.to_vec(),
            [
                selector::PAIR_DEFAULTS_OF.to_vec(),
                address(base_token()),
                address(quote_token()),
            ]
            .concat(),
            [selector::PAIR_DEFAULTS_OF.to_vec(), small(0), small(1)].concat(),
            [selector::BALANCE_OF.to_vec(), small(1), small(0)].concat(),
            [selector::BALANCE_OF.to_vec(), small(2), small(0)].concat(),
            [selector::CONFIG_OF.to_vec(), small(1)].concat(),
            [selector::ORDER_WORD.to_vec(), c.clone(), small(7)].concat(),
            [selector::BATCH_OF.to_vec(), c, address(alice()), small(3)].concat(),
        ]
    );
    let book = chain.state.book();
    let position = chain
        .state
        .position_word((MarketId(1), VersionNo(1), Pos(7)))
        .unwrap();
    let slot = book
        .slot((MarketId(1), VersionNo(1), alice(), Slot(3)))
        .unwrap();
    assert_eq!(
        (reads[9].expected.clone(), reads[10].expected.clone()),
        (word(position), [word(slot.word), word(slot.set)].concat())
    );
}

/// Spec: STATE 9.2 (`pairDefaultsOf(address(0), address(1))` expected like any pair: its own floor or share where the
/// owner set one, else the global ones); OLO_INDEXING 1.7: a global pair the owner gave a floor of 77 ppm is read once,
/// in its place among the known pairs, its own floor and the global share
#[test]
fn a_global_pair_the_owner_set_is_read_once_with_its_own_terms() {
    let mut chain = verified();
    chain.ok(&[vec![pair_fee_floor_set(Address::ZERO, one(), 77)]]);
    let reads = chain_reads(&chain.state).reads;
    let pairs: Vec<(&str, Vec<u8>)> = (reads.iter())
        .filter(|r| r.what.starts_with("pairDefaultsOf("))
        .map(|r| (r.what.as_str(), r.expected.clone()))
        .collect();
    let global = format!("pairDefaultsOf({:#x},{:#x})", Address::ZERO, one());
    let known = format!("pairDefaultsOf({:#x},{:#x})", base_token(), quote_token());
    let answer = |floor, set| {
        [
            small(floor),
            small(50),
            small(set),
            small(5_000),
            small(5_000),
            small(0),
        ]
        .concat()
    };
    assert_eq!(
        pairs,
        vec![
            (global.as_str(), answer(77, 1)),
            (known.as_str(), answer(400, 1)),
        ]
    );
}
