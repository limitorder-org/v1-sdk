//! Checks 3 to 7 of TRANSACTIONS 5 on the main call, row by row of TRANSACTIONS 2's table (BACKEND_API 3.1): the entry
//! the intent's row allows with the target's names (the clone's `Settlement` included, `Intent::clone_settlement`),
//! every parameter decoded and held to the intent (the market word with the confirmed version's tag, the side, amounts,
//! ticks, mode bits, FOK and maxLeft, settle flags of the funding), the recipient and the unwrap bit; then check 6, the
//! bounds recomputed from the calldata by `enforce` (what the chain holds of the call, against every bound the user
//! confirmed as the request reads it), and what the main pulls from the wallet, for the approvals (check 8). A ladder's
//! modify is signed only for an intent that names its mask, the mask the calldata's, every index in it the intent's; a
//! partial cancel only of the resting sub-orders the intent drops; no replace. A batch claim only of the intent's slot,
//! an intent that names a sub-order's index for one refused (TRANSACTIONS 3, "A batch claim names its slot"). A router
//! swap with a hard minOut on an output token the SDK's own list flags as taking a fee on transfer is not signed
//! (TRANSACTIONS 2, "Output tokens that take a fee on transfer"; 5, check 6).
//! A deposit and a withdrawal are checked by `account`.

use alloy_primitives::{Address, U256};

use super::{Facts, Refusal, UnsignedTx};
use crate::protocol::batch_word::BatchKind;
use crate::protocol::calls::{BookCall, BrokerCall, Call, RouterCall, Swap};
use crate::protocol::config_word::ConfigWord;
use crate::protocol::enforce::{self, Mismatch, Spend, Underived};
use crate::protocol::ids::{Slot, Tick, VersionNo};
use crate::protocol::intent::{
    Action, Amount, ConfirmedBounds, Exact, Fixed, Funding, Illegal, Intent, LadderOrder, OrderRef,
    Release, Row, Side,
};
use crate::protocol::market_op::MarketOp;
use crate::protocol::params::{BatchParams, Tag, TakeParams, mode};

/// What the main call is allowed to carry as value, and what it pulls from the wallet, per token address.
pub(crate) struct Checked {
    pub(crate) value: U256,
    pub(crate) pays: Vec<(Address, U256)>,
}

fn param(field: &'static str) -> Refusal {
    Refusal::Param {
        field,
        nested: None,
    }
}

fn unconfirmed(bound: &'static str) -> Refusal {
    Refusal::Unconfirmed { bound }
}

fn expect(ok: bool, field: &'static str) -> Result<(), Refusal> {
    if ok { Ok(()) } else { Err(param(field)) }
}

/// The settle flags of a maker entry: wallet → WALLET, book_only → none, book_then_wallet → AUTO (TRANSACTIONS 2; a
/// clone's AUTO at most).
fn maker_flags(intent: &Intent) -> u8 {
    match intent.funding {
        Funding::Wallet => 0x02,
        Funding::BookOnly => 0,
        Funding::BookThenWallet => 0x04,
    }
}

/// The settle bits of a take's mode: wallet → WALLET 0x01, book_only → none, book_then_wallet → AUTO.
fn take_settle(intent: &Intent) -> u8 {
    match intent.funding {
        Funding::Wallet => mode::WALLET,
        Funding::BookOnly => 0,
        Funding::BookThenWallet => mode::AUTO,
    }
}

/// The market word: the market's K exactly (TRANSACTIONS 5: K must equal `configOf`'s).
fn k_of(k: U256, facts: &Facts) -> Result<(), Refusal> {
    expect(k == facts.market.k, "market word")
}

/// The tag of `version`: its version field, and the whole tag: the current one (`configOf`), or an older version's the
/// SDK proved by its storage (`Facts::older`); an older tag nothing proved is refused (TRANSACTIONS 5), since its fee
/// would feed the bounds and the need.
fn tag_of(tag: Tag, version: VersionNo, facts: &Facts) -> Result<(), Refusal> {
    expect(tag.version == version, "version")?;
    if version == facts.market.current.version {
        return expect(tag == facts.market.current, "tag");
    }
    match facts.older {
        Some(proved) if proved.version == version => expect(tag == proved, "tag"),
        Some(_) | None => Err(Refusal::Unverifiable("an older version's tag")),
    }
}

/// The main call against the intent: its entry and parameters (checks 3 to 5, 7), then its bounds (check 6) and what it
/// pulls from the wallet (check 8).
pub(crate) fn main(
    intent: &Intent,
    bounds: &ConfirmedBounds,
    facts: &Facts,
    tx: &UnsignedTx,
    call: &Call,
) -> Result<Checked, Refusal> {
    let row = intent.row()?;
    let value = match (row, intent.action) {
        (Row::RouterSwap { exact, fok }, Action::Order { side, amount, .. }) => {
            swap(intent, bounds, facts, call, (exact, fok, side, amount))?
        }
        (Row::BookTake { fok, .. }, Action::Order { side, amount, .. }) => {
            let op = op_of(intent, tx, call)?;
            book_take(intent, bounds, facts, op, (fok, side, amount))?;
            U256::ZERO
        }
        (Row::LimitGtc | Row::LimitMaker, Action::Order { side, amount, .. }) => {
            let op = op_of(intent, tx, call)?;
            limit(
                intent,
                bounds,
                facts,
                op,
                row == Row::LimitMaker,
                (side, amount),
            )?;
            U256::ZERO
        }
        (
            Row::Amend,
            Action::Amend {
                order,
                new_tick,
                new_quantity,
            },
        ) => {
            amend(intent, facts, tx, call, (order, new_tick, new_quantity))?;
            U256::ZERO
        }
        (Row::Settle, Action::Cancel { order }) => {
            settle(intent, facts, tx, call, order, false)?;
            U256::ZERO
        }
        (Row::Settle, Action::Claim { order }) => {
            settle(intent, facts, tx, call, order, true)?;
            U256::ZERO
        }
        (Row::Ladder, Action::Ladder { slot, orders, mask }) => {
            ladder(intent, facts, tx, call, (slot, orders, mask))?;
            U256::ZERO
        }
        (Row::Deposit, Action::Deposit { token, amount }) => {
            super::account::deposit(intent, call, (token, amount))?;
            U256::ZERO
        }
        (Row::Withdraw, Action::Withdraw { token, amount }) => {
            super::account::withdraw(intent, call, (token, amount))?;
            U256::ZERO
        }
        _ => return Err(Refusal::Illegal(Illegal { parameter: "type" })),
    };
    let held = enforce::enforced(call, facts.order_side).map_err(|e| match e {
        Underived::Arithmetic(_) => Refusal::Bound {
            which: "arithmetic",
        },
        Underived::Form(form) => Refusal::Entry(form),
        Underived::Side => Refusal::Unverifiable("the order's side"),
    })?;
    enforce::compare(&enforce::reads(intent)?, bounds, &held).map_err(|m| match m {
        // The first the request lacks, in TRANSACTIONS 1's order.
        Mismatch::Missing(missing) => unconfirmed(missing.first().copied().unwrap_or("bounds")),
        Mismatch::Unenforceable(which) | Mismatch::Exceeded(which) => Refusal::Bound { which },
    })?;
    Ok(Checked {
        value,
        pays: pays(intent, facts, held.spend),
    })
}

/// What the main pulls from the wallet, per token address (check 8): what it can spend, when it pulls at all.
fn pays(intent: &Intent, facts: &Facts, spend: Spend) -> Vec<(Address, U256)> {
    if !enforce::pulls(intent) {
        return Vec::new();
    }
    let each = match spend {
        Spend::Market { base, quote } => vec![
            (facts.market.base_address, base),
            (facts.market.quote_address, quote),
        ],
        Spend::Token { token, amount } => vec![(token, amount)],
    };
    each.into_iter().filter(|(_, a)| !a.is_zero()).collect()
}

/// The book operation of a main call to the book (`via` none) or to the clone, the clone's entry with the
/// `Settlement` the intent and the operation call for.
fn op_of<'c>(intent: &Intent, tx: &UnsignedTx, call: &'c Call) -> Result<&'c MarketOp, Refusal> {
    match (call, intent.via) {
        (Call::Book(BookCall::Op(op)), None) => Ok(op),
        (Call::Broker(BrokerCall::Op { op, settlement }), Some(via)) if tx.to == via => {
            expect(*settlement == intent.clone_settlement(op)?, "settlement")?;
            Ok(op)
        }
        (Call::Book(_) | Call::Broker(_), _) => {
            Err(Refusal::Entry("an entry the intent does not allow"))
        }
        (Call::Router(_) | Call::Approve { .. }, _) => {
            Err(Refusal::Entry("not a book or clone entry"))
        }
    }
}

type TakeShape = (Exact, bool, Side, Amount);

/// Router `swap` (TRANSACTIONS 2's first row; 5, checks 3-7): its value, a native swap's amountIn.
fn swap(
    intent: &Intent,
    bounds: &ConfirmedBounds,
    facts: &Facts,
    call: &Call,
    shape: TakeShape,
) -> Result<U256, Refusal> {
    let (_, fok, side, amount) = shape;
    let s: &Swap = match call {
        Call::Router(RouterCall::Swap(s)) => s,
        Call::Router(RouterCall::SwapWithPermit(..) | RouterCall::SwapRouteWithPermit { .. }) => {
            return Err(Refusal::PermitEntry);
        }
        Call::Router(RouterCall::SwapRoute { .. }) => return Err(Refusal::Entry("swapRoute")),
        Call::Book(_) | Call::Broker(_) | Call::Approve { .. } => {
            return Err(Refusal::Entry("not a router swap"));
        }
    };
    let fixed = Fixed::of(side, amount);
    let buy = side == Side::Buy;
    let c = ConfigWord::decode(s.c);
    let version = bounds.version.ok_or(unconfirmed("version"))?;
    k_of(c.key(), facts)?;
    tag_of(Tag::of_config(s.c), version, facts)?;
    take_word(&s.take, fixed, fok, 0)?;
    expect(s.take.router == 0 && s.take.tag.is_none(), "take word")?;
    // BACKEND_API 3.5: on the router, an exact output's amountOut at least its target, a quote buy's amountIn at most
    // its quote.
    let (amount_in, amount_out) = (s.amounts.amount_in, s.amounts.amount_out);
    let target_out = match fixed {
        Fixed::BaseOut(x) | Fixed::QuoteOut(x) => x,
        Fixed::BaseIn(_) | Fixed::QuoteIn(_) => U256::ZERO,
    };
    let quote_in_ok = !matches!(fixed, Fixed::QuoteIn(q) if amount_in > q);
    if amount_out < target_out || !quote_in_ok {
        return Err(Refusal::Bound { which: "amounts" });
    }
    dest(intent, facts, s)?;
    // TRANSACTIONS 2: a hard minOut on an output token the SDK's own list flags is enforced only nominally.
    let output = if buy {
        facts.market.base
    } else {
        facts.market.quote
    };
    if bounds
        .min_out
        .is_some_and(|m| enforce::fee_on_transfer_refuses(output, m, &facts.fee_on_transfer))
    {
        return Err(Refusal::Bound { which: "minOut" });
    }
    let native_in = intent.native_in;
    let input = if buy {
        facts.market.quote
    } else {
        facts.market.base
    };
    if native_in && Some(input) != facts.weth {
        return Err(Refusal::Unverifiable("native input"));
    }
    Ok(if native_in { amount_in } else { U256::ZERO })
}

/// Check 7 and the deadline's own check: the recipient the user (or 0), the unwrap bit as asked (on WETH out), a
/// deadline in the future; check 6 holds it to the user's.
fn dest(intent: &Intent, facts: &Facts, s: &Swap) -> Result<(), Refusal> {
    if s.dest.recipient != Address::ZERO && s.dest.recipient != intent.from {
        return Err(Refusal::Recipient);
    }
    let output = if s.take.buy_base {
        facts.market.base
    } else {
        facts.market.quote
    };
    if s.dest.unwrap != intent.unwrap_out || (s.dest.unwrap && Some(output) != facts.weth) {
        return Err(Refusal::Unwrap);
    }
    if s.dest.deadline <= facts.now {
        return Err(Refusal::Bound { which: "deadline" });
    }
    Ok(())
}

/// A take word's side, mode (QUOTE iff the amount is quote, FOK iff fill or kill, the settle bits `settle`), its
/// amount above 0 (BACKEND_API 3.2: the router reads 0 as all of amountIn) and, without FOK, no maxLeft.
fn take_word(p: &TakeParams, fixed: Fixed, fok: bool, settle: u8) -> Result<(), Refusal> {
    let buy = matches!(fixed, Fixed::BaseOut(_) | Fixed::QuoteIn(_));
    let quote = matches!(fixed, Fixed::QuoteIn(_) | Fixed::QuoteOut(_));
    expect(p.buy_base == buy, "side")?;
    let want = settle | if quote { mode::QUOTE } else { 0 } | if fok { mode::FOK } else { 0 };
    expect(p.mode == want, "mode")?;
    if p.amount.is_zero() {
        return Err(Refusal::Bound { which: "A > 0" });
    }
    expect(fok || p.max_left.is_zero(), "maxLeft")
}

/// The book's `take` or the clone's (TRANSACTIONS 2's book take rows).
fn book_take(
    intent: &Intent,
    bounds: &ConfirmedBounds,
    facts: &Facts,
    op: &MarketOp,
    shape: (bool, Side, Amount),
) -> Result<(), Refusal> {
    let (fok, side, amount) = shape;
    let MarketOp::Take { k, p, .. } = op else {
        return Err(Refusal::Entry("not a take"));
    };
    k_of(*k, facts)?;
    tag_of(p.tag, bounds.version.ok_or(unconfirmed("version"))?, facts)?;
    take_word(p, Fixed::of(side, amount), fok, take_settle(intent))?;
    expect(p.router == 0, "take word")
}

/// LIMIT GTC (place, or takeThenRest when it crosses) and LIMIT_MAKER (place): the side, the whole quantity, a rest at
/// limitTick, the flags of the funding.
fn limit(
    intent: &Intent,
    bounds: &ConfirmedBounds,
    facts: &Facts,
    op: &MarketOp,
    maker_only: bool,
    order: (Side, Amount),
) -> Result<(), Refusal> {
    let (side, amount) = order;
    let Amount::Quantity(quantity) = amount else {
        return Err(Refusal::Illegal(Illegal {
            parameter: "quoteOrderQty",
        }));
    };
    let limit_tick = bounds.limit_tick.ok_or(unconfirmed("limitTick"))?;
    let is_bid = side == Side::Buy;
    let rest_at = |tick: Tick| {
        if tick == limit_tick {
            Ok(())
        } else {
            Err(Refusal::Bound {
                which: "rest at limitTick",
            })
        }
    };
    match op {
        MarketOp::Place { k, p } => {
            k_of(*k, facts)?;
            expect(p.is_bid == is_bid, "side")?;
            expect(p.amount == quantity, "amount")?;
            rest_at(p.tick)?;
            expect(p.flags & 0x0f == maker_flags(intent), "flags")
        }
        MarketOp::TakeThenRest { k, p, .. } if !maker_only => {
            k_of(*k, facts)?;
            tag_of(p.tag, bounds.version.ok_or(unconfirmed("version"))?, facts)?;
            expect(p.buy_base == is_bid, "side")?;
            expect(p.amount == quantity, "amount")?;
            rest_at(p.limit_tick)?;
            expect(p.mode & !0x70 == take_settle(intent), "mode")
        }
        MarketOp::TakeThenRest { .. }
        | MarketOp::Take { .. }
        | MarketOp::Modify { .. }
        | MarketOp::Cancel { .. }
        | MarketOp::Claim { .. }
        | MarketOp::Batch { .. } => Err(Refusal::Entry("not a place or takeThenRest")),
    }
}

/// Amend (book `modify`, clone `amend`; a batch sub-order's manageBatchSubs modify of its index): the order's position
/// or index, the new tick and amount, its version current, the flags of the funding. The side is the order's, read on
/// chain (`Facts::order_side`), which its whole new escrow is held to (check 6).
fn amend(
    intent: &Intent,
    facts: &Facts,
    tx: &UnsignedTx,
    call: &Call,
    change: (OrderRef, Tick, U256),
) -> Result<(), Refusal> {
    let (order, new_tick, new_quantity) = change;
    let is_bid = facts
        .order_side
        .ok_or(Refusal::Unverifiable("the order's side"))?;
    let current = facts.market.current;
    match order {
        OrderRef::Pool { version, pos } => {
            let MarketOp::Modify { k, p } = op_of(intent, tx, call)? else {
                return Err(Refusal::Entry("not a modify"));
            };
            k_of(*k, facts)?;
            expect(version == current.version && p.tag == current, "version")?;
            expect(
                p.pos == pos && p.new_tick == new_tick && p.new_amount == new_quantity,
                "order",
            )?;
            expect(p.flags == maker_flags(intent), "flags")
        }
        OrderRef::Batch {
            version,
            slot,
            index,
        } => {
            let MarketOp::Batch { k, p, amounts } = op_of(intent, tx, call)? else {
                return Err(Refusal::Entry("not a manageBatchSubs"));
            };
            k_of(*k, facts)?;
            expect(version == current.version && p.tag == current, "version")?;
            let one = [(
                index,
                LadderOrder {
                    tick: new_tick,
                    is_bid,
                    amount: new_quantity,
                },
            )];
            expect(
                p.kind == BatchKind::Modify && p.slot == slot && p.flags == maker_flags(intent),
                "batch",
            )?;
            named_exactly(
                p,
                amounts,
                &one,
                1u8.checked_shl(u32::from(index)).unwrap_or(0),
            )
        }
        // A slot is a claim's (TRANSACTIONS 3, "A batch claim names its slot").
        OrderRef::Slot { .. } => Err(Refusal::Illegal(Illegal { parameter: "kind" })),
    }
}

/// Whether a batch params word and its amounts name exactly `orders` (index, order) under `mask`: each named index its
/// order's tick, side and amount; every other index nothing.
fn named_exactly(
    p: &BatchParams,
    amounts: &[U256; 4],
    orders: &[(u8, LadderOrder)],
    mask: u8,
) -> Result<(), Refusal> {
    expect(p.mask == mask, "mask")?;
    for i in 0u8..4 {
        let at = usize::from(i);
        let (tick, side, amount) = (
            p.ticks.get(at).copied(),
            p.sides.get(at).copied(),
            amounts.get(at).copied(),
        );
        let want = orders.iter().find(|(j, _)| *j == i).map(|(_, o)| o);
        let ok = match want {
            Some(o) => tick == Some(o.tick) && side == Some(o.is_bid) && amount == Some(o.amount),
            None => tick == Some(Tick(0)) && side == Some(false) && amount == Some(U256::ZERO),
        };
        expect(ok, "batch orders")?;
    }
    Ok(())
}

/// Cancel or claim: the order's position (or a batch's index), its version's tag, the release as asked.
fn settle(
    intent: &Intent,
    facts: &Facts,
    tx: &UnsignedTx,
    call: &Call,
    order: OrderRef,
    claim: bool,
) -> Result<(), Refusal> {
    let flags = match (intent.via, intent.release.unwrap_or(Release::Book)) {
        (None, Release::Wallet) => 0x02,
        (None, Release::Book) | (Some(_), _) => 0,
    };
    let op = op_of(intent, tx, call)?;
    match (order, op) {
        (OrderRef::Pool { version, pos }, MarketOp::Cancel { k, p }) if !claim => {
            k_of(*k, facts)?;
            tag_of(p.tag, version, facts)?;
            expect(p.pos == pos && p.flags == flags, "order")
        }
        (OrderRef::Pool { version, pos }, MarketOp::Claim { k, p }) if claim => {
            k_of(*k, facts)?;
            tag_of(p.tag, version, facts)?;
            expect(p.pos == pos && p.flags == flags, "order")
        }
        // A batch claim pays the slot's every filled sub-order: it names the slot (TRANSACTIONS 3).
        (OrderRef::Batch { .. }, _) if claim => {
            Err(Refusal::Illegal(Illegal { parameter: "index" }))
        }
        (OrderRef::Slot { .. }, _) if !claim => {
            Err(Refusal::Illegal(Illegal { parameter: "kind" }))
        }
        (
            OrderRef::Batch {
                version,
                slot,
                index,
            },
            MarketOp::Batch { k, p, amounts },
        ) => {
            let mask = 1u8.checked_shl(u32::from(index)).unwrap_or(0);
            batch_settle(
                facts,
                (version, slot),
                (BatchKind::Cancel, mask, flags),
                (p, amounts, *k),
            )
        }
        (OrderRef::Slot { version, slot }, MarketOp::Batch { k, p, amounts }) => batch_settle(
            facts,
            (version, slot),
            (BatchKind::Claim, 0, flags),
            (p, amounts, *k),
        ),
        _ => Err(Refusal::Entry("not the cancel or claim of the order")),
    }
}

/// A batch cancel of a sub-order or a claim of a slot: the market word, the version's tag, the kind, the slot, the
/// flags of the release, the mask, and no order named.
fn batch_settle(
    facts: &Facts,
    (version, slot): (VersionNo, Slot),
    (kind, mask, flags): (BatchKind, u8, u8),
    (p, amounts, k): (&BatchParams, &[U256; 4], U256),
) -> Result<(), Refusal> {
    k_of(k, facts)?;
    tag_of(p.tag, version, facts)?;
    expect(
        p.kind == kind && p.slot == slot && p.flags == flags,
        "batch",
    )?;
    named_exactly(p, amounts, &[], mask)
}

/// A ladder (TRANSACTIONS 5, check 5; 3, "Ladders"): the intent's slot; a post naming exactly the intent's orders; a
/// modify only for an intent naming its mask, the calldata's mask that one, each index in it the intent's order; a
/// cancel of exactly the slot's resting sub-orders as the SDK read them (`batchOf`) less those the intent keeps, each
/// kept one resting: a kept sub-order's tick and amount the SDK does not see, and the cancel leaves them as they are;
/// no replace, which would cost every live sub-order its place in its queue. The intent's mask, when it names one, is
/// the indices the call acts on.
fn ladder(
    intent: &Intent,
    facts: &Facts,
    tx: &UnsignedTx,
    call: &Call,
    next: (Slot, [Option<LadderOrder>; 4], Option<u8>),
) -> Result<(), Refusal> {
    let (slot, orders, intent_mask) = next;
    let MarketOp::Batch { k, p, amounts } = op_of(intent, tx, call)? else {
        return Err(Refusal::Entry("not a manageBatchSubs"));
    };
    k_of(*k, facts)?;
    expect(p.slot == slot, "slot")?;
    expect(p.flags == maker_flags(intent), "flags")?;
    let named: Vec<(u8, LadderOrder)> = (0u8..)
        .zip(orders)
        .filter_map(|(i, o)| o.map(|o| (i, o)))
        .collect();
    let named_mask = named.iter().fold(0u8, |m, (i, _)| {
        m | 1u8.checked_shl(u32::from(*i)).unwrap_or(0)
    });
    let acted = match p.kind {
        BatchKind::Post => {
            expect(p.tag.is_none(), "tag")?;
            named_exactly(p, amounts, &named, 0)?;
            named_mask
        }
        BatchKind::Modify => {
            let mask =
                intent_mask.ok_or(Refusal::Unverifiable("a modify without the intent's mask"))?;
            expect(p.tag == facts.market.current, "tag")?;
            let masked: Vec<(u8, LadderOrder)> = named
                .into_iter()
                .filter(|(i, _)| mask >> i & 1 == 1)
                .collect();
            expect(
                u32::try_from(masked.len()).unwrap_or(0) == mask.count_ones(),
                "a modify cannot empty an order",
            )?;
            named_exactly(p, amounts, &masked, mask)?;
            mask
        }
        BatchKind::Cancel => {
            expect(p.tag == facts.market.current, "tag")?;
            let resting = facts
                .live_mask
                .ok_or(Refusal::Unverifiable("the slot's resting sub-orders"))?;
            expect(
                named_mask & !resting == 0,
                "a kept sub-order that does not rest",
            )?;
            let cancel = resting & !named_mask;
            expect(cancel != 0, "mask")?;
            named_exactly(p, amounts, &[], cancel)?;
            cancel
        }
        BatchKind::Replace => return Err(Refusal::Entry("a replace")),
        BatchKind::Claim => return Err(Refusal::Entry("not a ladder operation")),
    };
    expect(intent_mask.is_none_or(|m| m == acted), "mask")
}
