//! The Solidity vectors (testdata/vectors/solidity-f223b4e.jsonl, testdata/README.md "Vectors"): the core's price
//! grid, `toUnits`, money rounding, the minQuote check, every params word, the tag and order id, and the take list's
//! pool entries and batch groups, held to the values the core contracts' own libraries and encoders computed; and every
//! take that ran, held within the bounds its amount, FOK and worst entry tick give (TRANSACTIONS 2, "Price").

#![cfg(test)]

use alloy_primitives::{Address, U256, hex};
use olobook_conformance::testdata;
use olobook_core::protocol::config_word::ConfigWord;
use olobook_core::protocol::grid::{
    Stored, fee_down, meets_min_quote, price, quote_down, quote_up, snap, tick_at, tick_at_or_below,
};
use olobook_core::protocol::ids::{Pos, Slot, Tick};
use olobook_core::protocol::params::{
    ModifyParams, PlaceParams, RestParams, SettleParams, Tag, TakeParams, amount_words, amounts_of,
    config_of, order_id,
};
use olobook_core::protocol::take_list::{BatchGroup, ListItem, PoolEntry, TakeList};
use serde_json::Value;
use std::str::FromStr;

/// The vectors of one kind.
fn vectors(kind: &str) -> Vec<Value> {
    let path = testdata().join("vectors/solidity-f223b4e.jsonl");
    let text = std::fs::read_to_string(&path).unwrap();
    let all: Vec<Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let some: Vec<Value> = all.into_iter().filter(|v| v["kind"] == kind).collect();
    assert!(!some.is_empty(), "no {kind} vectors");
    some
}

fn n(v: &Value, field: &str) -> U256 {
    U256::from_str_radix(v[field].as_str().unwrap(), 10).unwrap()
}

fn u32_of(v: &Value, field: &str) -> u32 {
    u32::try_from(n(v, field)).unwrap()
}

fn u8_of(v: &Value, field: &str) -> u8 {
    u8::try_from(n(v, field)).unwrap()
}

fn yes(v: &Value, field: &str) -> bool {
    v[field].as_str().unwrap() == "true"
}

fn bytes(v: &Value, field: &str) -> Vec<u8> {
    hex::decode(v[field].as_str().unwrap()).unwrap()
}

/// Spec: OLO_INDEXING 1.2 (P(t) = (100,000 + j) × 10^(d − 43), t = d × 900,000 + j)
#[test]
fn price_vectors() {
    for v in vectors("price") {
        let p = price(Tick(u32_of(&v, "tick")));
        assert_eq!(
            (p.decade, p.mantissa),
            (u32_of(&v, "decade"), u32_of(&v, "mantissa")),
            "{v}"
        );
    }
}

/// Spec: OLO_INDEXING 1.2 (toUnits: the smallest q with amount / 10^q below 2^30, units = floor(amount / 10^q))
#[test]
fn to_units_vectors() {
    for v in vectors("toUnits") {
        let stored = Stored::of(n(&v, "amount")).unwrap();
        assert_eq!(
            (stored.q, stored.units),
            (u8_of(&v, "q"), u32_of(&v, "units")),
            "{v}"
        );
    }
}

/// Spec: OLO_INDEXING 1.2 (quoteDown, quoteUp, feeDown of an amount at a tick and a fee)
#[test]
fn money_vectors() {
    for v in vectors("money") {
        let (a, t) = (n(&v, "amount"), Tick(u32_of(&v, "tick")));
        assert_eq!(quote_down(a, t).unwrap(), n(&v, "quoteDown"), "{v}");
        assert_eq!(quote_up(a, t).unwrap(), n(&v, "quoteUp"), "{v}");
        assert_eq!(
            fee_down(a, t, u32_of(&v, "ppm")).unwrap(),
            n(&v, "feeDown"),
            "{v}"
        );
    }
}

/// Spec: OLO_INDEXING 1.2 ("minQuote": stored × P(t) ≥ minQuote, without a division; a stored amount of 0 never is)
#[test]
fn worth_min_vectors() {
    for v in vectors("worthMin") {
        let ok =
            meets_min_quote(n(&v, "stored"), Tick(u32_of(&v, "tick")), n(&v, "minQuote")).unwrap();
        assert_eq!(ok, yes(&v, "ok"), "{v}");
    }
}

/// Spec: OLO_INDEXING 6 ("Maker prices: snap to the market's spacing, bids down and asks up (t - t % spacing, plus
/// spacing for an ask off it)")
#[test]
fn snap_vectors() {
    for v in vectors("snap") {
        let (t, spacing) = (Tick(u32_of(&v, "tick")), u32_of(&v, "spacing"));
        assert_eq!(snap(t, spacing, false), Tick(u32_of(&v, "down")), "{v}");
        assert_eq!(snap(t, spacing, true), Tick(u32_of(&v, "up")), "{v}");
    }
}

/// Spec: OLO_INDEXING 1.2 (P(t) = (100,000 + j) × 10^(d − 43); ticks run 1 .. 66,599,999, tick 0 never a price)
#[test]
fn tick_at_vectors() {
    let exp = |v: &Value| v["exp10"].as_str().unwrap().parse::<i32>().unwrap();
    for v in vectors("tickAt") {
        assert_eq!(
            tick_at(u32_of(&v, "mantissa"), exp(&v)),
            Some(Tick(u32_of(&v, "tick"))),
            "{v}"
        );
    }
    for v in vectors("tickAtOrBelow") {
        assert_eq!(
            tick_at_or_below(n(&v, "mantissa"), exp(&v)),
            Some(Tick(u32_of(&v, "tick"))),
            "{v}"
        );
    }
}

/// Spec: OLO_INDEXING 3 (place: isBid 0 | tick 1-26 | amount 27-138 | pos 139-170 | flags 171-178)
#[test]
fn place_word_vectors() {
    for v in vectors("placeW") {
        let p = PlaceParams {
            is_bid: yes(&v, "isBid"),
            tick: Tick(u32_of(&v, "tick")),
            amount: n(&v, "amount"),
            pos: Pos(u32_of(&v, "pos")),
            flags: u8_of(&v, "flags"),
        };
        assert_eq!(p.encode().unwrap(), n(&v, "word"), "{v}");
        assert_eq!(PlaceParams::decode(n(&v, "word")).unwrap(), p, "{v}");
    }
}

/// Spec: OLO_INDEXING 3 (cancel, claim: pos 0-31 | flags 32-39 | the tag 206-255); 1.1 (the tag is C's bits 174-223)
#[test]
fn settle_word_vectors() {
    for v in vectors("posW") {
        let p = SettleParams {
            pos: Pos(u32_of(&v, "pos")),
            flags: u8_of(&v, "flags"),
            tag: Tag::of_config(n(&v, "c")),
        };
        assert_eq!(p.encode().unwrap(), n(&v, "word"), "{v}");
        assert_eq!(SettleParams::decode(n(&v, "word")).unwrap(), p, "{v}");
    }
}

/// Spec: OLO_INDEXING 3 (modify: pos 0-31 | newTick 32-57 | newAmount 58-169 | flags 170-177 | the tag 206-255)
#[test]
fn modify_word_vectors() {
    for v in vectors("modifyW") {
        let p = ModifyParams {
            pos: Pos(u32_of(&v, "pos")),
            new_tick: Tick(u32_of(&v, "tick")),
            new_amount: n(&v, "amount"),
            flags: u8_of(&v, "flags"),
            tag: Tag::of_config(n(&v, "c")),
        };
        assert_eq!(p.encode().unwrap(), n(&v, "word"), "{v}");
        assert_eq!(ModifyParams::decode(n(&v, "word")).unwrap(), p, "{v}");
    }
}

/// Spec: OLO_INDEXING 3 (take: buyBase 0 | amount 1-112 | mode 113-120 | maxLeft 121-197 | the tag 206-255)
#[test]
fn take_word_vectors() {
    for v in vectors("takeW") {
        let p = TakeParams {
            buy_base: yes(&v, "buyBase"),
            amount: n(&v, "amount"),
            mode: u8_of(&v, "mode"),
            max_left: n(&v, "maxLeft"),
            router: 0,
            tag: Tag::of_config(n(&v, "c")),
        };
        assert_eq!(p.encode().unwrap(), n(&v, "word"), "{v}");
        assert_eq!(TakeParams::decode(n(&v, "word")).unwrap(), p, "{v}");
    }
}

/// Spec: OLO_INDEXING 3 (takeThenRest: buyBase 0 | amount 1-112 | mode 113-120 | limitTick 121-146 | pos 147-178 | the
/// fills' tag 206-255)
#[test]
fn rest_word_vectors() {
    for v in vectors("restW") {
        let p = RestParams {
            buy_base: yes(&v, "buyBase"),
            amount: n(&v, "amount"),
            mode: u8_of(&v, "mode"),
            limit_tick: Tick(u32_of(&v, "limitTick")),
            pos: Pos(u32_of(&v, "pos")),
            tag: Tag::of_config(n(&v, "c")),
        };
        assert_eq!(p.encode().unwrap(), n(&v, "word"), "{v}");
        assert_eq!(RestParams::decode(n(&v, "word")).unwrap(), p, "{v}");
    }
}

/// Spec: OLO_INDEXING 1.1 (K = C without the tag; the tag's fields; the market key C >> 208); 1.4 (the order id `pos |
/// tag << 206`); 3 (the book forms C as `k | (p >> 206) << 174`)
#[test]
fn tag_vectors() {
    for v in vectors("tag") {
        let c = n(&v, "c");
        let word = ConfigWord::decode(c);
        let tag = Tag::of_config(c);
        assert_eq!(word.key(), n(&v, "key"), "{v}");
        assert_eq!(
            (tag.maker_bps, tag.fee_ppm),
            (u32_of(&v, "makerBps"), u32_of(&v, "feePpm")),
            "{v}"
        );
        assert_eq!(u32::from(tag.version.0), u32_of(&v, "version"), "{v}");
        assert_eq!(word.market_id.0, u32_of(&v, "marketId"), "{v}");
        assert_eq!(c >> 208, n(&v, "marketKey"), "{v}");
        let id = order_id(Pos(u32_of(&v, "pos")), tag).unwrap();
        assert_eq!(id, n(&v, "orderId"), "{v}");
        assert_eq!(tag.carried().unwrap(), n(&v, "tagCarried"), "{v}");
        assert_eq!(
            config_of(n(&v, "key"), Tag::carried_by(id)).unwrap(),
            n(&v, "withTag"),
            "{v}"
        );
    }
}

/// Spec: OLO_INDEXING 3.1 (kind 0 pool entries: `pos u32 | tick u32`)
#[test]
fn pool_entry_vectors() {
    for v in vectors("poolEntry") {
        let entry = PoolEntry {
            pos: Pos(u32_of(&v, "pos")),
            tick: u32_of(&v, "tick"),
        };
        let list = TakeList::pool([entry]).unwrap().encode().unwrap();
        // The segment header, then the entry's 8 bytes.
        assert_eq!(&list[3..], bytes(&v, "bytes").as_slice(), "{v}");
    }
}

/// Spec: OLO_INDEXING 3.1 (kind 1 batch groups: `maker 20 | slot u16 | mask u8 | an entry tick u32 per bit of mask, in
/// index order`)
#[test]
fn slot_group_vectors() {
    for v in vectors("slotGroup") {
        let mask = u8_of(&v, "mask");
        let ticks: Vec<u32> = (0..4)
            .filter(|i| mask >> i & 1 == 1)
            .map(|i| u32_of(&v, &format!("t{i}")))
            .collect();
        let group = BatchGroup {
            maker: Address::from_str(v["maker"].as_str().unwrap()).unwrap(),
            slot: Slot(u16::try_from(n(&v, "slot")).unwrap()),
            mask,
            ticks,
        };
        let list = TakeList::of([ListItem::Batch(group.clone())]).unwrap();
        let encoded = list.encode().unwrap();
        assert_eq!(&encoded[3..], bytes(&v, "bytes").as_slice(), "{v}");
        assert_eq!(TakeList::decode(&encoded).unwrap(), list, "{v}");
    }
}

/// Spec: OLO_INDEXING 3 (manageBatchSubs' amountWords: [0] amount0 0-111 | amount1 112-223, [1] amount2 0-111 | amount3
/// 112-223); the batchW vectors' params words are not read (testdata/README.md "Vectors"), their amount words are the
/// layout of the core devnet-full and devnet-cf530eb run
#[test]
fn batch_amount_word_vectors() {
    for v in vectors("batchW") {
        let amounts = [n(&v, "a0"), n(&v, "a1"), n(&v, "a2"), n(&v, "a3")];
        // w0 is the params word before the tag, w1 and w2 the amount words, as the calldata sends them.
        assert_eq!(
            amount_words(amounts).unwrap(),
            [n(&v, "w1"), n(&v, "w2")],
            "{v}"
        );
        assert_eq!(
            amounts_of([n(&v, "w1"), n(&v, "w2")]).unwrap(),
            amounts,
            "{v}"
        );
    }
}

/// Spec: TRANSACTIONS 2 ("Price": every fill at its entry's tick or better, so the bounds derived from the ticks hold:
/// a buy pays at most and receives at least, a sell pays at most and receives at least, what its amount, FOK's
/// `maxLeft` and its worst entry tick give; with IOC nothing guarantees a least amount), 5 (check 6, which holds a
/// take to them); held to what the core contracts' book charged and paid on each take that ran (a buy's quote paid is
/// the logged quote plus the fee, a sell's received the quote less it)
#[test]
fn every_take_that_ran_stays_within_its_derived_bounds() {
    use olobook_core::engine::quote::worst_of;
    use olobook_core::protocol::params::mode;
    let mut ran = 0;
    for v in vectors("take") {
        if v["error"].as_str().is_some_and(|e| e != "0x") {
            continue;
        }
        let p = TakeParams::decode(n(&v, "params")).unwrap();
        let list = TakeList::decode(&bytes(&v, "list")).unwrap();
        let worst = list
            .items()
            .flat_map(|item| match item {
                ListItem::Pool(e) => vec![e.tick],
                ListItem::Batch(g) => g.ticks,
            })
            .reduce(|a, b| if p.buy_base { a.max(b) } else { a.min(b) });
        let Some(worst) = worst else { continue };
        let fok = p.mode & mode::FOK != 0;
        let tolerance = if fok { p.max_left } else { p.amount };
        let fee = Tag::of_config(n(&v, "c")).fee_ppm;
        let quote_mode = p.mode & mode::QUOTE != 0;
        let (quote, base) = worst_of(
            p.buy_base,
            quote_mode,
            p.amount,
            tolerance,
            Tick(worst),
            fee,
        )
        .unwrap();
        // A buy: the quote paid, the base received. A sell: the quote received, the base paid.
        let (quote_amount, base_amount) = (n(&v, "quoteAmount"), n(&v, "baseAmount"));
        if p.buy_base {
            assert!(quote_amount <= quote && base_amount >= base, "{v}");
        } else {
            assert!(base_amount <= base && quote_amount >= quote, "{v}");
        }
        ran += 1;
    }
    assert!(ran >= 70, "{ran} takes ran");
}
