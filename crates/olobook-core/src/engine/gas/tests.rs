//! What gas adds to a take and what it costs (TRANSACTIONS 3, "Picking orders"; BACKEND_API 3.3), worked by hand.

use alloy_primitives::{Address, U256, U512};

use super::*;
use crate::derived::usd::{UsdPrice, UsdSource};
use crate::protocol::ids::{MarketId, Pos, Slot, Tick, VersionNo};

fn u(v: u64) -> U256 {
    U256::from(v)
}

fn fill(order: OrderKey) -> SimFill {
    SimFill {
        order,
        owner: Address::ZERO,
        tick: Tick(1),
        q: 0,
        units: 1,
    }
}

fn pool(pos: u32) -> OrderKey {
    OrderKey::Pool((MarketId(1), VersionNo(1), Pos(pos)))
}

fn sub(slot: u16, index: u8) -> OrderKey {
    let maker = Address::repeat_byte(0x11);
    OrderKey::Batch((MarketId(1), VersionNo(1), maker, Slot(slot)), index)
}

fn flip(version_tag: u64) -> JitOrder {
    JitOrder {
        clone: Address::ZERO,
        strategy: Address::ZERO,
        pair_id: 1,
        version_tag,
        is_bid: true,
        tick: Tick(1),
        quantity: u(1),
        leg: (MarketId(1), VersionNo(1), Pos(1)),
    }
}

/// Spec: TRANSACTIONS 3 ("What an order adds": 6,200 for a pool order; 7,800 for a batch slot, once, and 1,000 for each
/// of its orders; 70,000 more for an order that a flip brings, or 142,000 when its pair is of an older version);
/// BACKEND_API 3.3 (72,600, and what its orders and flips add), 3.7 (the example: one pool order, 78,800)
#[test]
fn a_router_calls_gas_is_its_orders_and_flips() {
    let gas = |fills: &[OrderKey], flips: &[JitOrder]| {
        let fills: Vec<SimFill> = fills.iter().map(|key| fill(*key)).collect();
        TAKE_GAS.router_call(&fills, flips)
    };
    assert_eq!(gas(&[pool(1)], &[]), 78_800);
    // Two slots, one of them with two orders, not side by side: 2 × 7,800 + 3 × 1,000 + 6,200.
    let slots = [sub(3, 0), pool(1), sub(4, 1), sub(3, 2)];
    assert_eq!(gas(&slots, &[]), 72_600 + 24_800);
    assert_eq!(gas(&[pool(1)], &[flip(0)]), 148_800);
    assert_eq!(gas(&[pool(1)], &[flip(7)]), 220_800);
    // TRANSACTIONS 3, "Flips": the dearest call, 64 flips of older versions' pairs and 1,000 orders, about 15.6 million
    // gas by OLO_ROUTER's own figures, stays under the 16,777,216 one transaction may use.
    let orders: Vec<OrderKey> = (0..1_000).map(pool).collect();
    let most = gas(&orders, &[flip(7); 64]);
    assert!((15_300_000..16_777_216).contains(&most), "{most}");
}

/// `num / den` USD a wei.
fn usd(num: u64, den: u128) -> UsdPrice {
    let per_wei = Rational::integer(num).div(&Rational::integer(den)).unwrap();
    UsdPrice {
        per_wei,
        source: UsdSource::Stablecoin,
    }
}

/// Spec: TRANSACTIONS 3 ("What gas costs": the gas × the chain's gas price × the native token's USD price ÷ the quote
/// token's, the native token's the router's WETH's; a WETH quote needs no USD price; without a gas price or a USD price
/// there is none)
#[test]
fn gas_is_priced_in_the_quote_token() {
    let (weth, usdc, other) = (TokenId(1), TokenId(2), TokenId(3));
    // WETH at 2,000 USD, 18 decimals; a stablecoin of 6.
    let prices = UsdPrices::from([
        (weth, usd(2_000, 10u128.pow(18))),
        (usdc, usd(1, 1_000_000)),
    ]);
    // 5 gwei × 100,000 gas is 5 × 10^14 wei: 0.0005 ETH, 1 USD.
    let cost = |gas: &GasPrices, token| {
        let scale = U512::from(10u8).pow(U512::from(43u8));
        gas.in_token(token)
            .map(|p| p.cost(100_000).unwrap() / scale)
    };
    let gas = GasPrices::of(u(5_000_000_000), Some(weth), &prices);
    assert_eq!(cost(&gas, weth), Some(U512::from(500_000_000_000_000u64)));
    assert_eq!(cost(&gas, usdc), Some(U512::from(1_000_000u32)));
    assert_eq!(cost(&gas, other), None);
    // A view that prices no WETH still counts gas where WETH is the quote.
    let unpriced = UsdPrices::from([(usdc, usd(1, 1_000_000))]);
    let gas = GasPrices::of(u(5_000_000_000), Some(weth), &unpriced);
    assert_eq!(cost(&gas, weth), Some(U512::from(500_000_000_000_000u64)));
    assert_eq!(cost(&gas, usdc), None);
    // No gas price, or a router with no WETH.
    assert_eq!(
        GasPrices::of(U256::ZERO, Some(weth), &prices),
        GasPrices::default()
    );
    assert_eq!(GasPrices::of(u(1), None, &prices), GasPrices::default());
}
