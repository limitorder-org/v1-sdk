//! Maker ladders (OLO_INDEXING 6, "Maker prices", "Maker sizes", "Batch slots"; 3, `manageBatchSubs`): a maker price
//! snapped to the spacing (bids down, asks up) and clamped to the maker ticks, and a limit price's maker tick the same
//! way, a buy's at or below the price and a sell's at or above it, and none where the clamp would cross it (BACKEND_API
//! 1.2, 3.4); a size stored as `toUnits` of it, worth minQuote at its tick, escrowed whole (an ask's stored base, a
//! bid's `quoteUp(stored, t)`); and the call that turns a slot into its next content: a post when nothing is live in
//! the current version, a cancel there and a post here when the slot rests in an older version, else a replace (a live
//! sub-order on a new side, most levels new, or levels dropped together with changes, which a modify cannot do), a
//! modify of the changed levels, a cancel of the dropped ones, or nothing. "Most levels new" is read as more than half
//! of the levels the slot will hold, the levels compared index by index (the reference implementation's convention),
//! each on its own side (OLO_INDEXING 3, mixed sides).

use alloy_primitives::{Address, U256};

use num_bigint::{BigInt, BigUint};

use crate::derived::prices::tick_price;
use crate::derived::rational::Rational;
use crate::engine::error::EngineError;
use crate::engine::overlay::{Overlay, slot_key};
use crate::protocol::amount::pow10;
use crate::protocol::batch_word::BatchKind;
use crate::protocol::grid::{
    MAX_TICK, MIN_MAKER_TICK, Stored, meets_min_quote, quote_up, snap, tick_at_or_above,
    tick_at_or_below,
};
use crate::protocol::ids::{MarketId, Slot, Tick, VersionNo};
use crate::protocol::intent::LadderOrder;
use crate::protocol::params::{BatchParams, Tag};
use crate::state::VersionKey;

/// A maker tick for a price at `tick` (OLO_INDEXING 6): snapped to `spacing`, a bid down and an ask up, then clamped
/// to `3,600,000 ..= 66,599,999 − 66,599,999 % spacing`.
pub fn maker_tick(tick: Tick, spacing: u32, is_bid: bool) -> Tick {
    let top = Tick(
        MAX_TICK
            .0
            .saturating_sub(MAX_TICK.0.checked_rem(spacing).unwrap_or(0)),
    );
    snap(tick, spacing, !is_bid).max(MIN_MAKER_TICK).min(top)
}

/// The maker tick of a limit price, not better for the user (BACKEND_API 1.2: a buy's limit rounds down to a maker
/// tick, a sell's up; 3.4, a quote's suggested `limitTick`): a bid's the highest tick at or below `per_wei` (quote wei
/// per base wei), an ask's the lowest at or above it, then `maker_tick`'s snap and clamp (OLO_INDEXING 6). A clamp
/// that would cross the price to the user's worse side names none: a bid below the lowest maker price, an ask above
/// the highest. One that moves the limit to the user's better side stays: a bid above the highest maker price gets the
/// highest maker tick, an ask below the lowest the lowest. `None` too for a price that is not positive.
pub fn limit_tick(per_wei: &Rational, spacing: u32, is_bid: bool) -> Option<Tick> {
    if per_wei.is_negative() || per_wei.is_zero() {
        return None;
    }
    let (mantissa, exp10) = figures(per_wei, !is_bid)?;
    let tick = if is_bid {
        tick_at_or_below(mantissa, exp10)
    } else {
        tick_at_or_above(mantissa, exp10)
    }?;
    let tick = maker_tick(tick, spacing, is_bid);
    let p = tick_price(tick).ok()?;
    let users_side = if is_bid { p <= *per_wei } else { p >= *per_wei };
    users_side.then_some(tick)
}

/// A positive price as `m × 10^e`, `m` of 7 or 8 digits: `x × 10^k` rounded down (or up when `up`), `k = digits(den)
/// − digits(num) + 7`, `e = −k`. The grid's normalization to six figures then rounds the same way again, and a floor
/// of a floor (a ceiling of a ceiling) is the floor (the ceiling) of the whole, so the tick found is `x`'s own.
fn figures(per_wei: &Rational, up: bool) -> Option<(U256, i32)> {
    let digits = |n: &BigUint| i64::try_from(n.to_string().len()).ok();
    let num = per_wei.numer().magnitude();
    let k = digits(per_wei.denom())?
        .checked_sub(digits(num)?)?
        .checked_add(7)?;
    let shift = Rational::integer(BigInt::from(
        BigUint::from(10u8).pow(u32::try_from(k.unsigned_abs()).ok()?),
    ));
    let scaled = if k >= 0 {
        per_wei.mul(&shift)
    } else {
        per_wei.div(&shift)
    }
    .ok()?;
    let rounded = if up { scaled.ceil() } else { scaled.floor() }.ok()?;
    let mantissa = Rational::integer(rounded).floor_amount().ok()?;
    Some((mantissa, i32::try_from(k.checked_neg()?).ok()?))
}

/// One `manageBatchSubs` call of a plan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlotCall {
    /// The version it acts in (a post: the current one).
    pub version: VersionKey,
    /// The params, the tag included where the kind carries one.
    pub params: BatchParams,
    /// The four amounts.
    pub amounts: [U256; 4],
}

/// The calls that turn a slot into its next content, and the escrow they take whole (TRANSACTIONS 2, ladder: the sum
/// of the new escrows, each whole as for amend).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SlotPlan {
    /// The calls, in order: none when the slot already rests so.
    pub calls: Vec<SlotCall>,
    /// The base the asks rested escrow.
    pub escrow_base: U256,
    /// The quote the bids rested escrow.
    pub escrow_quote: U256,
}

/// A ladder request: a maker's slot of a market and its next content by index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LadderRequest {
    /// The market.
    pub market: MarketId,
    /// The maker (the wallet or the clone).
    pub maker: Address,
    /// The slot.
    pub slot: Slot,
    /// The next orders by index.
    pub orders: [Option<LadderOrder>; 4],
    /// The settle flags (WALLET 0x02, AUTO 0x04, CALLBACK 0x08).
    pub flags: u8,
}

fn tag_of(view: &Overlay<'_>, key: VersionKey) -> Result<Tag, EngineError> {
    let v = view
        .state()
        .book()
        .version(key)
        .ok_or(EngineError::UnknownVersion(key.0, key.1))?;
    Ok(Tag {
        maker_bps: v.maker_bps,
        fee_ppm: v.fee_ppm,
        version: v.version,
    })
}

/// A slot's sub-orders as the view holds them: tick, side, q and open units; `None` where none is live.
fn current(
    view: &Overlay<'_>,
    key: VersionKey,
    maker: Address,
    slot: Slot,
) -> [Option<crate::engine::overlay::SimOrder>; 4] {
    let mut subs = [None; 4];
    for (idx, sub) in (0u8..).zip(subs.iter_mut()) {
        *sub = view.sub(slot_key(key, maker, slot), idx);
    }
    subs
}

/// The batch params of a kind naming `orders` (ticks, sides) with `mask`.
fn params(
    kind: BatchKind,
    slot: Slot,
    flags: u8,
    mask: u8,
    orders: &[Option<LadderOrder>; 4],
    tag: Tag,
) -> BatchParams {
    let mut ticks = [Tick(0); 4];
    let mut sides = [false; 4];
    for ((t, s), o) in ticks.iter_mut().zip(sides.iter_mut()).zip(orders) {
        if let Some(o) = o {
            *t = o.tick;
            *s = o.is_bid;
        }
    }
    let tag = if kind == BatchKind::Post {
        Tag::default()
    } else {
        tag
    };
    BatchParams {
        kind,
        slot,
        flags,
        mask,
        ticks,
        sides,
        tag,
    }
}

fn amounts_of(orders: &[Option<LadderOrder>; 4]) -> [U256; 4] {
    orders.map(|o| o.map_or(U256::ZERO, |o| o.amount))
}

fn mask_of(orders: &[Option<LadderOrder>; 4]) -> u8 {
    orders.iter().zip(0u8..).fold(0, |m, (o, i)| {
        if o.is_some() {
            m | 1u8.checked_shl(u32::from(i)).unwrap_or(0)
        } else {
            m
        }
    })
}

/// The escrow of rested orders, each whole: (base of the asks, quote of the bids). Refused below minQuote or off
/// the maker grid's floor.
fn escrows(
    orders: &[Option<LadderOrder>; 4],
    min_quote: U256,
) -> Result<(U256, U256), EngineError> {
    let (mut base, mut quote) = (U256::ZERO, U256::ZERO);
    for o in orders.iter().flatten() {
        let stored = Stored::of(o.amount)?.amount()?;
        if !meets_min_quote(stored, o.tick, min_quote)? {
            return Err(EngineError::BelowMinQuote);
        }
        let overflow = || {
            EngineError::Arithmetic(crate::protocol::error::ArithmeticError {
                op: "ladder escrow",
            })
        };
        if o.is_bid {
            quote = quote
                .checked_add(quote_up(stored, o.tick)?)
                .ok_or_else(overflow)?;
        } else {
            base = base.checked_add(stored).ok_or_else(overflow)?;
        }
    }
    Ok((base, quote))
}

/// A cancel of the slot in each older version where it holds live sub-orders (OLO_INDEXING 6: there it can only be
/// cancelled or claimed, with that version's tag).
fn older_cancels(
    view: &Overlay<'_>,
    req: &LadderRequest,
    current_version: VersionNo,
) -> Result<Vec<SlotCall>, EngineError> {
    let mut calls = Vec::new();
    for v in crate::engine::overlay::versions(view.state(), req.market) {
        let key = (req.market, v);
        let live = live_mask(&current(view, key, req.maker, req.slot));
        if v == current_version || live == 0 {
            continue;
        }
        calls.push(SlotCall {
            version: key,
            params: params(
                BatchKind::Cancel,
                req.slot,
                req.flags,
                live,
                &[None; 4],
                tag_of(view, key)?,
            ),
            amounts: [U256::ZERO; 4],
        });
    }
    Ok(calls)
}

/// The plan for a slot (OLO_INDEXING 6, "Batch slots").
pub fn plan(view: &Overlay<'_>, req: &LadderRequest) -> Result<SlotPlan, EngineError> {
    let market = view
        .state()
        .book()
        .market(req.market)
        .ok_or(EngineError::UnknownMarket(req.market))?;
    let here = (req.market, market.current_version);
    let mut calls = older_cancels(view, req, market.current_version)?;
    let tag = tag_of(view, here)?;
    let now = current(view, here, req.maker, req.slot);
    let next = &req.orders;
    let call = |kind: BatchKind, mask: u8, orders: &[Option<LadderOrder>; 4]| SlotCall {
        version: here,
        params: params(kind, req.slot, req.flags, mask, orders, tag),
        amounts: amounts_of(orders),
    };
    let named = mask_of(next);
    let (escrow_base, escrow_quote) = escrows(next, market.min_quote)?;
    if named == 0 {
        let open = open_mask(&now);
        if open != 0 {
            calls.push(call(BatchKind::Cancel, open, &[None; 4]));
        }
        return Ok(SlotPlan {
            calls,
            escrow_base: U256::ZERO,
            escrow_quote: U256::ZERO,
        });
    }
    if live_mask(&now) == 0 {
        calls.push(call(BatchKind::Post, 0, next));
        return Ok(SlotPlan {
            calls,
            escrow_base,
            escrow_quote,
        });
    }
    let diff = Diff::of(&now, next)?;
    let levels = u32::from(named).count_ones();
    // At most four levels: the product is at most 8.
    let most_new = diff.changed.count_ones().saturating_mul(2) > levels;
    if diff.flipped || most_new || (diff.changed != 0 && diff.drops != 0) {
        calls.push(call(BatchKind::Replace, 0, next));
        return Ok(SlotPlan {
            calls,
            escrow_base,
            escrow_quote,
        });
    }
    if diff.drops != 0 {
        calls.push(call(BatchKind::Cancel, diff.drops, &[None; 4]));
        return Ok(SlotPlan {
            calls,
            escrow_base: U256::ZERO,
            escrow_quote: U256::ZERO,
        });
    }
    if diff.changed == 0 {
        return Ok(SlotPlan {
            calls,
            escrow_base: U256::ZERO,
            escrow_quote: U256::ZERO,
        });
    }
    let mut changed = [None; 4];
    for (i, slot) in changed.iter_mut().enumerate() {
        if diff.changed >> i & 1 == 1 {
            *slot = next.get(i).copied().flatten();
        }
    }
    let (escrow_base, escrow_quote) = escrows(&changed, market.min_quote)?;
    calls.push(call(BatchKind::Modify, diff.changed, &changed));
    Ok(SlotPlan {
        calls,
        escrow_base,
        escrow_quote,
    })
}

fn live_mask(subs: &[Option<crate::engine::overlay::SimOrder>; 4]) -> u8 {
    subs.iter().zip(0u8..).fold(0, |m, (s, i)| {
        if s.is_some() {
            m | 1u8.checked_shl(u32::from(i)).unwrap_or(0)
        } else {
            m
        }
    })
}

fn open_mask(subs: &[Option<crate::engine::overlay::SimOrder>; 4]) -> u8 {
    subs.iter().zip(0u8..).fold(0, |m, (s, i)| {
        if s.is_some_and(|s| s.open > 0) {
            m | 1u8.checked_shl(u32::from(i)).unwrap_or(0)
        } else {
            m
        }
    })
}

/// The per-index comparison of a slot with its next content.
struct Diff {
    changed: u8,
    drops: u8,
    flipped: bool,
}

impl Diff {
    fn of(
        now: &[Option<crate::engine::overlay::SimOrder>; 4],
        next: &[Option<LadderOrder>; 4],
    ) -> Result<Self, EngineError> {
        let mut diff = Diff {
            changed: 0,
            drops: 0,
            flipped: false,
        };
        for (i, (sub, want)) in now.iter().zip(next).enumerate() {
            let bit = 1u8.checked_shl(u32::try_from(i).unwrap_or(0)).unwrap_or(0);
            match (sub, want) {
                (Some(s), None) if s.open > 0 => diff.drops |= bit,
                (Some(_) | None, None) => {}
                (Some(s), Some(n)) => {
                    let open = U256::from(s.open)
                        .checked_mul(pow10(u32::from(s.q))?)
                        .ok_or(EngineError::Arithmetic(
                            crate::protocol::error::ArithmeticError { op: "open" },
                        ))?;
                    let same = s.tick == n.tick
                        && s.is_bid == n.is_bid
                        && open == Stored::of(n.amount)?.amount()?;
                    if s.is_bid != n.is_bid {
                        diff.flipped = true;
                    }
                    if !same {
                        diff.changed |= bit;
                    }
                }
                (None, Some(_)) => diff.changed |= bit,
            }
        }
        Ok(diff)
    }
}

#[cfg(test)]
mod tests;
