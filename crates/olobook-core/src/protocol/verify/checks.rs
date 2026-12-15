//! Checks 3 to 7 of TRANSACTIONS 5 on the main call, row by row of TRANSACTIONS 2's table (BACKEND_API 3.1): the entry
//! the intent's row allows with the target's names (the clone's `Settlement` included), every parameter decoded and
//! held to the intent (the market word with the confirmed version's tag, the side, amounts, ticks, mode bits, FOK and
//! maxLeft, settle flags of the funding, the Settlement of the release), the bounds recomputed from the calldata, the
//! recipient and the unwrap bit; and what the main pulls from the wallet, for the approvals (check 8). A ladder's
//! modify is signed only for an intent that names its mask, the mask the calldata's, every index in it the intent's. A
//! deposit and a withdrawal are checked by `account`.

use alloy_primitives::{Address, U256};

use super::bounds::{Fixed, escrow, max_pay, max_sell, rounding, within_limit};
use super::{Facts, Refusal, UnsignedTx};
use crate::protocol::batch_word::BatchKind;
use crate::protocol::calls::{BookCall, BrokerCall, Call, RouterCall, Settlement, Swap};
use crate::protocol::config_word::ConfigWord;
use crate::protocol::ids::{Slot, Tick, VersionNo};
use crate::protocol::intent::{
    Action, Amount, ConfirmedBounds, Exact, Funding, Illegal, Intent, LadderOrder, OrderRef,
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

/// Whether the entry pulls from the wallet at all.
fn pulls(intent: &Intent) -> bool {
    intent.funding != Funding::BookOnly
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

fn fixed_of(side: Side, amount: Amount) -> Fixed {
    match (side, amount) {
        (Side::Buy, Amount::Quantity(x)) => Fixed::BaseOut(x),
        (Side::Buy, Amount::QuoteOrderQty(q)) => Fixed::QuoteIn(q),
        (Side::Sell, Amount::Quantity(x)) => Fixed::BaseIn(x),
        (Side::Sell, Amount::QuoteOrderQty(x)) => Fixed::QuoteOut(x),
    }
}

/// The token a side pays: a buy's quote, a sell's base.
fn pay_token(facts: &Facts, buy: bool) -> Address {
    if buy {
        facts.market.quote_address
    } else {
        facts.market.base_address
    }
}

/// The main call against the intent.
pub(crate) fn main(
    intent: &Intent,
    bounds: &ConfirmedBounds,
    facts: &Facts,
    tx: &UnsignedTx,
    call: &Call,
) -> Result<Checked, Refusal> {
    let row = intent.row()?;
    match (row, intent.action) {
        (Row::RouterSwap { exact, fok }, Action::Order { side, amount, .. }) => {
            swap(intent, bounds, facts, call, (exact, fok, side, amount))
        }
        (Row::BookTake { fok, .. }, Action::Order { side, amount, .. }) => book_take(
            intent,
            bounds,
            facts,
            op_of(intent, tx, call, None)?,
            (fok, side, amount),
        ),
        (Row::LimitGtc | Row::LimitMaker, Action::Order { side, amount, .. }) => limit(
            intent,
            bounds,
            facts,
            op_of(intent, tx, call, None)?,
            row == Row::LimitMaker,
            (side, amount),
        ),
        (
            Row::Amend,
            Action::Amend {
                order,
                new_tick,
                new_quantity,
            },
        ) => amend(
            intent,
            bounds,
            facts,
            tx,
            call,
            (order, new_tick, new_quantity),
        ),
        (Row::Settle, Action::Cancel { order }) => settle(intent, facts, tx, call, order, false),
        (Row::Settle, Action::Claim { order }) => settle(intent, facts, tx, call, order, true),
        (Row::Ladder, Action::Ladder { slot, orders, mask }) => {
            ladder(intent, facts, tx, call, (slot, orders, mask))
        }
        (Row::Deposit, Action::Deposit { token, amount }) => {
            super::account::deposit(intent, call, (token, amount))
        }
        (Row::Withdraw, Action::Withdraw { token, amount }) => {
            super::account::withdraw(intent, call, (token, amount))
        }
        _ => Err(Refusal::Illegal(Illegal { parameter: "type" })),
    }
}

/// The Settlement a release names (a clone's cancel or claim).
fn settlement_of(intent: &Intent) -> Settlement {
    match intent.release.unwrap_or(Release::Book) {
        Release::Book => Settlement::Internal,
        Release::Wallet => Settlement::OwnerWallet,
    }
}

/// The book operation of a main call to the book (`via` none) or to the clone, with the settlement the clone entry
/// carries (`settlement`: what the entry must carry, `None` for the entries without one).
fn op_of<'c>(
    intent: &Intent,
    tx: &UnsignedTx,
    call: &'c Call,
    settlement: Option<Settlement>,
) -> Result<&'c MarketOp, Refusal> {
    match (call, intent.via) {
        (Call::Book(BookCall::Op(op)), None) => Ok(op),
        (Call::Broker(BrokerCall::Op { op, settlement: s }), Some(via)) if tx.to == via => {
            expect(*s == settlement, "settlement")?;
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

/// Router `swap` (TRANSACTIONS 2's first row; 5, checks 3-7).
fn swap(
    intent: &Intent,
    bounds: &ConfirmedBounds,
    facts: &Facts,
    call: &Call,
    shape: TakeShape,
) -> Result<Checked, Refusal> {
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
    let fixed = fixed_of(side, amount);
    let buy = side == Side::Buy;
    let c = ConfigWord::decode(s.c);
    let version = bounds.version.ok_or(unconfirmed("version"))?;
    k_of(c.key(), facts)?;
    tag_of(Tag::of_config(s.c), version, facts)?;
    take_word(&s.take, fixed, fok, 0)?;
    expect(s.take.router == 0 && s.take.tag.is_none(), "take word")?;
    within_limit(&s.list, buy, bounds.limit_tick)?;
    rounding(fixed, s.take.amount, s.take.max_left, fok, bounds)?;
    let max_in = bounds.max_in.ok_or(unconfirmed("maxIn"))?;
    let min_out = bounds.min_out.ok_or(unconfirmed("minOut"))?;
    let (amount_in, amount_out) = (s.amounts.amount_in, s.amounts.amount_out);
    let target_out = match fixed {
        Fixed::BaseOut(x) | Fixed::QuoteOut(x) => x,
        Fixed::BaseIn(_) | Fixed::QuoteIn(_) => U256::ZERO,
    };
    let quote_in_ok = !matches!(fixed, Fixed::QuoteIn(q) if amount_in > q);
    if amount_in > max_in || amount_out < min_out || amount_out < target_out || !quote_in_ok {
        return Err(Refusal::Bound { which: "amounts" });
    }
    dest(intent, bounds, facts, s)?;
    let native_in = intent.native_in;
    let input = if buy {
        facts.market.quote
    } else {
        facts.market.base
    };
    if native_in && Some(input) != facts.weth {
        return Err(Refusal::Unverifiable("native input"));
    }
    let value = if native_in { amount_in } else { U256::ZERO };
    let pays = if native_in {
        Vec::new()
    } else {
        vec![(pay_token(facts, buy), amount_in)]
    };
    Ok(Checked { value, pays })
}

/// Check 7 and the deadline of check 6: the recipient the user (or 0), the unwrap bit as asked (on WETH out), a
/// deadline in the future and at most the user's.
fn dest(intent: &Intent, bounds: &ConfirmedBounds, facts: &Facts, s: &Swap) -> Result<(), Refusal> {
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
    if s.dest.deadline <= facts.now || bounds.deadline.is_some_and(|d| s.dest.deadline > d) {
        return Err(Refusal::Bound { which: "deadline" });
    }
    Ok(())
}

/// A take word's side, mode (QUOTE iff the amount is quote, FOK iff fill or kill, the settle bits `settle`).
fn take_word(p: &TakeParams, fixed: Fixed, fok: bool, settle: u8) -> Result<(), Refusal> {
    let buy = matches!(fixed, Fixed::BaseOut(_) | Fixed::QuoteIn(_));
    let quote = matches!(fixed, Fixed::QuoteIn(_) | Fixed::QuoteOut(_));
    expect(p.buy_base == buy, "side")?;
    let want = settle | if quote { mode::QUOTE } else { 0 } | if fok { mode::FOK } else { 0 };
    expect(p.mode == want, "mode")
}

/// What a take pulls at most (TRANSACTIONS 2's table, the input side): the amount in the input's unit, or the ticks'
/// bound at the worst entry.
fn take_max_in(p: &TakeParams, fixed: Fixed, worst: Tick) -> Result<U256, Refusal> {
    match fixed {
        Fixed::QuoteIn(_) | Fixed::BaseIn(_) => Ok(p.amount),
        Fixed::BaseOut(_) => max_pay(p.amount, worst, p.tag.fee_ppm),
        Fixed::QuoteOut(_) => max_sell(p.amount, worst, p.tag.fee_ppm),
    }
}

/// The book's `take` or the clone's (TRANSACTIONS 2's book take rows).
fn book_take(
    intent: &Intent,
    bounds: &ConfirmedBounds,
    facts: &Facts,
    op: &MarketOp,
    shape: (bool, Side, Amount),
) -> Result<Checked, Refusal> {
    let (fok, side, amount) = shape;
    let MarketOp::Take { k, list, p } = op else {
        return Err(Refusal::Entry("not a take"));
    };
    let fixed = fixed_of(side, amount);
    let buy = side == Side::Buy;
    k_of(*k, facts)?;
    tag_of(p.tag, bounds.version.ok_or(unconfirmed("version"))?, facts)?;
    take_word(p, fixed, fok, take_settle(intent))?;
    expect(p.router == 0, "take word")?;
    let worst = within_limit(list, buy, bounds.limit_tick)?;
    rounding(fixed, p.amount, p.max_left, fok, bounds)?;
    let pays = if pulls(intent) {
        vec![(pay_token(facts, buy), take_max_in(p, fixed, worst)?)]
    } else {
        Vec::new()
    };
    Ok(Checked {
        value: U256::ZERO,
        pays,
    })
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
) -> Result<Checked, Refusal> {
    let (side, amount) = order;
    let Amount::Quantity(quantity) = amount else {
        return Err(Refusal::Illegal(Illegal {
            parameter: "quoteOrderQty",
        }));
    };
    let limit_tick = bounds.limit_tick.ok_or(unconfirmed("limitTick"))?;
    let is_bid = side == Side::Buy;
    let token = pay_token(facts, is_bid);
    match op {
        MarketOp::Place { k, p } => {
            k_of(*k, facts)?;
            expect(p.is_bid == is_bid, "side")?;
            expect(p.amount == quantity, "amount")?;
            if p.tick != limit_tick {
                return Err(Refusal::Bound {
                    which: "rest at limitTick",
                });
            }
            expect(p.flags & 0x0f == maker_flags(intent), "flags")?;
            let pays = if pulls(intent) {
                vec![(token, escrow(quantity, limit_tick, is_bid)?)]
            } else {
                Vec::new()
            };
            Ok(Checked {
                value: U256::ZERO,
                pays,
            })
        }
        MarketOp::TakeThenRest { k, list, p } if !maker_only => {
            k_of(*k, facts)?;
            tag_of(p.tag, bounds.version.ok_or(unconfirmed("version"))?, facts)?;
            expect(p.buy_base == is_bid, "side")?;
            expect(p.amount == quantity, "amount")?;
            if p.limit_tick != limit_tick {
                return Err(Refusal::Bound {
                    which: "rest at limitTick",
                });
            }
            expect(p.mode & !0x70 == take_settle(intent), "mode")?;
            within_limit(list, is_bid, Some(limit_tick))?;
            // The fills at the limit and the rest's escrow together: below 2^256 − 1 by far.
            let max_in = if is_bid {
                max_pay(quantity, limit_tick, p.tag.fee_ppm)?.saturating_add(U256::from(1u8))
            } else {
                quantity
            };
            // A u256 below 2^256 − 1 by far: the fills and the rest of an amount below 2^112.
            let pays = if pulls(intent) {
                vec![(token, max_in)]
            } else {
                Vec::new()
            };
            Ok(Checked {
                value: U256::ZERO,
                pays,
            })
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
/// or index, the new tick and amount, its version current, the flags of the funding, the whole new escrow at most the
/// confirmed maxIn. The escrow's side is the order's, read on chain (`Facts::order_side`).
fn amend(
    intent: &Intent,
    bounds: &ConfirmedBounds,
    facts: &Facts,
    tx: &UnsignedTx,
    call: &Call,
    change: (OrderRef, Tick, U256),
) -> Result<Checked, Refusal> {
    let (order, new_tick, new_quantity) = change;
    let is_bid = facts
        .order_side
        .ok_or(Refusal::Unverifiable("the order's side"))?;
    let current = facts.market.current;
    match order {
        OrderRef::Pool { version, pos } => {
            let MarketOp::Modify { k, p } = op_of(intent, tx, call, None)? else {
                return Err(Refusal::Entry("not a modify"));
            };
            k_of(*k, facts)?;
            expect(version == current.version && p.tag == current, "version")?;
            expect(
                p.pos == pos && p.new_tick == new_tick && p.new_amount == new_quantity,
                "order",
            )?;
            expect(p.flags == maker_flags(intent), "flags")?;
        }
        OrderRef::Batch {
            version,
            slot,
            index,
        } => {
            let settlement = intent.via.map(|_| settlement_of(intent));
            let MarketOp::Batch { k, p, amounts } = op_of(intent, tx, call, settlement)? else {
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
            )?;
        }
    }
    let whole = escrow(new_quantity, new_tick, is_bid)?;
    let max_in = bounds.max_in.ok_or(unconfirmed("maxIn"))?;
    if whole > max_in {
        return Err(Refusal::Bound {
            which: "the whole new escrow",
        });
    }
    let pays = if pulls(intent) {
        vec![(pay_token(facts, is_bid), whole)]
    } else {
        Vec::new()
    };
    Ok(Checked {
        value: U256::ZERO,
        pays,
    })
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
) -> Result<Checked, Refusal> {
    let settlement = intent.via.map(|_| settlement_of(intent));
    let flags = match (intent.via, intent.release.unwrap_or(Release::Book)) {
        (None, Release::Wallet) => 0x02,
        (None, Release::Book) | (Some(_), _) => 0,
    };
    let op = op_of(intent, tx, call, settlement)?;
    match (order, op) {
        (OrderRef::Pool { version, pos }, MarketOp::Cancel { k, p }) if !claim => {
            k_of(*k, facts)?;
            tag_of(p.tag, version, facts)?;
            expect(p.pos == pos && p.flags == flags, "order")?;
        }
        (OrderRef::Pool { version, pos }, MarketOp::Claim { k, p }) if claim => {
            k_of(*k, facts)?;
            tag_of(p.tag, version, facts)?;
            expect(p.pos == pos && p.flags == flags, "order")?;
        }
        (
            OrderRef::Batch {
                version,
                slot,
                index,
            },
            MarketOp::Batch { k, p, amounts },
        ) => {
            k_of(*k, facts)?;
            tag_of(p.tag, version, facts)?;
            let (kind, mask) = if claim {
                (BatchKind::Claim, 0)
            } else {
                (
                    BatchKind::Cancel,
                    1u8.checked_shl(u32::from(index)).unwrap_or(0),
                )
            };
            expect(
                p.kind == kind && p.slot == slot && p.flags == flags,
                "batch",
            )?;
            named_exactly(p, amounts, &[], mask)?;
        }
        _ => return Err(Refusal::Entry("not the cancel or claim of the order")),
    }
    Ok(Checked {
        value: U256::ZERO,
        pays: Vec::new(),
    })
}

/// A ladder (TRANSACTIONS 5, check 5): the intent's slot; a post or a replace naming exactly the intent's orders; a
/// modify only for an intent naming its mask, the calldata's mask that one, each index in it the intent's order; a
/// cancel only of a slot the intent empties, of exactly its live sub-orders as the SDK read them (`batchOf`).
fn ladder(
    intent: &Intent,
    facts: &Facts,
    tx: &UnsignedTx,
    call: &Call,
    next: (Slot, [Option<LadderOrder>; 4], Option<u8>),
) -> Result<Checked, Refusal> {
    let (slot, orders, intent_mask) = next;
    let settlement = intent.via.map(|_| settlement_of(intent));
    let MarketOp::Batch { k, p, amounts } = op_of(intent, tx, call, settlement)? else {
        return Err(Refusal::Entry("not a manageBatchSubs"));
    };
    k_of(*k, facts)?;
    expect(p.slot == slot, "slot")?;
    expect(p.flags == maker_flags(intent), "flags")?;
    let named: Vec<(u8, LadderOrder)> = (0u8..)
        .zip(orders)
        .filter_map(|(i, o)| o.map(|o| (i, o)))
        .collect();
    let rested: Vec<(u8, LadderOrder)> = match p.kind {
        BatchKind::Post | BatchKind::Replace => {
            expect(p.kind == BatchKind::Replace || p.tag.is_none(), "tag")?;
            if p.kind == BatchKind::Replace {
                expect(p.tag == facts.market.current, "tag")?;
            }
            named_exactly(p, amounts, &named, 0)?;
            named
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
            masked
        }
        BatchKind::Cancel if named.is_empty() => {
            expect(p.tag == facts.market.current, "tag")?;
            let live = facts
                .live_mask
                .ok_or(Refusal::Unverifiable("the slot's live sub-orders"))?;
            named_exactly(p, amounts, &[], live)?;
            Vec::new()
        }
        BatchKind::Cancel | BatchKind::Claim => {
            return Err(Refusal::Entry("not a ladder operation"));
        }
    };
    let (mut base, mut quote) = (U256::ZERO, U256::ZERO);
    for (_, o) in &rested {
        let e = escrow(o.amount, o.tick, o.is_bid)?;
        let total = if o.is_bid { &mut quote } else { &mut base };
        *total = total
            .checked_add(e)
            .ok_or(Refusal::Bound { which: "escrow" })?;
    }
    let mut pays = Vec::new();
    if pulls(intent) {
        for (token, amount) in [
            (facts.market.base_address, base),
            (facts.market.quote_address, quote),
        ] {
            if !amount.is_zero() {
                pays.push((token, amount));
            }
        }
    }
    Ok(Checked {
        value: U256::ZERO,
        pays,
    })
}
