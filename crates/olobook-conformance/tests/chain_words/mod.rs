//! What the devnet tests share: the comparison of the core's state with the book's own words (`chain-words.jsonl`,
//! and the same reads made live at the head): STATE.md 9.2's reads; OLO_INDEXING 5.2. Each line is compared twice: with
//! this module's own reading of the state's words, and with the answers the core's verification list expects
//! (`olobook_core::state::chain_reads`), read by its `what`: OLO_INDEXING 1.7's `pairDefaultsOf` among them.

use alloy_primitives::{Address, U256};
use olobook_core::protocol::ids::{MarketId, Pos, Slot, TokenId, VersionNo};
use olobook_core::state::{DeploymentState, chain_reads};
use serde_json::Value;
use std::collections::BTreeMap;
use std::str::FromStr;

pub(crate) fn int(value: &Value) -> u64 {
    value.as_u64().unwrap()
}

fn word(value: &Value) -> U256 {
    U256::from_str(value.as_str().unwrap()).unwrap()
}

fn address(value: &Value) -> Address {
    Address::from_str(value.as_str().unwrap()).unwrap()
}

fn id32(value: &Value) -> u32 {
    u32::try_from(int(value)).unwrap()
}

fn id16(value: &Value) -> u16 {
    u16::try_from(int(value)).unwrap()
}

/// Compares the state with one line of `chain-words.jsonl`.
pub(crate) fn compare(state: &DeploymentState, line: &Value) {
    let block = int(&line["block"]);
    let book = state.book();
    for p in line["positions"].as_array().unwrap() {
        let key = (
            MarketId(id32(&p[0])),
            VersionNo(id16(&p[1])),
            Pos(id32(&p[2])),
        );
        assert_eq!(
            state.position_word(key).unwrap(),
            word(&p[3]),
            "block {block}: orderWord of {key:?}"
        );
    }
    for s in line["slots"].as_array().unwrap() {
        let key = (
            MarketId(id32(&s[0])),
            VersionNo(id16(&s[1])),
            address(&s[2]),
            Slot(id16(&s[3])),
        );
        let ours = book
            .slot(key)
            .map_or((U256::ZERO, U256::ZERO), |slot| (slot.word, slot.set));
        assert_eq!(
            ours,
            (word(&s[4]), word(&s[5])),
            "block {block}: batchOf of {key:?}"
        );
    }
    for c in line["configs"].as_array().unwrap() {
        let market = MarketId(id32(&c[0]));
        assert_eq!(
            book.config_word(market),
            Some(word(&c[1])),
            "block {block}: configOf({market})"
        );
    }
    for pot in line["pots"].as_array().unwrap() {
        let id = TokenId(id32(&pot[0]));
        let amount = U256::from_str(pot[1].as_str().unwrap()).unwrap();
        assert_eq!(
            book.fee_pot(id),
            amount,
            "block {block}: the pot of token {id}"
        );
    }
    compare_settings(state, line);
    compare_reads(state, line);
}

fn bytes(value: U256) -> Vec<u8> {
    value.to_be_bytes::<32>().to_vec()
}

fn address_bytes(value: &Value) -> Vec<u8> {
    address(value).into_word().to_vec()
}

/// What the chain answered at the line's block, by the `what` of the read that asks it (the format of
/// `olobook_core::state::chain_reads`): the settings, every pair's defaults with the globals, every pot and config,
/// and the positions and slots the block touched.
fn answers(line: &Value) -> BTreeMap<String, Vec<u8>> {
    let mut chain = BTreeMap::new();
    for (what, field) in [
        ("owner", "owner"),
        ("pendingOwner", "pendingOwner"),
        ("feeRecipient", "feeRecipient"),
    ] {
        chain.insert(what.to_owned(), address_bytes(&line[field]));
    }
    let listing = U256::from_str(line["listingFee"].as_str().unwrap()).unwrap();
    chain.insert("listingFeeCurrent".to_owned(), bytes(listing));
    let small = |v: u64| bytes(U256::from(v));
    let flag = |v: &Value| small(u64::from(v.as_bool().unwrap()));
    let globals = (int(&line["globalFloorPpm"]), int(&line["globalMakerBps"]));
    for p in line["pairs"].as_array().unwrap() {
        let what = format!(
            "pairDefaultsOf({:#x},{:#x})",
            address(&p[0]),
            address(&p[1])
        );
        let answer = [
            small(int(&p[2])),
            small(globals.0),
            flag(&p[3]),
            small(int(&p[4])),
            small(globals.1),
            flag(&p[5]),
        ];
        chain.insert(what, answer.concat());
    }
    for pot in line["pots"].as_array().unwrap() {
        let amount = U256::from_str(pot[1].as_str().unwrap()).unwrap();
        chain.insert(format!("balanceOf({},0)", int(&pot[0])), bytes(amount));
    }
    for c in line["configs"].as_array().unwrap() {
        chain.insert(format!("configOf({})", int(&c[0])), bytes(word(&c[1])));
    }
    for p in line["positions"].as_array().unwrap() {
        let what = format!("orderWord({}:{},{})", int(&p[0]), int(&p[1]), int(&p[2]));
        chain.insert(what, bytes(word(&p[3])));
    }
    for s in line["slots"].as_array().unwrap() {
        let (m, v, maker, slot) = (int(&s[0]), int(&s[1]), address(&s[2]), int(&s[3]));
        let what = format!("batchOf({m}:{v},{maker:#x},{slot})");
        chain.insert(what, [bytes(word(&s[4])), bytes(word(&s[5]))].concat());
    }
    chain
}

/// The `what` of the verification's read of `pairDefaultsOf(address(0), address(1))` (STATE.md 9.2).
pub(crate) fn global_pair_read() -> String {
    format!(
        "pairDefaultsOf({:#x},{:#x})",
        Address::ZERO,
        Address::with_last_byte(1)
    )
}

/// Whether a line leaves out the answer of the read `what`: a position or slot the block did not touch, and the whole
/// answer of `pairDefaultsOf(address(0), address(1))` (the line keeps its global floor and share, which every pair's
/// answer here carries). Those reads are compared at the head (anvil.rs).
fn left_out(what: &str) -> bool {
    what.starts_with("orderWord(") || what.starts_with("batchOf(") || what == global_pair_read()
}

/// The core's verification list at the line's block (STATE.md 9.2): every read the state answers, and each answer the
/// chain's, but those the line leaves out.
fn compare_reads(state: &DeploymentState, line: &Value) {
    let block = int(&line["block"]);
    let chain = answers(line);
    let reads = chain_reads(state);
    assert_eq!(reads.unanswered, Vec::<String>::new(), "block {block}");
    let differences: Vec<String> = (reads.reads.iter())
        .filter_map(|read| match chain.get(&read.what) {
            Some(answer) if *answer == read.expected => None,
            None if left_out(&read.what) => None,
            answer => Some(format!(
                "{}: ours {}, chain {:?}",
                read.what,
                alloy_primitives::hex::encode(&read.expected),
                answer.map(alloy_primitives::hex::encode)
            )),
        })
        .collect();
    assert_eq!(differences, Vec::<String>::new(), "block {block}");
}

/// Compares the settings, the pairs' defaults and the native balance with one line of `chain-words.jsonl`.
fn compare_settings(state: &DeploymentState, line: &Value) {
    let block = int(&line["block"]);
    let book = state.book();
    let settings = book.settings().unwrap();
    assert_eq!(
        settings.owner,
        address(&line["owner"]),
        "block {block}: owner"
    );
    let pending = address(&line["pendingOwner"]);
    assert_eq!(
        settings.pending_owner,
        (pending != Address::ZERO).then_some(pending),
        "block {block}"
    );
    assert_eq!(
        settings.fee_recipient,
        address(&line["feeRecipient"]),
        "block {block}: feeRecipient"
    );
    let listing = U256::from_str(line["listingFee"].as_str().unwrap()).unwrap();
    assert_eq!(
        settings.listing_fee, listing,
        "block {block}: listingFeeCurrent"
    );
    assert_eq!(
        u64::from(settings.global_fee_floor_ppm),
        int(&line["globalFloorPpm"]),
        "block {block}"
    );
    assert_eq!(
        u64::from(settings.global_maker_bps),
        int(&line["globalMakerBps"]),
        "block {block}"
    );
    for pair in line["pairs"].as_array().unwrap() {
        let key = (address(&pair[0]), address(&pair[1]));
        // pairDefaultsOf gives the global value where the pair has none of its own (v1-core).
        let own = book.pair_default(key).copied();
        let floor_set = own.is_some_and(|own| own.floor_set);
        let share_set = own.is_some_and(|own| own.share_set);
        let floor = own
            .filter(|own| own.floor_set)
            .map_or(settings.global_fee_floor_ppm, |own| own.floor_ppm);
        let share = own
            .filter(|own| own.share_set)
            .map_or(settings.global_maker_bps, |own| own.maker_bps);
        let chain = (
            int(&pair[2]),
            pair[3].as_bool().unwrap(),
            int(&pair[4]),
            pair[5].as_bool().unwrap(),
        );
        assert_eq!(
            (u64::from(floor), floor_set, u64::from(share), share_set),
            chain,
            "block {block}: pairDefaultsOf{key:?}"
        );
    }
    let native = U256::from_str(line["native"].as_str().unwrap()).unwrap();
    assert_eq!(
        settings.native_fees, native,
        "block {block}: the book's native balance"
    );
}
