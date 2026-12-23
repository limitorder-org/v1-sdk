//! A take as an answer describes it (BACKEND_API 3.3, "The take in an answer"), on OLO_INDEXING 6's worked market.

use super::*;
use crate::derived::fixtures::{clone, set_decimals, strategy};
use crate::engine::fixtures::*;
use crate::engine::quote::{TakeQuote, TakeRequest, quote};
use crate::protocol::intent::Fixed;
use crate::state::test_support::logs::*;

fn u(v: u64) -> U256 {
    U256::from(v)
}

fn quoted(chain: &Chain, fixed: Fixed) -> TakeQuote {
    let mut req = TakeRequest::new(MarketId(1), fixed, None);
    req.fok = true;
    req.max_flips = 1;
    quote(&Overlay::new(&chain.state), &req).unwrap()
}

fn estimated(chain: &Chain, fixed: Fixed, wallet: bool) -> EstimatedTake {
    let view = Overlay::new(&chain.state);
    quoted(chain, fixed)
        .estimated(&view, MarketId(1), wallet)
        .unwrap()
}

/// Spec: BACKEND_API 3.3 (`amountIn` a buy's quote with the fee in it, `amountOut` its base; `averagePrice` the quote /
/// base before the fee; a fill's `quote` `quoteDown(base, tick)`; `gas`, a router take of one pool order 78,800; "A
/// buy's quote before the fee is thus `amountIn − fee`"); OLO_INDEXING 6 (worked: "B' = 1,120,000 -> (1,120,000,
/// 2,627,283)")
#[test]
fn a_buy_pays_its_fee_beside_its_quote() {
    // 1,120,000 × 2.34567 = 2,627,150.4: a fill of 2,627,150, a quote of 2,627,151, a fee of ceil(131.35752).
    let fill = EstimatedFill {
        tick: Tick(ASK),
        base: u(1_120_000),
        quote: u(2_627_150),
    };
    let take = EstimatedTake {
        fills: vec![fill],
        flips: Vec::new(),
        amount_in: u(2_627_283),
        amount_out: u(1_120_000),
        // 2,627,151 / 1,120,000.
        average_price: Some("2.345670535714285714".to_owned()),
        fee: u(132),
        gas: Some(78_800),
    };
    assert_eq!(
        estimated(&worked(), Fixed::BaseOut(u(1_111_000)), true),
        take
    );
}

/// Spec: BACKEND_API 3.3 (`amountIn` a sale's base, `amountOut` its quote with the fee taken off; `gas` null for a take
/// on the book itself); OLO_INDEXING 6 (worked: "sell 1,111,000 base | (1,110,000, 2,602,452); quote 2,602,583, fee
/// 131")
#[test]
fn a_sale_on_the_book_itself_has_no_gas() {
    let take = estimated(&worked(), Fixed::BaseIn(u(1_111_000)), false);
    assert_eq!(
        (take.amount_in, take.amount_out, take.fee),
        (u(1_110_000), u(2_602_452), u(131))
    );
    assert_eq!(take.fills[0].quote, u(2_602_583));
    assert_eq!((take.flips.len(), take.gas), (0, None));
}

/// Spec: BACKEND_API 3.3 (`averagePrice` a `price` of 1.2, null when a token's decimals are unknown), 1.2 (whole quote
/// tokens per whole base token: `× 10^(base decimals − quote decimals)`)
#[test]
fn an_average_price_is_of_whole_tokens() {
    let mut chain = worked();
    let sale = Fixed::BaseIn(u(1_111_000));
    let average = |chain: &Chain| estimated(chain, sale, true).average_price;
    // 2,602,583 / 1,110,000 = 2.344669369369369369369…
    assert_eq!(average(&chain).as_deref(), Some("2.344669369369369369"));
    set_decimals(&mut chain, 1, Some(18));
    assert_eq!(
        average(&chain).as_deref(),
        Some("2344669369369.369369369369369369")
    );
    set_decimals(&mut chain, 1, Some(6));
    set_decimals(&mut chain, 2, Some(18));
    assert_eq!(average(&chain).as_deref(), Some("0.000000000002344669"));
    set_decimals(&mut chain, 2, None);
    assert_eq!(average(&chain), None);
    set_decimals(&mut chain, 2, Some(6));
    set_decimals(&mut chain, 1, None);
    assert_eq!(average(&chain), None);
}

/// Spec: BACKEND_API 3.3 (`flips`, each `{ orderListId, strategy, tick, quantity }`: the pair `"<clone>:<pairId>"`, the
/// FlipStrategy, the leg's tick and what the flip adds to it), 4.3 (`orderListId`), 1.2 (addresses in lowercase)
#[test]
fn a_flip_names_its_pair_and_what_it_adds() {
    let mut chain = hosting(50);
    rest(&mut chain, bob(), ASK, false, u(5_000_000_000_000), 1);
    pending_ask(&mut chain, 12, (ASK - 1_000, u(1_000_000), u(250_000)), 100);
    let take = estimated(&chain, Fixed::BaseOut(u(1_250_000)), true);
    let flip = EstimatedFlip {
        clone: clone(),
        pair_id: 12,
        strategy: strategy(),
        tick: Tick(ASK - 1_000),
        // The leg fills 1,250,000, of which 250,000 rested there.
        quantity: u(1_000_000),
    };
    assert_eq!(take.flips, [flip]);
    assert_eq!(take.fills[0].base, u(1_250_000));
    let named = EstimatedFlip {
        clone: Address::repeat_byte(0xAB),
        ..flip
    };
    assert_eq!(
        named.order_list_id(),
        "0xabababababababababababababababababababab:12"
    );
}

/// Spec: BACKEND_API 3.3 (`averagePrice` null when nothing fills)
#[test]
fn a_take_that_fills_nothing_has_no_price() {
    let chain = worked();
    let view = Overlay::new(&chain.state);
    let nothing =
        EstimatedTake::of(&view, (MarketId(1), true), &TakeOutcome::default(), None).unwrap();
    assert_eq!(nothing, EstimatedTake::default());
}
