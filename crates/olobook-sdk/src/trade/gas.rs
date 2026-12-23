//! What gas costs a thick client's takes (TRANSACTIONS 3, "Picking orders": "What gas costs", "Without a gas price"):
//! the chain's gas price, `eth_gasPrice` on the client's own node, in the market's quote token by the USD prices of the
//! followed state (ALGORITHMS.md 4), which the client settings of CONFIG.md 4 compute. A gas price only weighs orders
//! against each other: no amount and no bound comes from it.

use alloy_primitives::{Address, U256, address};
use olobook_core::derived::usd::{UsdPrices, UsdSettings, usd_price};
use olobook_core::engine::gas::GasPrices;
use olobook_core::protocol::ids::{MarketId, TokenId};
use olobook_core::state::DeploymentState;

/// USDT and USDC on BSC.
const BSC: [Address; 2] = [
    address!("55d398326f99059ff775485246999027b3197955"),
    address!("8ac76a51cc950d9822d68b83fe1ad97b32cd580d"),
];
/// USDC and USDT on Ethereum.
const ETHEREUM: [Address; 2] = [
    address!("a0b86991c6218b36c1d19d4a2e9eb0ce3606eb48"),
    address!("dac17f958d2ee523a2206206994597c13d831ec7"),
];
/// USDG on Robinhood Chain.
const ROBINHOOD_CHAIN: [Address; 1] = [address!("5fc5360d0400a0fd4f2af552add042d716f1d168")];
/// USDC on Base.
const BASE: [Address; 1] = [address!("833589fcd6edb6e08f4c7c32d4f71b54bda02913")];

/// The settings USD prices are computed with unless a client gives its own (CONFIG.md 4): the documented defaults, and
/// the chain's default stablecoins (4.1), none on a chain that has no list there.
pub fn usd_settings(chain_id: u64) -> UsdSettings {
    let stablecoins: &[Address] = match chain_id {
        1 => &ETHEREUM,
        56 => &BSC,
        4_663 => &ROBINHOOD_CHAIN,
        8_453 => &BASE,
        _ => &[],
    };
    UsdSettings {
        stablecoins: stablecoins.iter().copied().collect(),
        band_bps: 200,
        depth_floor_usd: 1_000,
        include_proprietary: false,
    }
}

/// The gas prices a take on `market` is weighed with: `wei_per_gas` in its quote token, × the native token's USD price
/// ÷ the quote token's, `weth`'s price the native token's; in WETH itself it needs none. No price without a WETH, or
/// when either token has no USD price: the market's takes then go by price alone.
pub(super) fn prices(
    state: &DeploymentState,
    market: MarketId,
    wei_per_gas: u128,
    (weth, settings): (Option<TokenId>, &UsdSettings),
) -> GasPrices {
    let Some(quote) = state.book().market(market).map(|m| m.quote_id) else {
        return GasPrices::default();
    };
    let usd: UsdPrices = weth
        .filter(|w| *w != quote)
        .into_iter()
        .flat_map(|w| [w, quote])
        // A price that cannot be computed is none.
        .filter_map(|token| Some((token, usd_price(state, token, settings).ok()??)))
        .collect();
    GasPrices::of(U256::from(wei_per_gas), weth, &usd)
}

#[cfg(test)]
mod tests;
