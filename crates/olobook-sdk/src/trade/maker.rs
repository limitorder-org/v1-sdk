//! A maker's intents (TRANSACTIONS 1; BACKEND_API 3.1, 3.6): a LIMIT GTC or LIMIT_MAKER order (its tick the bound the
//! user confirms), an amend, a cancel, a claim, a slot's whole new content; and in thick mode the engine's plan of a
//! slot (OLO_INDEXING 6, "Batch slots"). Every intent is built and sent through the client (`prepare`, `submit`).

use alloy_primitives::{Address, U256};
use olobook_core::engine::ladder::{LadderRequest, SlotPlan, plan};
use olobook_core::engine::overlay::Overlay;
use olobook_core::protocol::ids::{MarketId, Slot, Tick};
use olobook_core::protocol::intent::{
    Action, Amount, ApprovalMode, Funding, Intent, LadderOrder, OrderRef, OrderType, Release, Side,
    TimeInForce,
};

use super::{Client, Mode};
use crate::error::SdkError;

/// A maker of a client.
pub struct Maker<'a> {
    client: &'a Client,
}

impl<'a> Maker<'a> {
    pub(super) fn new(client: &'a Client) -> Self {
        Self { client }
    }

    fn intent(&self, from: Address, market: MarketId, action: Action) -> Intent {
        Intent {
            chain_id: self.client.config().chain_id,
            from,
            market,
            action,
            funding: Funding::Wallet,
            via: None,
            release: None,
            approval: ApprovalMode::Exact,
            native_in: false,
            native_out: false,
            recipient: None,
            max_flips: None,
        }
    }

    /// A resting order of `quantity` base wei: LIMIT GTC (it may take first, `takeThenRest`) or LIMIT_MAKER (it only
    /// rests); its tick is the `limitTick` the user confirms. A `version` among the bounds is a LIMIT GTC's alone, the
    /// one it fills when it crosses; a LIMIT_MAKER never takes and is refused with one (TRANSACTIONS 1).
    pub fn order(
        &self,
        from: Address,
        market: MarketId,
        side: Side,
        quantity: U256,
        maker_only: bool,
    ) -> Intent {
        let (order_type, time_in_force) = if maker_only {
            (OrderType::LimitMaker, None)
        } else {
            (OrderType::Limit, Some(TimeInForce::Gtc))
        };
        self.intent(
            from,
            market,
            Action::Order {
                side,
                order_type,
                time_in_force,
                amount: Amount::Quantity(quantity),
            },
        )
    }

    /// An amend of `order` to `new_tick` and `new_quantity` base wei.
    pub fn amend(
        &self,
        from: Address,
        market: MarketId,
        order: OrderRef,
        new_tick: Tick,
        new_quantity: U256,
    ) -> Intent {
        self.intent(
            from,
            market,
            Action::Amend {
                order,
                new_tick,
                new_quantity,
            },
        )
    }

    /// A cancel of `order`, its release to `release`.
    pub fn cancel(
        &self,
        from: Address,
        market: MarketId,
        order: OrderRef,
        release: Release,
    ) -> Intent {
        let mut intent = self.intent(from, market, Action::Cancel { order });
        intent.release = Some(release);
        intent
    }

    /// A claim of `order`, its release to `release`.
    pub fn claim(
        &self,
        from: Address,
        market: MarketId,
        order: OrderRef,
        release: Release,
    ) -> Intent {
        let mut intent = self.intent(from, market, Action::Claim { order });
        intent.release = Some(release);
        intent
    }

    /// A slot's whole new content, up to four orders by index; `mask` the indices its call acts on, a post's orders, a
    /// cancel's sub-orders or a modify's changed indices (TRANSACTIONS 3, "Ladders": a modify requires it, and a thin
    /// SDK signs a modify only for an intent that names it).
    pub fn ladder(
        &self,
        from: Address,
        market: MarketId,
        slot: Slot,
        orders: [Option<LadderOrder>; 4],
        mask: Option<u8>,
    ) -> Intent {
        self.intent(from, market, Action::Ladder { slot, orders, mask })
    }

    /// The engine's plan of a slot on the followed state (thick mode only).
    pub fn plan(&self, req: &LadderRequest) -> Result<SlotPlan, SdkError> {
        match self.client.mode() {
            Mode::Thick { source, .. } => {
                Ok(source.read(|state| plan(&Overlay::new(state), req))??)
            }
            Mode::Thin { .. } => Err(SdkError::MissingFact(
                "a slot's plan needs the followed state (thick mode)",
            )),
        }
    }
}
