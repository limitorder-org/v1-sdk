//! What gas adds to a take (TRANSACTIONS 3, "Picking orders"; BACKEND_API 3.3, "Gas counts"): the gas that each order
//! and each flip adds to it, OLO_ROUTER's figures ("Gas") rounded and the same on every chain, since what differs there
//! is the tokens' transfers, which every take of a pair pays alike; and what a unit of gas costs in a token, by the
//! chain's gas price and the view's own USD prices (ALGORITHMS.md 4). A gas price only weighs takes against each other:
//! no amount and no bound comes from it.

use alloy_primitives::{U256, U512};
use std::collections::{BTreeMap, BTreeSet};

use crate::derived::rational::Rational;
use crate::derived::usd::UsdPrices;
use crate::engine::jit::JitOrder;
use crate::engine::walk::SimFill;
use crate::protocol::amount::{mul_wide, pow10, widen};
use crate::protocol::error::ArithmeticError;
use crate::protocol::ids::TokenId;
use crate::state::{OrderKey, SlotKey};

/// The gas of a router take's parts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TakeGas {
    /// The call, its token transfers included, before any order.
    pub(crate) call: u64,
    /// A pool order.
    pub(crate) pool_order: u64,
    /// A batch slot, once, however many of its sub-orders fill.
    pub(crate) slot: u64,
    /// Each sub-order of a slot.
    pub(crate) sub_order: u64,
    /// The flip that brings an order.
    pub(crate) flip: u64,
    /// The same for a pair of an older version, which moves to the current one.
    pub(crate) older_flip: u64,
}

/// The figures every take is weighed and estimated with (TRANSACTIONS 3, "What an order adds"; BACKEND_API 3.3).
pub(crate) const TAKE_GAS: TakeGas = TakeGas {
    call: 72_600,
    pool_order: 6_200,
    slot: 7_800,
    sub_order: 1_000,
    flip: 70_000,
    older_flip: 142_000,
};

// Gas figures of at most 1,000 orders and 255 flips: far below u64::MAX, so no sum here saturates.
impl TakeGas {
    /// What an order adds to a take that fills orders of the slots in `opened` already.
    pub(crate) fn order(&self, key: OrderKey, opened: &BTreeSet<SlotKey>) -> u64 {
        match key {
            OrderKey::Pool(_) => self.pool_order,
            OrderKey::Batch(slot, _) if opened.contains(&slot) => self.sub_order,
            OrderKey::Batch(..) => self.slot.saturating_add(self.sub_order),
        }
    }

    /// What a flip adds, beside the order it brings.
    pub(crate) fn flip(&self, flip: &JitOrder) -> u64 {
        if flip.version_tag == 0 {
            self.flip
        } else {
            self.older_flip
        }
    }

    /// The estimate of a router call that carries `flips` and fills `fills` (BACKEND_API 3.3: the call, and what its
    /// orders and flips add).
    pub(crate) fn router_call(&self, fills: &[SimFill], flips: &[JitOrder]) -> u64 {
        let mut opened = BTreeSet::new();
        let mut gas = self.call;
        for fill in fills {
            gas = gas.saturating_add(self.order(fill.order, &opened));
            if let OrderKey::Batch(slot, _) = fill.order {
                opened.insert(slot);
            }
        }
        // At most 255 flips.
        flips
            .iter()
            .fold(gas, |gas, flip| gas.saturating_add(self.flip(flip)))
    }
}

/// The scale of a price's numerator and of an exact quote sum: `P(t) = m × 10^(d − 43)` (OLO_INDEXING 1.2).
const PRICE_DECADES: u32 = 43;

/// What a unit of gas costs in a token: wei of it × 10^43, the scale an exact quote sum has, so that the gas of an
/// order adds to its quote.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GasPrice(U256);

impl GasPrice {
    /// `num / den` wei of the token for a unit of gas, rounded down at 10^−43 of a wei; none when that is 0 or passes
    /// 256 bits, which no price of a token that trades does.
    pub fn new(num: U256, den: U256) -> Option<Self> {
        let scale = pow10(PRICE_DECADES).ok()?;
        let scaled = widen(num).checked_mul(widen(scale))?;
        let price = scaled.checked_div(widen(den))?;
        crate::protocol::amount::narrow(price, "gas price")
            .ok()
            .filter(|price| !price.is_zero())
            .map(Self)
    }

    /// What `gas` costs, × 10^43.
    pub(crate) fn cost(&self, gas: u64) -> Result<U512, ArithmeticError> {
        mul_wide(U512::from(gas), widen(self.0))
    }
}

/// What a unit of gas costs on the chain now, in each token the view prices: the default, none, stands for a gas price
/// not read lately, and every take then goes by price alone (TRANSACTIONS 3, "Without a gas price").
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GasPrices(BTreeMap<TokenId, GasPrice>);

impl GasPrices {
    /// The chain's gas price, `wei_per_gas` of the native token, in each token `usd` prices: × the native token's USD
    /// price ÷ the token's (TRANSACTIONS 3, "What gas costs"), `weth` the router's WETH, whose price is the native
    /// token's. In WETH itself it needs no USD price. A token whose price does not fit is one without a price.
    pub fn of(wei_per_gas: U256, weth: Option<TokenId>, usd: &UsdPrices) -> Self {
        let Some(weth) = weth else {
            return Self::default();
        };
        let in_weth = GasPrice::new(wei_per_gas, U256::from(1u8)).map(|price| (weth, price));
        let native = usd.get(&weth).map(|price| &price.per_wei);
        let others = usd.iter().filter(|(token, _)| **token != weth);
        others
            .filter_map(|(token, price)| {
                Some((*token, in_token(wei_per_gas, native?, &price.per_wei)?))
            })
            .chain(in_weth)
            .collect()
    }

    /// What a unit of gas costs in `token`, when it is priced.
    pub fn in_token(&self, token: TokenId) -> Option<GasPrice> {
        self.0.get(&token).copied()
    }
}

impl FromIterator<(TokenId, GasPrice)> for GasPrices {
    fn from_iter<I: IntoIterator<Item = (TokenId, GasPrice)>>(prices: I) -> Self {
        Self(prices.into_iter().collect())
    }
}

/// `wei_per_gas × native ÷ token`, both USD a wei, at the price scale.
fn in_token(wei_per_gas: U256, native: &Rational, token: &Rational) -> Option<GasPrice> {
    let scale = pow10(PRICE_DECADES).ok()?;
    let price = Rational::amount(wei_per_gas)
        .mul(native)
        .and_then(|usd| usd.div(token))
        .and_then(|wei| wei.mul(&Rational::amount(scale)))
        .and_then(|scaled| scaled.floor_amount())
        .ok()?;
    (!price.is_zero()).then_some(GasPrice(price))
}

#[cfg(test)]
mod tests;
