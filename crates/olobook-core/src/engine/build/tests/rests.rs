//! What an amend rests (TRANSACTIONS 3, "What an amend or a ladder rests"), the same for every order it can move: a
//! maker tick of the market, and an amount worth minQuote there. Tick 34,200,000 is P = 1 (OLO_INDEXING notation).

use super::pair::{ALL, amend_of, built, hosted_on};
use super::*;
use crate::derived::fixtures::*;
use crate::engine::error::TakeRefusal;
use crate::protocol::intent::Illegal;
use crate::state::test_support::periphery_logs::*;

/// P = 1.2: d = 38, j = 20,000.
const P12: u32 = 34_220_000;

/// The orders an amend can move, each an ask of `amount` at P = 1.5 in market 1 of `spacing` and `min_quote`: Alice's
/// at position 5, her sub-order 2 of slot 7, the clone's at position 6, and the clone's leg at position 2, whose bid at
/// P = 1 is empty.
fn four(spacing: u32, min_quote: u64, amount: u64) -> Chain {
    let listed = listed_as(Config {
        spacing,
        min_quote,
        ..market_config(1, 1, 2, 300)
    });
    let legs = [(P1, 0, 1), (P15, amount, 2)];
    let mut chain = hosted_on(listed, policy_set(true, 0), ALL, legs);
    place(&mut chain, alice(), P15, false, amount, 5);
    place(&mut chain, clone(), P15, false, amount, 6);
    let sub = Some((P15, false, u(amount)));
    post(&mut chain, alice(), 7, [None, None, sub, None]);
    chain
}

/// Bob buys `units` of each of the four, `quote` with `fee` for each.
fn each_filled(chain: &mut Chain, units: u32, quote: u64, fee: u64) {
    for pos in [2, 5, 6] {
        take(chain, bob(), true, pos, units, quote, fee);
    }
    let sub = TakeEv {
        key: market_key(1, 1),
        taker: bob(),
        buy: true,
        count: 1,
        base: u64::from(units),
        quote,
        fee,
        fills: batch_fills(alice(), 7, &[(2, 0, units)]),
    };
    chain.ok(&[vec![sub.ev()]]);
}

/// What an amend of each of the four to `tick` with `quantity` is refused for, the leg's last: none when it is built.
fn refusals(chain: &Chain, tick: u32, quantity: U256) -> [Option<BuildError>; 4] {
    let wallets = |order: OrderRef| {
        let amend = Action::Amend {
            order,
            new_tick: Tick(tick),
            new_quantity: quantity,
        };
        intent(amend, Funding::Wallet)
    };
    let version = VersionNo(1);
    let amends = [
        wallets(OrderRef::Pool {
            version,
            pos: Pos(5),
        }),
        wallets(OrderRef::Batch {
            version,
            slot: Slot(7),
            index: 2,
        }),
        amend_of(6, tick, quantity),
        amend_of(2, tick, quantity),
    ];
    amends.map(|amend| built(chain, &amend).err())
}

fn each(refusal: EngineError) -> [Option<BuildError>; 4] {
    [0; 4].map(|_| Some(BuildError::Engine(refusal)))
}

const BUILT: [Option<BuildError>; 4] = [None, None, None, None];

/// Spec: TRANSACTIONS 3 ("What an amend or a ladder rests": the new tick a maker tick of the market); OLO_INDEXING 1.2
/// (the maker ticks are 3,600,000 .. 66,599,999 on the spacing), 3 (modify, manageBatchSubs: TickOutOfRange)
#[test]
fn an_amend_rests_at_a_maker_tick() {
    // A spacing of 10, and a minQuote of 0, which any order of one unit is worth.
    let chain = four(10, 0, 2_000_000);
    let off = each(TakeRefusal::TickOutOfRange.into());
    for tick in [3_599_990, P2 + 1, P2 + 9, 66_599_999, 66_600_000] {
        assert_eq!(refusals(&chain, tick, u(1)), off, "{tick}");
    }
    for tick in [P2, P2 + 10, 66_599_990] {
        assert_eq!(refusals(&chain, tick, u(1)), BUILT, "{tick}");
    }
    // The lowest is one for every order, but the leg's is below its pair's bid.
    let below_its_bid = Some(BuildError::Leg(LegRefusal::BidNotBelowAsk));
    assert_eq!(
        refusals(&chain, 3_600_000, u(1)),
        [None, None, None, below_its_bid]
    );
}

/// Spec: TRANSACTIONS 3 ("What an amend or a ladder rests": the amount worth minQuote at the new tick); OLO_INDEXING
/// 1.2 (minQuote: the stored amount × P(t), `toUnits` keeping units below 2^30; an amount of 0 always fails), 3 (modify,
/// manageBatchSubs: SizeOutOfRange)
#[test]
fn an_amend_rests_what_is_worth_min_quote_as_stored() {
    // 1,100,000,000 at P = 1.2 is worth 1,320,000,000, one less than minQuote. 1,100,000,009 is worth more than that,
    // but is stored in units of 10 as 1,100,000,000.
    let chain = four(1, 1_320_000_001, 1_000_000_000);
    let below = each(EngineError::BelowMinQuote);
    assert_eq!(refusals(&chain, P12, u(1_100_000_009)), below);
    assert_eq!(refusals(&chain, P12, u(1_100_000_010)), BUILT);
    // The new tick's worth counts, not the old one's: 1,000,000,000 is worth 1,500,000,000 at P = 1.5.
    assert_eq!(refusals(&chain, P12, u(1_000_000_000)), below);
    let free = four(1, 0, 2_000_000);
    assert_eq!(refusals(&free, P2, U256::ZERO), below);
    assert_eq!(refusals(&free, P2, u(1)), BUILT);
}

/// Spec: TRANSACTIONS 3 ("What an amend or a ladder rests": an amend that keeps an order worth less than minQuote as it
/// is is refused, though the book takes it when it has fills to pay); OLO_INDEXING 1.2, 3 (a buy's quote is its exact
/// sum rounded up, its fee ceil(sum × feePpm / 10^6))
#[test]
fn an_amend_keeps_no_order_worth_less_than_min_quote() {
    // 1,000,000 bought at P = 1.5: quote 1,500,000, fee 450. The 1,000,000 left are worth 1,500,000.
    let mut chain = four(1, 1_000_000, 2_000_000);
    each_filled(&mut chain, 1_000_000, 1_500_000, 450);
    assert_eq!(refusals(&chain, P15, u(1_000_000)), BUILT);
    // 500,000 more: quote 750,000, fee 225. The 500,000 left are worth 750,000.
    each_filled(&mut chain, 500_000, 750_000, 225);
    let below = each(EngineError::BelowMinQuote);
    assert_eq!(refusals(&chain, P15, u(500_000)), below);
}

/// Spec: OLO_INDEXING 3 (modify, manageBatchSubs: MarketFrozen and NoOrder before TickOutOfRange, and that before
/// SizeOutOfRange); TRANSACTIONS 2 ("Payouts": a release only through a clone)
#[test]
fn an_amend_is_refused_for_its_order_before_what_it_rests() {
    let mut chain = four(1, 1, 2_000_000);
    let nowhere = Tick(3_599_999);
    assert_eq!(
        refusals(&chain, nowhere.0, U256::ZERO),
        each(TakeRefusal::TickOutOfRange.into())
    );
    assert_eq!(
        built(&chain, &amend_of(9, nowhere.0, U256::ZERO)),
        Err(BuildError::NothingToDo)
    );
    let released = Intent {
        release: Some(Release::Wallet),
        ..amend_of(2, nowhere.0, U256::ZERO)
    };
    assert!(matches!(
        built(&chain, &released),
        Err(BuildError::Illegal(Illegal { .. }))
    ));
    fee_changed(&mut chain);
    assert_eq!(
        refusals(&chain, nowhere.0, U256::ZERO),
        each(EngineError::MarketFrozen)
    );
}
