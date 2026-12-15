//! The build rules of a maker's entries (TRANSACTIONS 2: LIMIT GTC and LIMIT_MAKER, amend, cancel, claim, ladder,
//! through the book or a Broker clone; 4: their approvals): the plans of `limit` and `ladder` as calls, their settle
//! flags those of the funding, and maxIn each entry's whole escrow. An amend, a cancel or a claim acts on an order the
//! chain holds as the maker's: a pool word's owner field is its maker, the wallet or the clone (OLO_INDEXING 2, 3:
//! NotOrderOwner otherwise), a sub-order the maker's slot's.

use alloy_primitives::{Address, U256};

use super::{
    Build, BuildContext, BuildError, Enforced, Estimated, Need, maker_of, place_flags, preview,
    take_settle, tokens, unenforceable,
};
use crate::engine::error::EngineError;
use crate::engine::ladder::{LadderRequest, plan as ladder_plan};
use crate::engine::limit::{LimitPlan, LimitRequest, limit};
use crate::engine::overlay::Overlay;
use crate::protocol::calls::{BookCall, BrokerCall, Call, Settlement};
use crate::protocol::grid::{Stored, quote_up};
use crate::protocol::ids::{MarketId, Tick, VersionNo};
use crate::protocol::intent::{
    Amount, ConfirmedBounds, Funding, Illegal, Intent, OrderRef, Release, Side,
};
use crate::protocol::market_op::MarketOp;
use crate::protocol::params::{BatchParams, ModifyParams, SettleParams, Tag};

pub(super) fn limit_order(
    view: &Overlay<'_>,
    intent: &Intent,
    bounds: &ConfirmedBounds,
    ctx: &BuildContext,
    maker_only: bool,
    order: (Side, Amount),
) -> Result<Build, BuildError> {
    let (side, amount) = order;
    let Amount::Quantity(quantity) = amount else {
        return Err(BuildError::Illegal(Illegal {
            parameter: "quoteOrderQty",
        }));
    };
    let limit_tick = bounds.limit_tick.ok_or(preview("limitTick"))?;
    let is_bid = side == Side::Buy;
    let (base, quote_token) = tokens(view, intent.market)?;
    let token_in = if is_bid { quote_token } else { base };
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
    let wallet = intent.funding != Funding::BookOnly;
    let crossing =
        crate::engine::limit::crosses(view, intent.market, is_bid, limit_tick, maker_of(intent));
    if crossing && !maker_only {
        req.settle = take_settle(intent);
        if bounds.version.is_none() {
            return Err(preview("version"));
        }
    }
    let (op, max_in, estimated) = limit_op(view, intent.market, limit(view, &req)?);
    let (main, to) = maker_call(intent, ctx, op, None);
    let needs: Vec<Need> = wallet
        .then_some(Need {
            token: token_in,
            spender: to,
            amount: max_in,
        })
        .into_iter()
        .collect();
    Ok(Build {
        main,
        to,
        value: U256::ZERO,
        needs,
        enforced: Enforced {
            limit_tick: Some(limit_tick),
            max_in: Some(max_in),
            min_out: None,
            deadline: None,
        },
        estimated,
    })
}

/// A limit plan's operation, maxIn and estimate.
fn limit_op(view: &Overlay<'_>, market: MarketId, plan: LimitPlan) -> (MarketOp, U256, Estimated) {
    match plan {
        LimitPlan::Place {
            k, params, escrow, ..
        } => {
            let current = view
                .state()
                .book()
                .market(market)
                .map(|m| m.current_version)
                .unwrap_or_default();
            let estimated = Estimated {
                take: None,
                expected: Some((current, params.pos)),
            };
            (MarketOp::Place { k, p: params }, escrow, estimated)
        }
        LimitPlan::TakeThenRest(plan) => {
            let crate::engine::limit::RestPlan {
                k,
                params,
                list,
                outcome,
                max_in,
                ..
            } = *plan;
            (
                MarketOp::TakeThenRest { k, list, p: params },
                max_in,
                Estimated {
                    take: Some(outcome),
                    expected: None,
                },
            )
        }
    }
}

/// A maker operation as the book's entry, or the clone's.
fn maker_call(
    intent: &Intent,
    ctx: &BuildContext,
    op: MarketOp,
    settlement: Option<Settlement>,
) -> (Call, Address) {
    match intent.via {
        Some(clone) => (Call::Broker(BrokerCall::Op { op, settlement }), clone),
        None => (Call::Book(BookCall::Op(op)), ctx.book),
    }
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

/// Amend (TRANSACTIONS 2: book `modify`, clone `amend`; maxIn the whole new escrow): a pool order of the current
/// version (an older version's is MarketFrozen), or a batch sub-order by a modify of its index.
pub(super) fn amend(
    view: &Overlay<'_>,
    intent: &Intent,
    bounds: &ConfirmedBounds,
    ctx: &BuildContext,
    change: (OrderRef, Tick, U256),
) -> Result<Build, BuildError> {
    let (order, new_tick, new_quantity) = change;
    let market = view
        .state()
        .book()
        .market(intent.market)
        .ok_or(EngineError::UnknownMarket(intent.market))?;
    let (version, is_bid, op) =
        amend_op(view, intent, market.key, (order, new_tick, new_quantity))?;
    if version != market.current_version {
        return Err(BuildError::Engine(EngineError::MarketFrozen));
    }
    let stored = Stored::of(new_quantity)
        .map_err(EngineError::from)?
        .amount()
        .map_err(EngineError::from)?;
    let escrow = if is_bid {
        quote_up(stored, new_tick).map_err(EngineError::from)?
    } else {
        stored
    };
    if bounds.max_in.is_some_and(|m| escrow > m) {
        return Err(unenforceable("maxIn"));
    }
    let (base, quote_token) = tokens(view, intent.market)?;
    let settlement = matches!(op, MarketOp::Batch { .. })
        .then_some(Settlement::Internal)
        .filter(|_| intent.via.is_some());
    let (main, to) = maker_call(intent, ctx, op, settlement);
    let needs: Vec<Need> = (intent.funding != Funding::BookOnly)
        .then_some(Need {
            token: if is_bid { quote_token } else { base },
            spender: to,
            amount: escrow,
        })
        .into_iter()
        .collect();
    Ok(Build {
        main,
        to,
        value: U256::ZERO,
        needs,
        enforced: Enforced {
            limit_tick: Some(new_tick),
            max_in: Some(escrow),
            min_out: None,
            deadline: None,
        },
        estimated: Estimated::default(),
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
            let kind = crate::protocol::batch_word::BatchKind::Modify;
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
    }
}

/// Cancel or claim (TRANSACTIONS 2: no flag into the book account, WALLET to the wallet; a clone's Settlement).
pub(super) fn settle(
    view: &Overlay<'_>,
    intent: &Intent,
    ctx: &BuildContext,
    order: OrderRef,
    claim: bool,
) -> Result<Build, BuildError> {
    let market = view
        .state()
        .book()
        .market(intent.market)
        .ok_or(EngineError::UnknownMarket(intent.market))?;
    let release = intent.release.unwrap_or(Release::Book);
    let flags = match (intent.via, release) {
        (None, Release::Wallet) => 0x02,
        (None, Release::Book) | (Some(_), _) => 0,
    };
    let settlement = intent.via.map(|_| match release {
        Release::Book => Settlement::Internal,
        Release::Wallet => Settlement::OwnerWallet,
    });
    let op = match order {
        OrderRef::Pool { version, pos } => {
            view.pool((intent.market, version, pos))
                .filter(|o| o.maker == maker_of(intent))
                .ok_or(BuildError::NothingToDo)?;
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
            view.sub((intent.market, version, maker_of(intent), slot), index)
                .ok_or(BuildError::NothingToDo)?;
            let kind = if claim {
                crate::protocol::batch_word::BatchKind::Claim
            } else {
                crate::protocol::batch_word::BatchKind::Cancel
            };
            let mask = if claim {
                0
            } else {
                1u8.checked_shl(u32::from(index)).unwrap_or(0)
            };
            let p = BatchParams {
                kind,
                slot,
                flags,
                mask,
                ticks: [Tick(0); 4],
                sides: [false; 4],
                tag: version_tag(view, intent.market, version)?,
            };
            MarketOp::Batch {
                k: market.key,
                p,
                amounts: [U256::ZERO; 4],
            }
        }
    };
    let settlement = match op {
        MarketOp::Place { .. }
        | MarketOp::Modify { .. }
        | MarketOp::Take { .. }
        | MarketOp::TakeThenRest { .. } => None,
        MarketOp::Cancel { .. } | MarketOp::Claim { .. } | MarketOp::Batch { .. } => settlement,
    };
    let (main, to) = maker_call(intent, ctx, op, settlement);
    Ok(Build {
        main,
        to,
        value: U256::ZERO,
        needs: Vec::new(),
        enforced: Enforced::default(),
        estimated: Estimated::default(),
    })
}

/// A ladder (TRANSACTIONS 2: `manageBatchSubs`, maxIn the sum of the new escrows): one call, or refused when it needs
/// two (a slot of an older version) or none.
pub(super) fn ladder(
    view: &Overlay<'_>,
    intent: &Intent,
    ctx: &BuildContext,
    req: LadderRequest,
) -> Result<Build, BuildError> {
    let plan = ladder_plan(view, &req)?;
    let [call] = plan.calls.as_slice() else {
        return Err(if plan.calls.is_empty() {
            BuildError::NothingToDo
        } else {
            BuildError::TwoTransactions
        });
    };
    let market = view
        .state()
        .book()
        .market(intent.market)
        .ok_or(EngineError::UnknownMarket(intent.market))?;
    let op = MarketOp::Batch {
        k: market.key,
        p: call.params,
        amounts: call.amounts,
    };
    let settlement = intent
        .via
        .map(|_| match intent.release.unwrap_or(Release::Book) {
            Release::Book => Settlement::Internal,
            Release::Wallet => Settlement::OwnerWallet,
        });
    let (main, to) = maker_call(intent, ctx, op, settlement);
    let (base, quote_token) = tokens(view, intent.market)?;
    // A ladder of both sides escrows two tokens: a need for each, one approval group a token (BACKEND_API 3.6).
    let mut needs = Vec::new();
    if intent.funding != Funding::BookOnly {
        for (token, amount) in [(base, plan.escrow_base), (quote_token, plan.escrow_quote)] {
            if !amount.is_zero() {
                needs.push(Need {
                    token,
                    spender: to,
                    amount,
                });
            }
        }
    }
    Ok(Build {
        main,
        to,
        value: U256::ZERO,
        needs,
        enforced: Enforced::default(),
        estimated: Estimated::default(),
    })
}
