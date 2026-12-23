//! A mined transaction's result per entry (BACKEND_API 4.2), read from the user's own logs of its receipt with the core's
//! decoder (EVENTS.md 3): the book's logs whose maker or taker is the user, the user's clone, or, for a router swap,
//! the router; a strategy's flip in the same transaction is someone else's. An amend of a Flip to Make leg is read from
//! the strategy's `PairSet` too.
//!
//! - `place`: NEW with its order id from Placed (version and position as landed).
//! - A take (book `take`, router `swap`, router `swapRoute` of one hop): FILLED when its amount is filled to its unit,
//!   else EXPIRED, with the fills. In base mode the amount is filled to its unit when what it left is at most its
//!   maxLeft (0 without FOK). In quote mode a FOK take that mined is filled. Without FOK it is filled when the next
//!   unit of the order it stopped in would pass the budget, judged with the walk's own rule over the verified
//!   calldata's list and the logged fills. The next listed order's q is in neither, so only the order it stopped in is
//!   judged.
//! - `takeThenRest`: PARTIALLY_FILLED with the rest's order id when a rest was placed; with no Placed, FILLED when its
//!   fills are its whole amount, else EXPIRED (the remainder stayed with the user).
//! - `modify`: the order as modified, NEW, or PARTIALLY_FILLED when the call paid fills (a Claimed).
//! - A strategy's `amendPair`: the order at the position and tick its `PairSet`, the call's last log, gives its side,
//!   resting the call's quantity as the book stores it, NEW, or PARTIALLY_FILLED when the call paid fills of the order (a
//!   Claimed of it, not of the other leg).
//! - `cancel`: CANCELED; `claim`: the order as claimed. `manageBatchSubs`: each sub-order the call acted on, by index.
//! - `multicall`, a clone's `runBulk`: not read in v1, which builds neither and whose checks before signing refuse both
//!   (TRANSACTIONS 2 "Not built in v1", 5); a clone's `depositToBook`, which calls the book's `multicall`, is a deposit.
//! - `deposit`, a clone's `depositToBook`: DEPOSITED with the token and amount the book credited the account with, a
//!   clone's from the DEPOSIT op of its `Ops` once the op's token id is shown to be the entry's token (the book's
//!   `tokenAddr(id)`); `withdraw`, a clone's `withdraw`: WITHDRAWN with what it paid out of it.
//! - A successful receipt without its entry's logs: UNKNOWN_RESULT.

mod pair;

use alloy_primitives::{Address, U256};
use olobook_core::engine::walk::one_more_unit_fits;
use olobook_core::protocol::batch_word::{BatchKind, BatchPacked, MainWord};
use olobook_core::protocol::calls::{AmendPair, BookCall, BrokerCall, Call};
use olobook_core::protocol::events::{BookEvent, Take, decode_book};
use olobook_core::protocol::fills::FillRecord;
use olobook_core::protocol::ids::{MarketId, Pos, Slot, Tick, TokenId, VersionNo};
use olobook_core::protocol::maker_word::MakerWord;
use olobook_core::protocol::market_op::MarketOp;
use olobook_core::protocol::ops_stream::Op;
use olobook_core::protocol::params::{Tag, TakeParams, mode};
use olobook_core::protocol::take_list::{ListItem, TakeList};
use std::collections::BTreeMap;

use super::PendingTx;
use crate::rpc::Receipt;

/// What a take asked for (OLO_INDEXING 3: `amount`, the QUOTE and FOK bits, `maxLeft`), with what its result is judged
/// by: its side, its version's fee (the verified calldata's tag) and its list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TakeAmount {
    /// The amount: base wei, or quote wei in quote mode.
    pub amount: U256,
    /// A buy of base.
    pub buy: bool,
    /// Quote mode.
    pub quote_mode: bool,
    /// Fill or kill.
    pub fok: bool,
    /// FOK's tolerance, in the amount's unit.
    pub max_left: U256,
    /// The version's fee.
    pub fee_ppm: u32,
    /// The list sent.
    pub list: TakeList,
    /// Sent through the router: its Take is the router's.
    pub routed: bool,
}

impl TakeAmount {
    /// A take word's request, at `tag`'s fee, over `list`.
    pub fn of(p: &TakeParams, tag: Tag, list: &TakeList, routed: bool) -> Self {
        Self {
            amount: p.amount,
            buy: p.buy_base,
            quote_mode: p.mode & mode::QUOTE != 0,
            fok: p.mode & mode::FOK != 0,
            max_left: p.max_left,
            fee_ppm: tag.fee_ppm,
            list: list.clone(),
            routed,
        }
    }
}

/// The entry a main called, for its result (BACKEND_API 4.2's table).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Entry {
    /// `place`, a clone's `place`.
    Place,
    /// The book's `take`, router `swap` and `swapRoute` of one hop; none for a route of more hops, which v1 never
    /// signs.
    Take(Option<TakeAmount>),
    /// `takeThenRest`: its base amount.
    TakeThenRest {
        /// The base amount.
        amount: U256,
    },
    /// `modify`, a clone's `amend`.
    Modify,
    /// A strategy's `amendPair` for an amend of one leg.
    AmendPair {
        /// The pair.
        pair_id: u32,
        /// The amended leg's side, true for the bid.
        is_bid: bool,
        /// The amount the call gives that leg, base wei.
        amount: U256,
    },
    /// `cancel`.
    Cancel,
    /// `claim`.
    Claim,
    /// `manageBatchSubs`, a clone's `manageBatch`.
    Batch,
    /// The book's `deposit`, a clone's `depositToBook`: the token it names.
    Deposit {
        /// The token.
        token: Address,
    },
    /// The book's `withdraw`, a clone's `withdraw`: the token it names.
    Withdraw {
        /// The token.
        token: Address,
    },
    /// Anything else, whose result the SDK reads none of: an approval, or a `multicall` or a clone's `runBulk`, which v1
    /// never signs (BACKEND_API 4.2: not read in v1).
    Other,
}

impl Entry {
    fn of_op(op: &MarketOp) -> Self {
        match op {
            MarketOp::Place { .. } => Self::Place,
            MarketOp::Take { list, p, .. } => {
                Self::Take(Some(TakeAmount::of(p, p.tag, list, false)))
            }
            MarketOp::TakeThenRest { p, .. } => Self::TakeThenRest { amount: p.amount },
            MarketOp::Modify { .. } => Self::Modify,
            MarketOp::Cancel { .. } => Self::Cancel,
            MarketOp::Claim { .. } => Self::Claim,
            MarketOp::Batch { .. } => Self::Batch,
        }
    }

    /// The entry of a decoded main, as the checks before signing verified it.
    pub fn of(call: &Call) -> Self {
        match call {
            Call::Book(BookCall::Op(op)) | Call::Broker(BrokerCall::Op { op, .. }) => {
                Self::of_op(op)
            }
            Call::Router(router) => Self::Take(
                router
                    .one_take()
                    .map(|t| TakeAmount::of(t.take, Tag::of_config(t.c), t.list, true)),
            ),
            Call::Book(BookCall::Deposit { token, .. })
            | Call::Broker(BrokerCall::DepositToBook { token, .. }) => {
                Self::Deposit { token: *token }
            }
            Call::Book(BookCall::Withdraw { token, .. })
            | Call::Broker(BrokerCall::Withdraw { token, .. }) => Self::Withdraw { token: *token },
            Call::Strategy(amend) => Self::of_amend_pair(amend),
            Call::Book(_) | Call::Broker(_) | Call::Approve { .. } => Self::Other,
        }
    }

    /// An `amendPair`'s entry: the leg amended is the one the call gives an amount. One that gives both legs an amount, or
    /// neither, is no amend of one order, and is never signed (TRANSACTIONS 5).
    fn of_amend_pair(amend: &AmendPair) -> Self {
        let leg = |is_bid: bool, amount: U256| Self::AmendPair {
            pair_id: amend.pair_id,
            is_bid,
            amount,
        };
        match (amend.bid_amount.is_zero(), amend.ask_amount.is_zero()) {
            (false, true) => leg(true, amend.bid_amount),
            (true, false) => leg(false, amend.ask_amount),
            (true, true) | (false, false) => Self::Other,
        }
    }
}

/// An order's id: its market, version and position as it landed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct OrderId {
    /// The market.
    pub market: MarketId,
    /// The version.
    pub version: VersionNo,
    /// The position.
    pub pos: Pos,
}

/// An order as a log gives it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Order {
    /// Its id.
    pub id: OrderId,
    /// Its tick.
    pub tick: Tick,
    /// A bid.
    pub is_bid: bool,
    /// The log's amount: Placed's and Modified's stored amount, Cancelled's refunded open, Claimed's filled paid.
    pub amount: U256,
}

impl Order {
    fn of(w: &MakerWord) -> Self {
        Self {
            id: OrderId {
                market: w.market_id,
                version: w.version,
                pos: w.pos,
            },
            tick: w.tick,
            is_bid: w.is_bid,
            amount: w.amount,
        }
    }
}

/// One Take's fills.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct TakeFills {
    /// The market.
    pub market: MarketId,
    /// The version taken.
    pub version: VersionNo,
    /// The base filled.
    pub base: U256,
    /// The quote, before the fee.
    pub quote: U256,
    /// The fee.
    pub fee: U256,
    /// Each order filled.
    pub records: Vec<FillRecord>,
}

impl TakeFills {
    fn of(t: &Take) -> Self {
        Self {
            market: t.market_id,
            version: t.version,
            base: t.base_amount,
            quote: t.quote,
            fee: t.fee,
            records: t.fills.clone(),
        }
    }
}

/// A modified order's status.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum OrderStatus {
    /// `NEW`.
    New,
    /// `PARTIALLY_FILLED`.
    PartiallyFilled,
}

/// A sub-order a batch call acted on: its index and what rests there after the call (none when it emptied).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SubResult {
    /// The index.
    pub index: u8,
    /// Its tick, side and open base wei after the call.
    pub after: Option<(Tick, bool, U256)>,
}

/// A mined transaction's result (BACKEND_API 4.2).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Outcome {
    /// `NEW`: a place's order, or a takeThenRest's rest that filled nothing.
    New {
        /// The order.
        order: Order,
    },
    /// `FILLED`.
    Filled {
        /// The fills.
        fills: Vec<TakeFills>,
    },
    /// `PARTIALLY_FILLED`: takes filled and a rest was placed.
    PartiallyFilled {
        /// The fills.
        fills: Vec<TakeFills>,
        /// The rest.
        rest: Order,
    },
    /// `EXPIRED`: what was not taken was not.
    Expired {
        /// The fills.
        fills: Vec<TakeFills>,
    },
    /// A modify's order as modified, or an amended Flip to Make leg as its pair's `amendPair` left it.
    Modified {
        /// NEW, or PARTIALLY_FILLED when the call paid fills of the order.
        status: OrderStatus,
        /// The order.
        order: Order,
    },
    /// `CANCELED`.
    Canceled {
        /// The order.
        order: Order,
    },
    /// The order as claimed.
    Claimed {
        /// The order.
        order: Order,
    },
    /// A batch call: each sub-order it acted on, by index.
    Batch {
        /// The call.
        kind: BatchKind,
        /// The slot.
        slot: Slot,
        /// The version.
        version: VersionNo,
        /// The sub-orders.
        subs: Vec<SubResult>,
    },
    /// `DEPOSITED`: what the book credited the account with.
    Deposited {
        /// The token.
        token: Address,
        /// The amount.
        amount: U256,
    },
    /// `WITHDRAWN`: what the book paid out of the account.
    Withdrawn {
        /// The token.
        token: Address,
        /// The amount.
        amount: U256,
    },
    /// A successful receipt without the logs its entry must emit (a contract change).
    UnknownResult,
}

/// Whether a log is the user's: its maker or taker the user, the user's clone, or the router for a routed take. The
/// book's own and its owner's logs are no user's.
fn mine(e: &BookEvent, actors: &[Address], router: Option<Address>) -> bool {
    match e {
        BookEvent::Placed(m) | BookEvent::Modified(m) | BookEvent::Cancelled(m) => {
            actors.contains(&m.maker)
        }
        BookEvent::Claimed(c) => actors.contains(&c.maker),
        BookEvent::Ops(o) => actors.contains(&o.maker),
        BookEvent::BatchUpdated(b) => actors.contains(&b.maker),
        BookEvent::Take(t) => actors.contains(&t.taker) || router == Some(t.taker),
        BookEvent::Deposit(d) => actors.contains(&d.user),
        BookEvent::Withdraw(w) => actors.contains(&w.user),
        BookEvent::MarketListed(_)
        | BookEvent::ProprietaryMarketListed(_)
        | BookEvent::ProprietaryListerSet(_)
        | BookEvent::MarketConfigSet(_)
        | BookEvent::PoolWarmed(_)
        | BookEvent::FeesCollected(_)
        | BookEvent::Flash(_)
        | BookEvent::FeeRecipientSet(_)
        | BookEvent::ListingFeeSet(_)
        | BookEvent::GlobalFeeFloorSet(_)
        | BookEvent::PairFeeFloorSet(..)
        | BookEvent::PairFeeFloorLifted(_)
        | BookEvent::GlobalMakerShareSet(_)
        | BookEvent::PairMakerShareSet(..)
        | BookEvent::PairMakerShareLifted(_)
        | BookEvent::OwnerProposed(_)
        | BookEvent::OwnerSet(_) => false,
    }
}

/// The tick a fill's order was listed at: its pool entry's, or its batch group's at the index.
fn listed_tick(list: &TakeList, record: &FillRecord) -> Option<Tick> {
    list.items().find_map(|item| match (item, record) {
        (ListItem::Pool(e), FillRecord::Pool { pos, .. }) if e.pos == *pos => Some(Tick(e.tick)),
        (
            ListItem::Batch(g),
            FillRecord::Batch {
                maker, slot, index, ..
            },
        ) if g.maker == *maker && g.slot == *slot => {
            let at = (0u8..*index).filter(|i| g.mask >> i & 1 == 1).count();
            (g.mask >> index & 1 == 1)
                .then(|| g.ticks.get(at).copied().map(Tick))
                .flatten()
        }
        (
            ListItem::Pool(_) | ListItem::Batch(_),
            FillRecord::Pool { .. } | FillRecord::Batch { .. },
        ) => None,
    })
}

/// A take's amount filled to its unit (`None`: the logs and the list do not agree).
fn filled(asked: &TakeAmount, takes: &[&Take]) -> Option<bool> {
    if asked.fok {
        return Some(true);
    }
    if !asked.quote_mode {
        // Base wei of one take's fills: below 2^112 each, far from overflowing a u256 together.
        let base = takes
            .iter()
            .fold(U256::ZERO, |sum, t| sum.saturating_add(t.base_amount));
        // Clamps at 0: a take fills at most its amount, and more would be filled too.
        return Some(asked.amount.saturating_sub(base) <= asked.max_left);
    }
    let mut fills = Vec::new();
    for record in takes.iter().flat_map(|t| &t.fills) {
        let (q, units) = match record {
            FillRecord::Pool { q, units, .. } | FillRecord::Batch { q, units, .. } => (*q, *units),
        };
        fills.push((listed_tick(&asked.list, record)?, q, units));
    }
    let &(tick, q, _) = fills.last()?;
    one_more_unit_fits(asked.buy, asked.amount, asked.fee_ppm, &fills, (tick, q))
        .ok()
        .map(|fits| !fits)
}

fn sub_results(packed: &BatchPacked, main: &MainWord) -> Vec<SubResult> {
    (0u8..4)
        .filter(|i| packed.acted >> i & 1 == 1)
        .map(|index| {
            let at = usize::from(index);
            let after = main.subs.get(at).filter(|s| !s.is_empty()).map(|s| {
                let unit = U256::from(10u8).pow(U256::from(s.q));
                (
                    s.tick,
                    main.sides.get(at).copied().unwrap_or(false),
                    unit.saturating_mul(U256::from(s.open_units)),
                )
            });
            SubResult { index, after }
        })
        .collect()
}

/// The events' first maker word of a kind, as an order.
fn first_order(events: &[BookEvent], want: fn(&BookEvent) -> Option<&MakerWord>) -> Option<Order> {
    events.iter().find_map(want).map(Order::of)
}

fn placed_word(e: &BookEvent) -> Option<&MakerWord> {
    if let BookEvent::Placed(m) = e {
        Some(&m.word)
    } else {
        None
    }
}

fn modified_word(e: &BookEvent) -> Option<&MakerWord> {
    if let BookEvent::Modified(m) = e {
        Some(&m.word)
    } else {
        None
    }
}

fn cancelled_word(e: &BookEvent) -> Option<&MakerWord> {
    if let BookEvent::Cancelled(m) = e {
        Some(&m.word)
    } else {
        None
    }
}

fn claimed_word(e: &BookEvent) -> Option<&MakerWord> {
    if let BookEvent::Claimed(c) = e {
        Some(&c.word)
    } else {
        None
    }
}

fn fills_of(takes: &[&Take]) -> Vec<TakeFills> {
    takes.iter().map(|t| TakeFills::of(t)).collect()
}

/// A take's result (book `take`, router `swap`).
fn take_outcome(asked: Option<&TakeAmount>, takes: &[&Take]) -> Outcome {
    if takes.is_empty() {
        return Outcome::Expired { fills: Vec::new() };
    }
    match asked.map_or(Some(true), |a| filled(a, takes)) {
        Some(true) => Outcome::Filled {
            fills: fills_of(takes),
        },
        Some(false) => Outcome::Expired {
            fills: fills_of(takes),
        },
        None => Outcome::UnknownResult,
    }
}

/// A takeThenRest's result: its rest if one was placed, else its fills against its amount.
fn rest_outcome(amount: U256, takes: &[&Take], placed: Option<Order>) -> Outcome {
    match placed {
        Some(rest) if !takes.is_empty() => Outcome::PartiallyFilled {
            fills: fills_of(takes),
            rest,
        },
        Some(order) => Outcome::New { order },
        None => {
            // Base wei of one take's fills: below 2^112 each.
            let base = takes
                .iter()
                .fold(U256::ZERO, |sum, t| sum.saturating_add(t.base_amount));
            if base == amount {
                Outcome::Filled {
                    fills: fills_of(takes),
                }
            } else {
                Outcome::Expired {
                    fills: fills_of(takes),
                }
            }
        }
    }
}

/// A maker entry's result: its order as its log gives it, a batch call's sub-orders.
fn maker_outcome(entry: &Entry, events: &[BookEvent]) -> Outcome {
    let paid = events.iter().any(|e| matches!(e, BookEvent::Claimed(_)));
    let found = match entry {
        Entry::Place => first_order(events, placed_word).map(|order| Outcome::New { order }),
        Entry::Modify => first_order(events, modified_word).map(|order| Outcome::Modified {
            status: if paid {
                OrderStatus::PartiallyFilled
            } else {
                OrderStatus::New
            },
            order,
        }),
        Entry::Cancel => {
            first_order(events, cancelled_word).map(|order| Outcome::Canceled { order })
        }
        Entry::Claim => first_order(events, claimed_word).map(|order| Outcome::Claimed { order }),
        Entry::Batch => events.iter().find_map(|e| {
            if let BookEvent::BatchUpdated(b) = e {
                Some(Outcome::Batch {
                    kind: b.packed.kind,
                    slot: b.packed.slot,
                    version: b.packed.version,
                    subs: sub_results(&b.packed, &b.main),
                })
            } else {
                None
            }
        }),
        Entry::Take(_)
        | Entry::TakeThenRest { .. }
        | Entry::AmendPair { .. }
        | Entry::Deposit { .. }
        | Entry::Withdraw { .. }
        | Entry::Other => None,
    };
    found.unwrap_or(Outcome::UnknownResult)
}

/// A deposit's or a withdrawal's result: the book's log of the credit or debit of the account the entry names, the
/// user's or, through a clone, the clone's, in the entry's token (BACKEND_API 4.2). The book's `deposit` logs
/// `Deposit(user, token, amount)`. A clone's `depositToBook` is the book's `multicall` with one DEPOSIT op, logged as
/// the clone's `Ops` (v1-periphery `Broker.depositToBook`; EVENTS.md 7.4), whose op names the token by its id: its
/// amount is the op's and its token the entry's, the one the verified calldata names, once `tokens` (the book's
/// `tokenAddr(id)`, read on the SDK's node) shows the op's id is that token. Both withdrawals log `Withdraw(user,
/// token, to, amount)`, paid to the wallet: the book's `withdraw` to its caller, a clone's to its owner, the user.
/// Anything else is no result.
fn account_outcome(
    entry: &Entry,
    (from, via): (Address, Option<Address>),
    events: &[BookEvent],
    tokens: &BTreeMap<TokenId, Address>,
) -> Outcome {
    let account = via.unwrap_or(from);
    let found = match entry {
        Entry::Deposit { token } if via.is_some() => events.iter().find_map(|e| match e {
            BookEvent::Ops(o) if o.maker == account => {
                o.stream.ops.iter().find_map(|op| match op {
                    Op::Deposit { token_id, amount } if tokens.get(token_id) == Some(token) => {
                        Some(Outcome::Deposited {
                            token: *token,
                            amount: *amount,
                        })
                    }
                    _ => None,
                })
            }
            _ => None,
        }),
        Entry::Deposit { token } => events.iter().find_map(|e| match e {
            BookEvent::Deposit(d) if d.user == account && d.token == *token => {
                Some(Outcome::Deposited {
                    token: d.token,
                    amount: d.amount,
                })
            }
            _ => None,
        }),
        Entry::Withdraw { token } => events.iter().find_map(|e| match e {
            BookEvent::Withdraw(w) if w.user == account && w.to == from && w.token == *token => {
                Some(Outcome::Withdrawn {
                    token: w.token,
                    amount: w.amount,
                })
            }
            _ => None,
        }),
        _ => None,
    };
    found.unwrap_or(Outcome::UnknownResult)
}

/// The token ids a deposit through a clone needs proven: those of the DEPOSIT ops in the clone's `Ops` logs of the
/// receipt, whose addresses [`outcome_with`] takes; none for any other entry.
pub fn deposit_ids(tx: &PendingTx, book: Address, receipt: &Receipt) -> Vec<TokenId> {
    let (Entry::Deposit { .. }, Some(clone)) = (&tx.entry, tx.intent.via) else {
        return Vec::new();
    };
    let mut ids: Vec<TokenId> = receipt
        .logs
        .iter()
        .filter(|l| l.address == book)
        .filter_map(|l| decode_book(l).ok())
        .filter_map(|e| match e {
            BookEvent::Ops(o) if o.maker == clone => Some(o.stream.ops),
            _ => None,
        })
        .flatten()
        .filter_map(|op| match op {
            Op::Deposit { token_id, .. } => Some(token_id),
            _ => None,
        })
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// The result of a mined transaction from the book's logs in its receipt that are the user's. A deposit through a
/// clone, whose token id no log proves, is no result here: [`outcome_with`] takes the ids' addresses, and
/// `pending::result` reads them on the node.
pub fn outcome(tx: &PendingTx, book: Address, router: Address, receipt: &Receipt) -> Outcome {
    outcome_with(tx, book, router, receipt, &BTreeMap::new())
}

/// [`outcome`] with `tokens`, the addresses of the token ids [`deposit_ids`] names, as the book's `tokenAddr(id)` gives
/// them.
pub fn outcome_with(
    tx: &PendingTx,
    book: Address,
    router: Address,
    receipt: &Receipt,
    tokens: &BTreeMap<TokenId, Address>,
) -> Outcome {
    let mut actors = vec![tx.from];
    actors.extend(tx.intent.via);
    let routed = matches!(&tx.entry, Entry::Take(Some(a)) if a.routed).then_some(router);
    let events: Vec<BookEvent> = receipt
        .logs
        .iter()
        .filter(|l| l.address == book)
        .filter_map(|l| decode_book(l).ok())
        .filter(|e| mine(e, &actors, routed))
        .collect();
    let takes: Vec<&Take> = events
        .iter()
        .filter_map(|e| {
            if let BookEvent::Take(t) = e {
                Some(t)
            } else {
                None
            }
        })
        .collect();
    match &tx.entry {
        Entry::Take(asked) => take_outcome(asked.as_ref(), &takes),
        Entry::TakeThenRest { amount } => {
            rest_outcome(*amount, &takes, first_order(&events, placed_word))
        }
        Entry::Deposit { .. } | Entry::Withdraw { .. } => {
            account_outcome(&tx.entry, (tx.from, tx.intent.via), &events, tokens)
        }
        Entry::AmendPair {
            pair_id,
            is_bid,
            amount,
        } => pair::outcome(
            &tx.intent,
            (*pair_id, *is_bid, *amount),
            &receipt.logs,
            &events,
        ),
        Entry::Place
        | Entry::Modify
        | Entry::Cancel
        | Entry::Claim
        | Entry::Batch
        | Entry::Other => maker_outcome(&tx.entry, &events),
    }
}
