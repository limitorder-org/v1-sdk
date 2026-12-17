//! The bounds derived from the ticks on OLO_INDEXING 6's worked market (6/6 decimals, 50 ppm; Bob's ask and bid of 5e12,
//! q 4, at P 2.34567 and 2.34467), against OLO_ROUTER's recipes: what each recipe was charged and received lies within
//! them, and each is the formula of `take_bounds` worked out by hand.

use super::*;

const ASK: Tick = Tick(34_334_567);
const BID: Tick = Tick(34_334_467);

fn u(v: u64) -> U256 {
    U256::from(v)
}

/// Spec: TRANSACTIONS 2 ("Price": a buy of `x` base pays at most `x × P(worst entry tick)` plus the fee, rounded up;
/// "A take's amount and FOK": a base-mode buy's FOK bounds the base received, a base-mode sell's amount the base
/// paid); OLO_ROUTER recipes ("exact out, buy exactly 1,111,000 B | B' = 1,120,000, FOK maxLeft 9,000 | charged
/// 2,627,283 Q": 2,627,150.4 up 2,627,151, its fee 131.36 up 132; "exact in, sell 1,111,000 B | E = 1,110,000, FOK
/// maxLeft 0 | 2,602,452 Q received": 2,602,583.7 down 2,602,583, less ceil(2,602,584 × 50 / 10^6) = 131)
#[test]
fn a_base_mode_takes_bounds_are_the_recipes_amounts() {
    assert_eq!(
        take_bounds(true, false, u(1_120_000), u(9_000), ASK, 50),
        Ok((u(2_627_283), u(1_111_000)))
    );
    assert_eq!(
        take_bounds(false, false, u(1_110_000), U256::ZERO, BID, 50),
        Ok((u(1_110_000), u(2_602_452)))
    );
    // Without FOK nothing guarantees a least amount: the tolerance is the amount itself.
    assert_eq!(
        take_bounds(false, false, u(1_110_000), u(1_110_000), BID, 50),
        Ok((u(1_110_000), U256::ZERO))
    );
}

/// Spec: TRANSACTIONS 2 ("A take's amount and FOK": a quote-mode buy's amount bounds the quote paid, and a least base
/// received is derived from the ticks and the least input spent; a quote-mode sell's FOK bounds the quote received);
/// OLO_ROUTER recipes ("exact in, spend 1,111,000 Q | FOK maxLeft 23,458 | 470,000 B received": at least (1,111,000 −
/// 23,458 − 2) / (1.00005 × 2.34567) = 463,614.4… down 463,614; "exact out, receive 1,111,000 Q | 1,134,447, FOK
/// maxLeft 23,447 | charged 480,000 B": at most 1,134,447 / (0.99995 × 2.34467) = 483,864.9… down 483,864)
#[test]
fn a_quote_mode_takes_bounds_hold_the_recipes_amounts() {
    let (paid, base) = take_bounds(true, true, u(1_111_000), u(23_458), ASK, 50).unwrap();
    assert_eq!((paid, base), (u(1_111_000), u(463_614)));
    assert!(base <= u(470_000));
    let (sold, quote) = take_bounds(false, true, u(1_134_447), u(23_447), BID, 50).unwrap();
    assert_eq!((sold, quote), (u(483_864), u(1_111_000)));
    assert!(sold >= u(480_000) && quote <= u(1_125_384));
}

/// Spec: OLO_INDEXING 1.2 (orders rest at maker ticks, 3,600,000 to 66,599,999): an entry past the grid bounds no
/// fill at a worse price than the grid's edge
#[test]
fn an_entry_past_the_maker_grid_is_bounded_at_its_edge() {
    assert_eq!(
        take_bounds(true, false, u(1_000), u(1_000), Tick(70_000_000), 0),
        take_bounds(true, false, u(1_000), u(1_000), MAX_TICK, 0)
    );
    assert_eq!(
        take_bounds(false, true, u(1_000), u(1_000), Tick(1), 0),
        take_bounds(false, true, u(1_000), u(1_000), MIN_MAKER_TICK, 0)
    );
}

/// Spec: TRANSACTIONS 1 (`maxIn` bounds one token: a call that can spend two has none), 2 (a ladder escrows each token
/// on its own; a cancel and a withdrawal pay nothing)
#[test]
fn one_amount_bounds_one_token() {
    let market = |base: u64, quote: u64| Spend::Market {
        base: u(base),
        quote: u(quote),
    };
    assert_eq!(market(0, 5).one(), Some(u(5)));
    assert_eq!(market(5, 0).one(), Some(u(5)));
    assert_eq!(market(5, 5).one(), None);
    assert_eq!(market(0, 0).one(), None);
    let token = |amount: u64| Spend::Token {
        token: Address::ZERO,
        amount: u(amount),
    };
    assert_eq!(token(7).one(), Some(u(7)));
    assert_eq!(token(0).one(), None);
}
