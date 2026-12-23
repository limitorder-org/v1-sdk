//! States for the derived layer's tests, built through the reducer from hand-assembled logs (EVENTS.md 3), never by
//! writing the state directly: market 1 of two 6-decimal tokens (ids 1 and 2), 300 ppm, a 5,000 bps share, minQuote 1,
//! spacing 1, on which tick 34,200,000 is P = 1 (OLO_INDEXING notation: `P(t) = (100,000 + j) × 10^(d − 43)`).

use alloy_primitives::Address;

use crate::protocol::ids::TokenId;
use crate::state::test_support::logs::*;
use crate::state::test_support::periphery_logs::*;
use crate::state::{DeploymentConfig, TokenMetadata};

/// P = 0.99: d = 37, j = 890,000.
pub(crate) const P099: u32 = 34_190_000;
/// P = 1: d = 38, j = 0.
pub(crate) const P1: u32 = 34_200_000;
/// P = 1.01: d = 38, j = 1,000.
pub(crate) const P101: u32 = 34_201_000;
/// P = 1.5: d = 38, j = 50,000.
pub(crate) const P15: u32 = 34_250_000;
/// P = 2: d = 38, j = 100,000.
pub(crate) const P2: u32 = 34_300_000;
/// P = 2.5: d = 38, j = 150,000.
pub(crate) const P25: u32 = 34_350_000;

pub(crate) fn carol() -> Address {
    Address::repeat_byte(0x33)
}
pub(crate) fn owner() -> Address {
    Address::repeat_byte(0x0a)
}
pub(crate) fn clone() -> Address {
    Address::repeat_byte(0xc1)
}
pub(crate) fn strategy() -> Address {
    Address::repeat_byte(0x5a)
}
pub(crate) fn factory() -> Address {
    Address::repeat_byte(0xf1)
}
pub(crate) fn flip_factory() -> Address {
    Address::repeat_byte(0xf2)
}
pub(crate) fn router() -> Address {
    Address::repeat_byte(0x77)
}

/// Market `market`'s version 1 of tokens `base_id`/`quote_id` at `fee_ppm`.
pub(crate) fn market_config(market: u32, base_id: u32, quote_id: u32, fee_ppm: u32) -> Config {
    Config {
        base_id,
        quote_id,
        spacing: 1,
        min_quote: 1,
        proprietary: false,
        maker_bps: 5_000,
        fee_ppm,
        version: 1,
        market_id: market,
    }
}

/// The deployment with every source, its settings, market 1 listed (block 100) and both tokens' decimals 6.
pub(crate) fn listed() -> Chain {
    listed_as(market_config(1, 1, 2, 300))
}

/// The same deployment with market 1 listed as `market` says.
pub(crate) fn listed_as(market: Config) -> Chain {
    let mut chain = Chain::with(DeploymentConfig {
        chain_id: 56,
        book: book(),
        router: Some(router()),
        broker_factory: Some(factory()),
        flip_factory: Some(flip_factory()),
    });
    chain.ok(&[vec![
        global_fee_floor_set(market.fee_ppm.min(50)),
        global_maker_share_set(5_000),
        listing_fee_set(0),
        market_listed(1, base_token(), quote_token(), market.word()),
    ]]);
    set_decimals(&mut chain, 1, Some(6));
    set_decimals(&mut chain, 2, Some(6));
    chain
}

/// Sets a registered token's decimals as its registering block's metadata read (SYNC.md 5.3).
pub(crate) fn set_decimals(chain: &mut Chain, token: u32, decimals: Option<u8>) {
    let block = chain
        .state
        .book()
        .token(TokenId(token))
        .unwrap()
        .registered_block;
    let metadata = TokenMetadata {
        symbol: None,
        name: None,
        decimals,
        block,
    };
    chain
        .state
        .set_token_metadata(block, TokenId(token), metadata)
        .unwrap();
}

/// A block with `maker`'s Placed of `amount` base wei (q 0) at `tick`, position `pos`, market 1 version 1.
pub(crate) fn place(
    chain: &mut Chain,
    maker: Address,
    tick: u32,
    is_bid: bool,
    amount: u64,
    pos: u32,
) {
    let word = Word::new(tick, is_bid, amount, pos);
    chain.ok(&[vec![placed(maker, word.word())]]);
}

/// A block with `taker`'s Take of one pool record of market 1: `units` (q 0) of the order at `pos`, the take's quote
/// and fee as the book computes them, which each test works out by hand.
pub(crate) fn take(
    chain: &mut Chain,
    taker: Address,
    buy: bool,
    pos: u32,
    units: u32,
    quote: u64,
    fee: u64,
) {
    let ev = TakeEv {
        key: market_key(1, 1),
        taker,
        buy,
        count: 1,
        base: u64::from(units),
        quote,
        fee,
        fills: pool_fills(&[(pos, 0, units)]),
    };
    chain.ok(&[vec![ev.ev()]]);
}

/// Moves the chain's clock on: every later block is `secs` later than it would have been.
pub(crate) fn wait(chain: &mut Chain, secs: u64) {
    chain.waited += secs;
}

/// The clone of `owner()` and its strategy, registered through the factories (EVENTS.md 2.1), in one block.
pub(crate) fn with_clone(chain: &mut Chain) {
    chain
        .block_from(&[vec![
            by(clone(), clone_initialized(owner())),
            by(factory(), broker_created(owner(), clone())),
            by(strategy(), strategy_initialized(owner(), clone())),
            by(
                flip_factory(),
                strategy_created(owner(), clone(), strategy()),
            ),
        ]])
        .unwrap();
}

/// The strategy's seat on the clone (BROKER_HOSTING "Operators"): generation 1, `actions`, every market or none.
pub(crate) fn seat(expiry: u64, actions: u16, all_markets: bool) -> Ev {
    delegate_added(strategy(), expiry, 1, actions, all_markets)
}

/// On `chain`, the clone of `owner()` with its strategy's `policy` and `seat` (two blocks), then pair 1 of market 1
/// version 1 hosted in one block: each leg `(tick, amount, pos)`, the bid's then the ask's, placed when its amount is
/// above 0, and the PairSet in their transaction, which binds them (EVENTS.md 5.6).
pub(crate) fn hosted_pair(
    chain: Chain,
    (policy, seat): (Ev, Ev),
    legs: [(u32, u64, u32); 2],
) -> Chain {
    let [(bid_tick, bid, bid_pos), (ask_tick, ask, ask_pos)] = legs;
    let legs = [
        Word::new(bid_tick, true, bid, bid_pos),
        Word::new(ask_tick, false, ask, ask_pos),
    ];
    hosted_legs(chain, (policy, seat), legs)
}

/// `hosted_pair` with each leg's maker word, the bid's then the ask's: its q as given.
pub(crate) fn hosted_legs(mut chain: Chain, (policy, seat): (Ev, Ev), legs: [Word; 2]) -> Chain {
    with_clone(&mut chain);
    chain
        .block_from(&[vec![by(strategy(), policy), by(clone(), seat)]])
        .unwrap();
    let mut tx = Vec::new();
    for word in legs.iter().filter(|word| word.amount > 0) {
        tx.push(by(book(), placed(clone(), word.word())));
    }
    let [bid, ask] = legs;
    let pair = Pair {
        bid_pos: bid.pos,
        ask_pos: ask.pos,
        bid_tick: bid.tick,
        ask_tick: ask.tick,
        market: 1,
        version: 1,
    };
    tx.push(by(strategy(), pair_set(1, pair)));
    chain.block_from(&[tx]).unwrap();
    chain
}

/// Pair 1 with a bid of 1,000,000 at P1 in position 1 and an ask of 2 × 10^15 at P2 in position 2 at q 7 (units of
/// 10^7), `actions` on the seat; Bob sells 1,000,000 into the bid (quote 1,000,000, fee 300) and buys one unit of the
/// ask (base 10^7, quote 2 × 10^7, fee 6,000). The bid's base, below the ask's unit, adds nothing to it.
pub(crate) fn hosted_with_a_coarse_ask(actions: u16) -> Chain {
    let ask = Word {
        q: 7,
        ..Word::new(P2, false, 2_000_000_000_000_000, 2)
    };
    let legs = [Word::new(P1, true, 1_000_000, 1), ask];
    let mut chain = hosted_legs(
        listed(),
        (policy_set(true, 0), seat(u64::MAX, actions, true)),
        legs,
    );
    take(&mut chain, bob(), false, 1, 1_000_000, 1_000_000, 300);
    let buy = TakeEv {
        key: market_key(1, 1),
        taker: bob(),
        buy: true,
        count: 1,
        base: 10_000_000,
        quote: 20_000_000,
        fee: 6_000,
        fills: pool_fills(&[(2, 7, 1)]),
    };
    chain.ok(&[vec![buy.ev()]]);
    chain
}

/// Version 2 of market 1 made current: its fee 500 ppm.
pub(crate) fn fee_changed(chain: &mut Chain) {
    let v2 = Config {
        fee_ppm: 500,
        version: 2,
        ..market_config(1, 1, 2, 300)
    };
    chain.ok(&[vec![market_config_set(1, 2, v2.word())]]);
}
