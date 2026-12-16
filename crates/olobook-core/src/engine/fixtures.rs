//! Books for the engine's tests, built through the reducer from hand-assembled logs (EVENTS.md 3), as the derived
//! layer's fixtures build theirs: OLO_INDEXING 6's worked market (6/6 decimals, 50 ppm, an ask and a bid of 5e12 base
//! wei, q 4, at P 2.34567 and 2.34467), and orders of any q and size.

use alloy_primitives::{Address, U256};

use crate::derived::fixtures::{listed_as, market_config};
use crate::protocol::batch_word::{MainWord, SettlementWord, SubOrder};
use crate::protocol::grid::Stored;
use crate::state::test_support::logs::*;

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
