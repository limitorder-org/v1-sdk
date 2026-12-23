//! Books for the engine's tests, built through the reducer from hand-assembled logs (EVENTS.md 3), as the derived
//! layer's fixtures build theirs: OLO_INDEXING 6's worked market (6/6 decimals, 50 ppm, an ask and a bid of 5e12 base
//! wei, q 4, at P 2.34567 and 2.34467), orders of any q and size, and Flip to Make pairs with a leg filled.

pub(crate) mod books;

use alloy_primitives::{Address, U256};

use crate::derived::fixtures::{clone, listed_as, market_config, seat, strategy, with_clone};
use crate::engine::overlay::Overlay;
use crate::protocol::batch_word::{MainWord, SettlementWord, SubOrder};
use crate::protocol::grid::Stored;
use crate::protocol::ids::{MarketId, Pos, VersionNo};
use crate::protocol::params::{Tag, TakeParams};
use crate::protocol::take_list::{PoolEntry, TakeList};
use crate::state::test_support::logs::*;
use crate::state::test_support::periphery_logs::{Pair, by, pair_set, policy_set};

/// The worked ask's tick: P = 2.34567 (d = 38, j = 134,567).
pub(crate) const ASK: u32 = 34_334_567;
/// The worked bid's tick: P = 2.34467.
pub(crate) const BID: u32 = 34_334_467;

/// Market 1 (tokens 1 and 2, 6 decimals each) at `fee_ppm`, a 5,000 bps share, spacing 1, minQuote 1.
pub(crate) fn market(fee_ppm: u32) -> Chain {
    listed_as(market_config(1, 1, 2, fee_ppm))
}

/// A maker word of market 1 version `version`: tick | isBid << 26 | q << 27 | amount << 32 | pos << 144 | version << 176
/// | marketId << 192 (EVENTS.md 3.1.1), the amount `toUnits` of `amount` as the book stores it.
pub(crate) fn maker_word(tick: u32, is_bid: bool, amount: U256, pos: u32, version: u16) -> U256 {
    let stored = Stored::of(amount).unwrap();
    U256::from(tick)
        | (U256::from(u8::from(is_bid)) << 26)
        | (U256::from(stored.q) << 27)
        | (stored.amount().unwrap() << 32)
        | (U256::from(pos) << 144)
        | (U256::from(version) << 176)
        | (U256::from(1u8) << 192)
}

/// Bob's ask, or bid, of `amount` at `tick` in position `pos` of version 1 of another market than 1.
pub(crate) fn rest_in(
    chain: &mut Chain,
    market: u32,
    (tick, is_bid): (u32, bool),
    amount: U256,
    pos: u32,
) {
    // The market's id is the word's bits 192-223.
    let other = U256::from(market - 1) << 192;
    let word = maker_word(tick, is_bid, amount, pos, 1) + other;
    chain.ok(&[vec![placed(bob(), word)]]);
}

/// A block with `maker`'s Placed of `toUnits(amount)` at `tick`, position `pos`, market 1 version 1.
pub(crate) fn rest(
    chain: &mut Chain,
    maker: Address,
    tick: u32,
    is_bid: bool,
    amount: U256,
    pos: u32,
) {
    chain.ok(&[vec![placed(
        maker,
        maker_word(tick, is_bid, amount, pos, 1),
    )]]);
}

/// OLO_INDEXING 6's worked market at 50 ppm: Bob's ask of 5e12 at position 1 and his bid of 5e12 at position 2, q 4.
pub(crate) fn worked() -> Chain {
    let mut chain = market(50);
    let five = U256::from(5_000_000_000_000u64);
    rest(&mut chain, bob(), ASK, false, five, 1);
    rest(&mut chain, bob(), BID, true, five, 2);
    chain
}

/// A block with `maker`'s post of up to four sub-orders `(tick, is_bid, amount)` in slot `slot` of market 1 version 1
/// (BatchUpdated, EVENTS.md 3.1.2: kind 0, acted the posted indices).
pub(crate) fn post(
    chain: &mut Chain,
    maker: Address,
    slot: u16,
    orders: [Option<(u32, bool, U256)>; 4],
) {
    let mut subs = [SubOrder {
        tick: crate::protocol::ids::Tick(0),
        q: 0,
        open_units: 0,
    }; 4];
    let mut sides = [false; 4];
    let mut bases = [0u32; 4];
    let mut acted = 0u8;
    for (i, order) in orders.iter().enumerate() {
        if let Some((tick, is_bid, amount)) = order {
            let stored = Stored::of(*amount).unwrap();
            subs[i] = SubOrder {
                tick: crate::protocol::ids::Tick(*tick),
                q: stored.q,
                open_units: stored.units,
            };
            sides[i] = *is_bid;
            bases[i] = stored.units;
            acted |= 1 << i;
        }
    }
    let word = MainWord {
        used: true,
        subs,
        sides,
    }
    .encode()
    .unwrap();
    let set = SettlementWord { used: true, bases }.encode().unwrap();
    let packed = U256::from(acted) << 8 | U256::from(slot) << 128 | market_key(1, 1) << 144;
    chain.ok(&[vec![batch_updated(maker, packed, word, set)]]);
}

/// Market 1 as [`market`] lists it, with the clone of `owner()` ready to host pairs: its strategy enabled with no
/// minimum, its seat holding every action on every market.
pub(crate) fn hosting(fee_ppm: u32) -> Chain {
    let mut chain = market(fee_ppm);
    with_clone(&mut chain);
    let seated = vec![
        by(strategy(), policy_set(true, 0)),
        by(clone(), seat(u64::MAX, 15, true)),
    ];
    chain.block_from(&[seated]).unwrap();
    chain
}

/// A pair's leg: its tick, its amount (0 for an empty leg) and its position.
pub(crate) type LegOf = (u32, U256, u32);

/// A block that hosts pair `id` of the clone in version `version` of market 1, its bid leg and its ask leg.
pub(crate) fn host(chain: &mut Chain, id: u32, version: u16, bid: LegOf, ask: LegOf) {
    let mut tx = Vec::new();
    for ((tick, amount, pos), is_bid) in [(bid, true), (ask, false)] {
        if !amount.is_zero() {
            let word = maker_word(tick, is_bid, amount, pos, version);
            tx.push(by(book(), placed(clone(), word)));
        }
    }
    let pair = Pair {
        bid_pos: bid.2,
        ask_pos: ask.2,
        bid_tick: bid.0,
        ask_tick: ask.0,
        market: 1,
        version,
    };
    tx.push(by(strategy(), pair_set(id, pair)));
    chain.block_from(&[tx]).unwrap();
}

/// A block with Bob's take of `base` of the pool order at `pos` in version `version` of market 1, as the book walks it
/// and logs it.
pub(crate) fn fill(chain: &mut Chain, pos: u32, version: u16, base: U256) {
    let mut view = Overlay::new(&chain.state);
    let key = (MarketId(1), VersionNo(version));
    let order = view.pool((key.0, key.1, Pos(pos))).unwrap();
    let k = chain.state.book().market(key.0).unwrap().key;
    let v = chain.state.book().version(key).unwrap();
    let p = TakeParams {
        buy_base: !order.is_bid,
        amount: base,
        mode: 0,
        max_left: U256::ZERO,
        router: 0,
        tag: Tag {
            maker_bps: v.maker_bps,
            fee_ppm: v.fee_ppm,
            version: v.version,
        },
    };
    let entry = PoolEntry {
        pos: Pos(pos),
        tick: order.tick.0,
    };
    let list = TakeList::pool([entry]).unwrap();
    let take = crate::engine::walk::take(&mut view, k, &p, &list).unwrap();
    let ev = TakeEv {
        key: market_key(1, version),
        taker: bob(),
        buy: p.buy_base,
        count: 1,
        base: 0,
        quote: 0,
        fee: 0,
        fills: pool_fills(&[(pos, order.q, take.fills[0].units)]),
    };
    chain.ok(&[vec![ev.of([take.base, take.quote, take.fee])]]);
}

/// A pair hosted in version 1 whose bid leg Bob filled whole, waiting for the flip that adds its base to the ask leg:
/// `added` at `ask_tick` beside the `resting` already there, the legs in positions `pos` and `pos + 1`.
pub(crate) fn pending_ask(
    chain: &mut Chain,
    id: u32,
    (ask_tick, added, resting): (u32, U256, U256),
    pos: u32,
) {
    let bid = (BID - 1_000, added, pos);
    host(chain, id, 1, bid, (ask_tick, resting, pos + 1));
    fill(chain, pos, 1, added);
}
