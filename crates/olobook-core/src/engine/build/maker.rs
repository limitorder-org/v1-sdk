//! The build rules of a maker's entries (TRANSACTIONS 2: LIMIT GTC and LIMIT_MAKER, amend, cancel, claim, ladder,
//! through the book or a Broker clone, its `Settlement` `Intent::clone_settlement`'s): the plans of `limit` and
//! `ladder` as calls, their settle flags those of the funding; what each enforces, its whole escrow, `build` derives
//! from the call. An amend, a cancel or a claim acts on an order the chain holds as the maker's: a pool word's owner
//! field is its maker, the wallet or the clone (OLO_INDEXING 2, 3: NotOrderOwner otherwise), a sub-order the maker's
//! slot's; a claim needs something to claim at the view (TRANSACTIONS 3, "Nothing to claim": the book reverts it,
//! NothingToClaim, and claims a batch slot's every filled sub-order at once), so a batch claim names its slot
//! (`OrderRef::Slot`; TRANSACTIONS 3, "A batch claim names its slot"). A claim by a sub-order's index, and an amend or
//! a cancel of a slot, are refused (`order.kind`).

use alloy_primitives::{Address, U256};

use super::{BuildContext, BuildError, Planned, maker_of, missing, place_flags, take_settle};
use crate::derived::balances::leg_at;
use crate::engine::error::EngineError;
use crate::engine::estimate::EstimatedTake;
use crate::engine::ladder::{LadderRequest, plan as ladder_plan};
use crate::engine::limit::{LimitPlan, LimitRequest, RestPlan, check_rests, limit_crossing};
use crate::engine::overlay::Overlay;
use crate::protocol::batch_word::BatchKind;
use crate::protocol::calls::{BookCall, BrokerCall, Call};
use crate::protocol::ids::{MarketId, Slot, Tick, VersionNo};
use crate::protocol::intent::{Amount, ConfirmedBounds, Illegal, Intent, OrderRef, Release, Side};
use crate::protocol::market_op::MarketOp;
use crate::protocol::params::{BatchParams, ModifyParams, SettleParams, Tag};
use crate::state::SlotKey;

pub(super) fn limit_order(
    view: &Overlay<'_>,
    intent: &Intent,
    bounds: &ConfirmedBounds,
    ctx: &BuildContext,
    maker_only: bool,
    order: (Side, Amount),
) -> Result<Planned, BuildError> {
    let (side, amount) = order;
    let Amount::Quantity(quantity) = amount else {
        return Err(BuildError::Illegal(Illegal {
            parameter: "quoteOrderQty",
        }));
    };
    let limit_tick = bounds.limit_tick.ok_or(missing("limitTick"))?;
    let is_bid = side == Side::Buy;
    let mut req = LimitRequest {
        market: intent.market,
        is_bid,
        quantity,
        limit_tick,
        maker_only,
        maker: maker_of(intent),
        settle: place_flags(intent),
        seed: ctx.seed,
        version: bounds.version,
    };
    let crossing =
        crate::engine::limit::crosses(view, intent.market, is_bid, limit_tick, maker_of(intent));
    if crossing && !maker_only {
        req.settle = take_settle(intent);
        if bounds.version.is_none() {
            return Err(missing("version"));
        }
    }
    let planned = match limit_crossing(view, &req, crossing)? {
        LimitPlan::Place { k, params, .. } => {
            let pos = params.pos;
            let (main, to) = maker_call(intent, ctx, MarketOp::Place { k, p: params })?;
            let version = view
                .state()
                .book()
                .market(intent.market)
                .map(|m| m.current_version)
                .ok_or(EngineError::UnknownMarket(intent.market))?;
            Planned {
                expected_order: Some(OrderRef::Pool { version, pos }),
                ..Planned::of(main, to)
            }
        }
        LimitPlan::TakeThenRest(plan) => {
            let RestPlan {
                k,
                params,
                list,
                outcome,
                ..
            } = *plan;
            // Its take alone, on the book itself.
            let estimated = EstimatedTake::of(view, (intent.market, is_bid), &outcome, None)?;
            let op = MarketOp::TakeThenRest { k, list, p: params };
            let (main, to) = maker_call(intent, ctx, op)?;
            Planned::taking(main, to, estimated)
        }
    };
    Ok(Planned {
        crosses: Some(crossing),
        ..planned
    })
}

/// A book operation as the book's entry, or the clone's with the `Settlement` the intent and the operation call for.
pub(super) fn maker_call(
    intent: &Intent,
    ctx: &BuildContext,
    op: MarketOp,
) -> Result<(Call, Address), BuildError> {
    let settlement = intent.clone_settlement(&op)?;
    Ok(match intent.via {
        Some(clone) => (Call::Broker(BrokerCall::Op { op, settlement }), clone),
        None => (Call::Book(BookCall::Op(op)), ctx.book),
    })
}

fn version_tag(
    view: &Overlay<'_>,
    market: MarketId,
    version: VersionNo,
) -> Result<Tag, BuildError> {
    let v = view
        .state()
        .book()
        .version((market, version))
        .ok_or(EngineError::UnknownVersion(market, version))?;
    Ok(Tag {
        maker_bps: v.maker_bps,
        fee_ppm: v.fee_ppm,
        version,
    })
}

/// Amend (TRANSACTIONS 2: book `modify`, clone `amend`; its maxIn, required, the whole new escrow): a pool order of the
/// current version (an older version's is MarketFrozen), or a batch sub-order by a modify of its index, each to a maker
/// tick and an amount worth minQuote there ([`check_rests`]). A clone's order that is a Flip to Make leg is amended by
/// its strategy's `amendPair` (`pair`), and by nothing else.
pub(super) fn amend(
    view: &Overlay<'_>,
    intent: &Intent,
    ctx: &BuildContext,
    change: (OrderRef, Tick, U256),
) -> Result<Planned, BuildError> {
    let (order, new_tick, new_quantity) = change;
    let market = view
        .state()
        .book()
        .market(intent.market)
        .ok_or(EngineError::UnknownMarket(intent.market))?;
    let (version, is_bid, op) = amend_op(view, intent, market.key, change)?;
    if version != market.current_version {
        return Err(BuildError::Engine(EngineError::MarketFrozen));
    }
    // A release the request cannot ask for, and an order the book would not rest, are refused whatever the order is.
    let (main, to) = maker_call(intent, ctx, op)?;
    check_rests(market, new_tick, new_quantity)?;
    if let (Some(clone), OrderRef::Pool { version, pos }) = (intent.via, order)
        && let Some((pair, is_bid)) = leg_at(view.state(), clone, (intent.market, version, pos))
    {
        return super::pair::amend(
            view,
            intent,
            clone,
            (pair, is_bid),
            (new_tick, new_quantity),
        );
    }
    Ok(Planned {
        order_side: Some(is_bid),
        ..Planned::of(main, to)
    })
}

/// An amend's operation: a pool order's modify, or a batch sub-order's manageBatchSubs modify of its index (its side
/// kept); the order the maker's.
fn amend_op(
    view: &Overlay<'_>,
    intent: &Intent,
    k: U256,
    change: (OrderRef, Tick, U256),
) -> Result<(VersionNo, bool, MarketOp), BuildError> {
    let (order, new_tick, new_quantity) = change;
    match order {
        OrderRef::Pool { version, pos } => {
            let o = view
                .pool((intent.market, version, pos))
                .filter(|o| o.maker == maker_of(intent))
                .ok_or(BuildError::NothingToDo)?;
            let tag = version_tag(view, intent.market, version)?;
            let p = ModifyParams {
                pos,
                new_tick,
                new_amount: new_quantity,
                flags: place_flags(intent),
                tag,
            };
            Ok((version, o.is_bid, MarketOp::Modify { k, p }))
        }
        OrderRef::Batch {
            version,
            slot,
            index,
        } => {
            let o = view
                .sub((intent.market, version, maker_of(intent), slot), index)
                .ok_or(BuildError::NothingToDo)?;
            let (mut ticks, mut sides, mut amounts) = ([Tick(0); 4], [false; 4], [U256::ZERO; 4]);
            let i = usize::from(index.min(3));
            if let (Some(t), Some(s), Some(a)) =
                (ticks.get_mut(i), sides.get_mut(i), amounts.get_mut(i))
            {
                (*t, *s, *a) = (new_tick, o.is_bid, new_quantity);
            }
            let mask = 1u8.checked_shl(u32::from(index)).unwrap_or(0);
            let kind = BatchKind::Modify;
            let tag = version_tag(view, intent.market, version)?;
            let p = BatchParams {
                kind,
                slot,
                flags: place_flags(intent),
                mask,
                ticks,
                sides,
                tag,
            };
            Ok((version, o.is_bid, MarketOp::Batch { k, p, amounts }))
        }
        // A slot is a claim's (TRANSACTIONS 3, "A batch claim names its slot").
        OrderRef::Slot { .. } => Err(BuildError::Illegal(Illegal {
            parameter: "order.kind",
        })),
    }
}

/// Cancel or claim (TRANSACTIONS 2: no flag into the book account, WALLET to the wallet; a clone's Settlement): a claim
/// only of an order with something to claim at the view, a pool order's unclaimed fill or one in a batch sub-order's
/// slot (TRANSACTIONS 3, "Nothing to claim").
pub(super) fn settle(
    view: &Overlay<'_>,
    intent: &Intent,
    ctx: &BuildContext,
    order: OrderRef,
    claim: bool,
) -> Result<Planned, BuildError> {
    let market = view
        .state()
        .book()
        .market(intent.market)
        .ok_or(EngineError::UnknownMarket(intent.market))?;
    let flags = match (intent.via, intent.release.unwrap_or(Release::Book)) {
        (None, Release::Wallet) => 0x02,
        (None, Release::Book) | (Some(_), _) => 0,
    };
    let op = match order {
        OrderRef::Pool { version, pos } => {
            let key = (intent.market, version, pos);
            view.pool(key)
                .filter(|o| o.maker == maker_of(intent))
                .ok_or(BuildError::NothingToDo)?;
            if claim && view.pool_unclaimed(key).is_zero() {
                return Err(BuildError::NothingToDo);
            }
            let p = SettleParams {
                pos,
                flags,
                tag: version_tag(view, intent.market, version)?,
            };
            if claim {
                MarketOp::Claim { k: market.key, p }
            } else {
                MarketOp::Cancel { k: market.key, p }
            }
        }
        OrderRef::Batch {
            version,
            slot,
            index,
        } => {
            // A batch claim pays the slot's every filled sub-order: it names the slot (TRANSACTIONS 3).
            if claim {
                return Err(BuildError::Illegal(Illegal {
                    parameter: "order.kind",
                }));
            }
            let key = (intent.market, version, maker_of(intent), slot);
            view.sub(key, index).ok_or(BuildError::NothingToDo)?;
            let mask = 1u8.checked_shl(u32::from(index)).unwrap_or(0);
            batch_settle(
                view,
                intent,
                market.key,
                (BatchKind::Cancel, slot, mask, flags),
                version,
            )?
        }
        OrderRef::Slot { version, slot } => {
            if !claim {
                return Err(BuildError::Illegal(Illegal {
                    parameter: "order.kind",
                }));
            }
            let key = (intent.market, version, maker_of(intent), slot);
            if !slot_has_fill(view, key) {
                return Err(BuildError::NothingToDo);
            }
            batch_settle(
                view,
                intent,
                market.key,
                (BatchKind::Claim, slot, 0, flags),
                version,
            )?
        }
    };
    let (main, to) = maker_call(intent, ctx, op)?;
    Ok(Planned::of(main, to))
}

/// A batch cancel or claim of `slot` in `version`: its kind, slot, mask and flags, no order named.
fn batch_settle(
    view: &Overlay<'_>,
    intent: &Intent,
    k: U256,
    (kind, slot, mask, flags): (BatchKind, Slot, u8, u8),
    version: VersionNo,
) -> Result<MarketOp, BuildError> {
    let p = BatchParams {
        kind,
        slot,
        flags,
        mask,
        ticks: [Tick(0); 4],
        sides: [false; 4],
        tag: version_tag(view, intent.market, version)?,
    };
    Ok(MarketOp::Batch {
        k,
        p,
        amounts: [U256::ZERO; 4],
    })
}

/// Whether a sub-order of the slot holds an unclaimed fill (a build's view holds no simulated batch fill).
fn slot_has_fill(view: &Overlay<'_>, key: SlotKey) -> bool {
    view.state()
        .book()
        .slot(key)
        .is_some_and(|s| s.orders.iter().flatten().any(|o| !o.unclaimed.is_zero()))
}

/// A ladder (TRANSACTIONS 2: `manageBatchSubs`, each token's new escrows whole, which no one maxIn holds; 3,
/// "Ladders"): one call, or refused when it needs two (changes with drops, a slot of an older version) or none. The
/// request's mask, when given, is the indices the call acts on, a post's orders, a modify's or a cancel's mask, and is
/// refused when it is not; a modify requires it.
pub(super) fn ladder(
    view: &Overlay<'_>,
    intent: &Intent,
    ctx: &BuildContext,
    req: LadderRequest,
    mask: Option<u8>,
) -> Result<Planned, BuildError> {
    let plan = ladder_plan(view, &req)?;
    let market = view
        .state()
        .book()
        .market(intent.market)
        .ok_or(EngineError::UnknownMarket(intent.market))?;
    // TRANSACTIONS 3, "Ladders": a slot that rests in an older version is refused whatever the request, its sub-orders
    // there cancelled first, each by its own cancel; a ladder's calls are the current version's (TRANSACTIONS 5).
    if plan
        .calls
        .iter()
        .any(|c| c.version.1 != market.current_version)
    {
        return Err(BuildError::TwoTransactions);
    }
    let [call] = plan.calls.as_slice() else {
        return Err(if plan.calls.is_empty() {
            BuildError::NothingToDo
        } else {
            BuildError::TwoTransactions
        });
    };
    let acted = match call.params.kind {
        BatchKind::Modify | BatchKind::Cancel => call.params.mask,
        // A post's orders, those with an amount; the plan makes no replace and no claim.
        BatchKind::Post | BatchKind::Replace | BatchKind::Claim => (0u8..4)
            .zip(call.amounts)
            .filter(|(_, a)| !a.is_zero())
            .fold(0, |m, (i, _)| {
                m | 1u8.checked_shl(u32::from(i)).unwrap_or(0)
            }),
    };
    if mask.is_none() && call.params.kind == BatchKind::Modify {
        return Err(missing("mask"));
    }
    if mask.is_some_and(|m| m != acted) {
        return Err(BuildError::Illegal(Illegal { parameter: "mask" }));
    }
    let op = MarketOp::Batch {
        k: market.key,
        p: call.params,
        amounts: call.amounts,
    };
    let (main, to) = maker_call(intent, ctx, op)?;
    Ok(Planned::of(main, to))
}
