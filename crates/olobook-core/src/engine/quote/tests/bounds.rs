//! The bounds a quote suggests (BACKEND_API 3.4, `suggestedBounds`) on the worked market at 50 ppm, worked by hand:
//! Bob's ask of 5e12 at P 2.34567 and his bid at P 2.34467, both in units of 10,000. That every build meets them is
//! held by property in the builds' own tests.

use super::*;
use crate::engine::gas::GasPrice;
use crate::protocol::intent::ConfirmedBounds;

fn suggested(chain: &Chain, req: &TakeRequest, bps: u32, wallet: bool) -> ConfirmedBounds {
    let view = Overlay::new(&chain.state);
    let quoted = quote(&view, req).unwrap();
    suggested_bounds(&view, req, &quoted, bps, wallet).unwrap()
}

/// Spec: BACKEND_API 3.4 (`limitTick`: the maker tick of the average price moved by the slippage, a sale's rounded up;
/// `maxIn` what it pays at that tick, `minOut` its output less the slippage, rounded up; `X − A` unsold; null for the
/// book's own funding), 3.7 (the example: a sale of 1,111,000 at 50 bps has the limit 34,333,295)
#[test]
fn a_sales_bounds() {
    let chain = worked();
    let req = TakeRequest::new(MarketId(1), Fixed::BaseIn(u(1_111_000)), None);
    let of_the_book = ConfirmedBounds {
        // 2.34467 × 0.995 = 2.33294665, up to 2.33295.
        limit_tick: Some(Tick(34_333_295)),
        version: Some(VersionNo(1)),
        max_unsold: Some(u(1_000)),
        ..ConfirmedBounds::default()
    };
    assert_eq!(suggested(&chain, &req, 50, false), of_the_book);
    // It gives 2,602,452: × 0.995 = 2,589,439.74.
    let of_the_router = ConfirmedBounds {
        max_in: Some(u(1_110_000)),
        min_out: Some(u(2_589_440)),
        ..of_the_book
    };
    assert_eq!(suggested(&chain, &req, 50, true), of_the_router);
    // Slippage of nothing; and of all there is, a sale at any price, down to the lowest a maker rests at (OLO_INDEXING
    // 6).
    let limit = |bps| suggested(&chain, &req, bps, true).limit_tick;
    assert_eq!(limit(0), Some(Tick(BID)));
    assert_eq!(limit(10_000), Some(Tick(3_600_000)));
}

/// Spec: BACKEND_API 3.4 (each bound is wide enough for the take quoted and for the one that price alone picks);
/// TRANSACTIONS 3 ("When gas moves")
#[test]
fn the_bounds_leave_room_for_the_take_by_price_alone() {
    let mut chain = worked();
    // A thousand base a tick better than Bob's ask, not worth its gas: Bob's 111 units fill 1,110,000 exactly. By price
    // alone it fills first, and Bob's 111 units then pass the target by 1,000.
    rest(&mut chain, alice(), ASK - 1, false, u(1_000), 3);
    let mut req = TakeRequest::new(MarketId(1), Fixed::BaseOut(u(1_110_000)), None);
    req.gas = GasPrice::new(u(1), u(100));
    let quoted = quote(&Overlay::new(&chain.state), &req).unwrap();
    assert_eq!(quoted.params.amount, u(1_110_000));
    let expected = ConfirmedBounds {
        // 2.34567 × 1.005 = 2.35739835, down to 2.35739.
        limit_tick: Some(Tick(34_335_739)),
        version: Some(VersionNo(1)),
        max_extra_out: Some(u(1_000)),
        // The take by price alone pays the more, 2,606,040 and a fee of 131: × 1.005 = 2,619,201.855.
        max_in: Some(u(2_619_202)),
        min_out: Some(u(1_110_000)),
        ..ConfirmedBounds::default()
    };
    assert_eq!(suggested(&chain, &req, 50, true), expected);
}

/// Spec: BACKEND_API 3.4 (an exact input's `minOut` is of the lesser output of the two takes); TRANSACTIONS 3 ("When gas
/// moves")
#[test]
fn a_sales_least_output_is_of_the_take_that_gives_less() {
    // Alice's bid at a better price is not worth its gas, 620 wei: Bob's 111 units take 1,110,000 exactly and give
    // 2,602,452. By price alone hers fills first and Bob's 110 units after it. A thousand, a tick better, leave 9,000
    // unsold and give 2,581,481 less a fee of 130; ten thousand, 99 ticks better, 2,602,593 less 131.
    for (ticks, amount, given, least) in [
        (1, 1_000, 2_581_351, 2_568_445),
        (99, 10_000, 2_602_462, 2_589_440),
    ] {
        let mut chain = worked();
        rest(&mut chain, alice(), BID + ticks, true, u(amount), 3);
        let mut req = TakeRequest::new(MarketId(1), Fixed::BaseIn(u(1_110_000)), None);
        req.gas = GasPrice::new(u(1), u(10));
        let quoted = quote(&Overlay::new(&chain.state), &req).unwrap();
        assert_eq!(quoted.amounts(), (u(1_110_000), u(2_602_452)));
        let by_price = quote_by_price(&Overlay::new(&chain.state), &req, VersionNo(1)).unwrap();
        assert_eq!(by_price.amounts().1, u(given));
        // × 0.995 = 2,568,444.245 and 2,589,439.74.
        let bounds = suggested(&chain, &req, 50, true);
        assert_eq!(bounds.min_out, Some(u(least)));
        assert_eq!(bounds.max_in, Some(u(1_110_000)));
    }
}

/// Spec: BACKEND_API 3.4 (a budget's unspent quote, or with FOK the encoded maxLeft; `minOut` what the take gives at
/// the slippage at least); OLO_ROUTER (the recipe: of 1,111,000 quote 1,102,521 are paid for 470,000, maxLeft 23,458)
#[test]
fn a_budgets_bounds_allow_what_it_leaves() {
    let chain = worked();
    let mut req = TakeRequest::new(MarketId(1), Fixed::QuoteIn(u(1_111_000)), None);
    let bounds = suggested(&chain, &req, 0, true);
    assert_eq!(bounds.max_unspent, Some(u(8_479)));
    // The take gives 470,000, and a slippage of nothing leaves all of it.
    assert_eq!(bounds.min_out, Some(u(470_000)));
    assert_eq!(bounds.max_in, Some(u(1_111_000)));
    req.fok = true;
    let bounds = suggested(&chain, &req, 0, true);
    assert_eq!(bounds.max_unspent, Some(u(23_458)));
}

/// Spec: BACKEND_API 3.4 (`limitTick` never tighter than either take's worst fill); TRANSACTIONS 1 (a request's own
/// limit is a hard constraint)
#[test]
fn a_suggested_limit_holds_the_fills_and_the_requests_own() {
    let mut chain = market(50);
    rest(&mut chain, bob(), ASK, false, u(1_000_000), 1);
    rest(&mut chain, bob(), ASK + 5_000, false, u(1_000), 2);
    // The average is a hair past the first ask: 10 bps from it do not reach the second, 210 bps away.
    let mut req = TakeRequest::new(MarketId(1), Fixed::BaseOut(u(1_001_000)), None);
    assert_eq!(
        suggested(&chain, &req, 10, true).limit_tick,
        Some(Tick(ASK + 5_000))
    );
    req.limit_tick = Some(Tick(ASK + 6_000));
    assert_eq!(
        suggested(&chain, &req, 10, true).limit_tick,
        Some(Tick(ASK + 5_000))
    );
    // 500 bps would pass the request's own.
    assert_eq!(
        suggested(&chain, &req, 500, true).limit_tick,
        Some(Tick(ASK + 6_000))
    );
}

/// Spec: BACKEND_API 3.4 ("Each is wide enough for the take quoted and for the one that price alone picks", which the
/// build makes under `limitTick`); TRANSACTIONS 3 (dust)
#[test]
fn the_bounds_hold_a_take_by_price_whose_dust_shows_past_the_limit() {
    // Alice's 1,000 at the best price are not worth their gas; Bob's 1,000,005 leave 6,000 of the sale, dust to his
    // units of 10,000 at 43 bps less, which a limit at his first bid's price leaves out.
    let mut chain = market(50);
    rest(&mut chain, alice(), BID + 1, true, u(1_000), 1);
    rest(&mut chain, bob(), BID, true, u(1_000_005), 2);
    rest(
        &mut chain,
        bob(),
        BID - 1_000,
        true,
        u(5_000_000_000_000),
        3,
    );
    let view = Overlay::new(&chain.state);
    let mut req = TakeRequest::new(MarketId(1), Fixed::BaseIn(u(1_006_005)), None);
    req.gas = GasPrice::new(u(10), u(1));
    let quoted = quote(&view, &req).unwrap();
    assert_eq!((quoted.outcome.base, quoted.complete), (u(1_000_005), true));
    let bounds = suggested_bounds(&view, &req, &quoted, 0, true).unwrap();
    assert_eq!(bounds.limit_tick, Some(Tick(BID)));
    let within = TakeRequest {
        limit_tick: bounds.limit_tick,
        ..req
    };
    let by_price = quote_by_price(&view, &within, quoted.version).unwrap();
    assert_eq!(by_price.outcome.base, u(1_001_005));
    assert!(bounds.max_in.unwrap() >= u(1_001_005), "{bounds:?}");
}
