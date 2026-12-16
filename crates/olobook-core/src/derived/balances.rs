//! Claimable, internal balance and locked amounts (ALGORITHMS.md 7), per owner and token, the owner's Broker clones
//! included (attribution, EVENTS.md 1.4), and the flip-pending legs (7.3), which never count as claimable: per token,
//! what a claim of each would pay, counted as 7.1 counts claimable (7.2; API.md 6.1 `flipPending`). A leg is a pair's
//! (EVENTS.md 5.6): the clone's live record at a position bound to the pair, on its side, at its tick, in its version.

use alloy_primitives::{Address, U256};
use std::collections::{BTreeMap, BTreeSet};

use crate::derived::error::DerivedError;
use crate::derived::owed::{LiveOrder, live_order, owed};
use crate::derived::window::now;
use crate::protocol::error::ArithmeticError;
use crate::protocol::grid::{Stored, base_within, meets_min_quote, quote_down};
use crate::protocol::ids::{Pos, Tick, TokenId, VersionNo};
use crate::state::types::{FlipPair, Market, PoolOrder};
use crate::state::{DeploymentState, OrderKey, PositionKey};

/// A seat's action bit a flip calls (ALGORITHMS.md 7.3 condition 5; BROKER_HOSTING, the actions table): place.
pub const PLACE: u16 = 1;
/// Amend (a modify).
pub const AMEND: u16 = 2;
/// Cancel.
pub const CANCEL: u16 = 4;
/// Claim.
pub const CLAIM: u16 = 8;

/// An owner's figures in one token (ALGORITHMS.md 7.1, 7.2; API.md 6.1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Balance {
    /// The token.
    pub token: TokenId,
    /// `Σ book_accounts.balance` over the owner and its clones; none unless every one of those rows is current.
    pub book: Option<U256>,
    /// What claims of the owner's records would pay now, flip-pending records left out (7.1).
    pub claimable: U256,
    /// `book + claimable`; none when `book` is.
    pub internal: Option<U256>,
    /// What cancels would return: an ask's `open` (base), a bid's `quoteDown(open, tick)` (quote).
    pub locked: U256,
    /// What claims of the owner's flip-pending records would pay (7.3), counted as `claimable` counts.
    pub flip_pending: U256,
}

/// The addresses whose accounts and records are the owner's: itself and its registered clones (ALGORITHMS.md 7).
pub fn owner_accounts(state: &DeploymentState, owner: Address) -> Vec<Address> {
    let mut accounts = vec![owner];
    accounts.extend(
        state
            .book()
            .brokers()
            .filter(|(_, broker)| broker.owner == owner)
            .map(|(clone, _)| *clone),
    );
    accounts
}

/// An account's book balance when its row is current (`read_block ≥ touched_block`, SCHEMA.md 3.7), 0 when it has
/// no row, none when it is not current.
pub(crate) fn current_balance(
    state: &DeploymentState,
    account: Address,
    token: TokenId,
) -> Option<U256> {
    match state.account((account, token)) {
        None => Some(U256::ZERO),
        Some(row) => match (row.balance, row.read_block) {
            (Some(balance), Some(read)) if read >= row.touched_block => Some(balance),
            _ => None,
        },
    }
}

/// The owner's figures in every token it has a book account, an order or a claimable in (API.md 6.1), by token id.
pub fn balances(state: &DeploymentState, owner: Address) -> Result<Vec<Balance>, DerivedError> {
    let accounts = owner_accounts(state, owner);
    let mut tokens: BTreeSet<TokenId> = state
        .accounts()
        .filter(|((address, _), _)| accounts.contains(address))
        .map(|((_, token), _)| *token)
        .collect();
    let mut claimable: BTreeMap<TokenId, U256> = BTreeMap::new();
    let mut locked: BTreeMap<TokenId, U256> = BTreeMap::new();
    let mut flipping: BTreeMap<TokenId, U256> = BTreeMap::new();
    for key in state.owned(owner) {
        let Some(order) = live_order(state, *key) else {
            continue;
        };
        let market = market_of(state, &order)?;
        tokens.extend([market.base_id, market.quote_id]);
        // Locked (7.2): what a cancel would return.
        let (token, amount) = if order.is_bid {
            (market.quote_id, quote_down(order.open, order.tick)?)
        } else {
            (market.base_id, order.open)
        };
        add_to(&mut locked, token, amount)?;
        // Claimable (7.1): what a claim would pay; a flip-pending record's goes to flip-pending instead (7.2, 7.3).
        if order.unclaimed.is_zero() {
            continue;
        }
        let into = if is_flip_pending(state, &order)? {
            &mut flipping
        } else {
            &mut claimable
        };
        let paid = owed(state, &order)?;
        let proceeds_token = if order.is_bid {
            market.base_id
        } else {
            market.quote_id
        };
        add_to(into, proceeds_token, paid.proceeds)?;
        add_to(into, market.quote_id, paid.part)?;
    }
    let mut out = Vec::new();
    for token in tokens {
        let mut book = Some(U256::ZERO);
        for account in &accounts {
            book = match (book, current_balance(state, *account, token)) {
                (Some(sum), Some(balance)) => {
                    Some(sum.checked_add(balance).ok_or(ArithmeticError {
                        op: "a book balance",
                    })?)
                }
                _ => None,
            };
        }
        let claim = claimable.get(&token).copied().unwrap_or_default();
        let internal = book
            .map(|b| {
                b.checked_add(claim).ok_or(ArithmeticError {
                    op: "an internal balance",
                })
            })
            .transpose()?;
        out.push(Balance {
            token,
            book,
            claimable: claim,
            internal,
            locked: locked.get(&token).copied().unwrap_or_default(),
            flip_pending: flipping.get(&token).copied().unwrap_or_default(),
        });
    }
    Ok(out)
}

fn add_to(
    map: &mut BTreeMap<TokenId, U256>,
    token: TokenId,
    amount: U256,
) -> Result<(), DerivedError> {
    let sum = map.entry(token).or_default();
    *sum = sum.checked_add(amount).ok_or(ArithmeticError {
        op: "a per-token sum",
    })?;
    Ok(())
}

fn market_of<'a>(
    state: &'a DeploymentState,
    order: &LiveOrder,
) -> Result<&'a Market, DerivedError> {
    state
        .book()
        .market(order.market)
        .ok_or(DerivedError::UnknownMarket(order.market))
}

/// A flip-pending leg `r` of a pair and the JIT order its fill shows (ALGORITHMS.md 7.3): what a flip of the pair
/// adds to its other leg `O`, of size `n − o`, on `O`'s side at `O`'s tick in the market's current version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlipJit {
    /// The clone whose leg it is.
    pub clone: Address,
    /// The clone's FlipStrategy.
    pub strategy: Address,
    /// The pair.
    pub pair_id: u32,
    /// The pair's version: older than the market's current one when the flip moves it.
    pub pair_version: VersionNo,
    /// `O`'s side: a bid for a filled ask leg, an ask for a filled bid leg.
    pub is_bid: bool,
    /// `O`'s tick.
    pub tick: Tick,
    /// `O`'s position in the pair's version.
    pub pos: Pos,
    /// `o`: `O`'s open, 0 when that leg is empty.
    pub open: U256,
    /// `n`: the stored amount `O` would hold.
    pub stored: U256,
}

impl FlipJit {
    /// The JIT order's size, `n − o` (ALGORITHMS.md 7.3): above 0, since a flip-pending leg has `n > o`.
    pub fn size(&self) -> U256 {
        self.stored.saturating_sub(self.open)
    }
}

fn is_flip_pending(state: &DeploymentState, order: &LiveOrder) -> Result<bool, DerivedError> {
    match order.key {
        OrderKey::Pool(key) => Ok(flip_pending(state, key)?.is_some()),
        OrderKey::Batch(..) => Ok(false),
    }
}

/// A pair's leg on one side (EVENTS.md 5.6): the clone's live record at the pair's position for that side, on that
/// side, at the pair's tick for it, in the pair's version, at a position bound to the pair; none when that leg is
/// empty.
pub fn pair_leg<'a>(
    state: &'a DeploymentState,
    pair: &FlipPair,
    clone: Address,
    is_bid: bool,
) -> Option<&'a PoolOrder> {
    let (pos, tick) = if is_bid {
        (pair.bid_pos, pair.bid_tick)
    } else {
        (pair.ask_pos, pair.ask_tick)
    };
    let book = state.book();
    let bound = book.binding((pair.strategy, pair.market_id, pair.version, pos));
    book.position((pair.market_id, pair.version, pos))
        .filter(|record| {
            bound == Some(pair.pair_id)
                && record.is_live()
                && record.maker == clone
                && record.is_bid == is_bid
                && record.tick == tick
        })
}

/// Whether a leg goes on its own (ALGORITHMS.md 7.3 condition 3): `unclaimed > 0`, and `open` 0 or `unclaimed` at
/// least the policy's `minEligibleFilled`.
fn goes(leg: &PoolOrder, min_eligible: U256) -> bool {
    !leg.unclaimed.is_zero() && (leg.open.is_zero() || leg.unclaimed >= min_eligible)
}

/// 2^112 − 1, below which FlipStrategy caps what it rests (`_cap`): 64 bits and 48 bits set.
const CAP: U256 = U256::from_limbs([u64::MAX, 0xFFFF_FFFF_FFFF, 0, 0]);

/// The stored amount of `amount` (`_storedOf`).
fn stored_of(amount: U256) -> Result<U256, DerivedError> {
    Ok(Stored::of(amount)?.amount()?)
}

/// Whether the book rests `amount` at `tick` (`_restable`): a stored amount worth the market's minQuote.
fn restable(market: &Market, tick: Tick, amount: U256) -> Result<bool, DerivedError> {
    Ok(meets_min_quote(stored_of(amount)?, tick, market.min_quote)?)
}

/// Every action a flip of `pair` calls, both legs counted (ALGORITHMS.md 7.3 condition 5), `r` one of its legs and
/// `other` the other (none when empty). A pair of an older version moves: place, amend, cancel and claim. In the
/// market's current version (v1-periphery FlipStrategy `_flipPair`), first the bid's fills, all of them, into the ask:
/// claim and amend where the ask rests, the bid's base fits it and grows it or the ask has fills of its own to pay;
/// claim and place where the ask is empty and the base grows it; else claim alone for a bid with nothing open. Then the
/// ask's proceeds into the bid: amend where the bid still rests, place where it is empty or the first step claimed it
/// empty, each with the ask's claim unless the ask's modify paid it; else claim alone for an ask with nothing open.
fn flip_actions(
    market: &Market,
    pair: &FlipPair,
    (r, other): (&PoolOrder, Option<&PoolOrder>),
    min_eligible: U256,
) -> Result<u16, DerivedError> {
    if pair.version != market.current_version {
        return Ok(PLACE | AMEND | CANCEL | CLAIM);
    }
    let (bid, ask) = if r.is_bid {
        (Some(r), other)
    } else {
        (other, Some(r))
    };
    let filled = |leg: Option<&PoolOrder>| leg.map_or(U256::ZERO, |leg| leg.unclaimed);
    let open = |leg: Option<&PoolOrder>| leg.map_or(U256::ZERO, |leg| leg.open);
    let mut bid_go = bid.is_some_and(|leg| goes(leg, min_eligible));
    let mut ask_go = ask.is_some_and(|leg| goes(leg, min_eligible));
    // A leg about to be modified pays all its fills: they flip too.
    bid_go |= ask_go && !filled(bid).is_zero();
    ask_go |= bid_go && ask.is_some() && !filled(ask).is_zero();
    let op = ArithmeticError { op: "a flip's leg" };
    let (mut actions, mut ask_paid, mut bid_live) = (0, false, bid.is_some());
    if bid_go {
        let amount = open(ask).checked_add(filled(bid)).ok_or(op)?.min(CAP);
        let fits = restable(market, pair.ask_tick, amount)?;
        let grows = fits && (ask.is_none() || stored_of(amount)? > open(ask));
        if ask.is_some() && fits && (grows || !filled(ask).is_zero()) {
            (actions, ask_paid, bid_live) = (CLAIM | AMEND, true, !open(bid).is_zero());
        } else if ask.is_none() && grows {
            (actions, bid_live) = (CLAIM | PLACE, !open(bid).is_zero());
        } else if open(bid).is_zero() {
            (actions, bid_live) = (CLAIM, false);
        }
    }
    if ask_go {
        let o = if bid_live { open(bid) } else { U256::ZERO };
        let quote = quote_down(filled(ask), pair.ask_tick)?
            .checked_add(quote_down(o, pair.bid_tick)?)
            .ok_or(op)?;
        // `_bidAmount`: past 2^256 the amount is past the cap.
        let amount = base_within(quote, pair.bid_tick).map_or(CAP, |amount| amount.min(CAP));
        let claim = if ask_paid { 0 } else { CLAIM };
        if stored_of(amount)? > o && restable(market, pair.bid_tick, amount)? {
            actions |= claim | if bid_live { AMEND } else { PLACE };
        } else if open(ask).is_zero() {
            actions |= claim;
        }
    }
    Ok(actions)
}

/// The flip of a flip-pending leg, or none when any condition of ALGORITHMS.md 7.3 fails. Batch sub-orders are never
/// flip-pending (a pair's legs are pool orders).
pub fn flip_pending(
    state: &DeploymentState,
    key: PositionKey,
) -> Result<Option<FlipJit>, DerivedError> {
    let book = state.book();
    let Some(r) = book.position(key).filter(|r| r.is_live()) else {
        return Ok(None);
    };
    // 1. a registered clone with a strategy whose policy is enabled; the clone not paused.
    let clone = r.maker;
    let Some(broker) = book.broker(clone) else {
        return Ok(None);
    };
    let Some(strategy) = broker.strategy else {
        return Ok(None);
    };
    let Some(policy) = book.strategy(strategy) else {
        return Ok(None);
    };
    if !policy.enabled || broker.paused {
        return Ok(None);
    }
    // 2. a leg of a live pair of the strategy, with unclaimed fills; O the pair's other leg.
    let Some(pair_id) = book.binding((strategy, key.0, key.1, key.2)) else {
        return Ok(None);
    };
    let Some(pair) = book.flip_pair((strategy, pair_id)) else {
        return Ok(None);
    };
    if pair_leg(state, pair, clone, r.is_bid).is_none_or(|leg| leg != r) || r.unclaimed.is_zero() {
        return Ok(None);
    }
    let other = pair_leg(state, pair, clone, !r.is_bid);
    let o = other.map_or(U256::ZERO, |leg| leg.open);
    // 3. not "nothing to flip": r or O goes on its own, and a flip that flips one leg flips the other's fills too.
    let min_eligible = policy.min_eligible_filled;
    if !(goes(r, min_eligible) || other.is_some_and(|leg| goes(leg, min_eligible))) {
        return Ok(None);
    }
    // 4. the flip grows O to a size the book rests.
    let market = book
        .market(key.0)
        .ok_or(DerivedError::UnknownMarket(key.0))?;
    let (o_pos, o_tick) = if r.is_bid {
        (pair.ask_pos, pair.ask_tick)
    } else {
        (pair.bid_pos, pair.bid_tick)
    };
    let op = ArithmeticError {
        op: "a flip's other leg",
    };
    let n = if r.is_bid {
        // r bought base: it all goes into the ask.
        Stored::of(o.checked_add(r.unclaimed).ok_or(op)?)?.amount()?
    } else {
        // r sold base: its proceeds without the maker part, and what O's open escrows, buy the largest bid.
        let quote = quote_down(r.unclaimed, r.tick)?
            .checked_add(quote_down(o, o_tick)?)
            .ok_or(op)?;
        Stored::of(base_within(quote, o_tick)?)?.amount()?
    };
    if n <= o || !meets_min_quote(n, o_tick, market.min_quote)? {
        return Ok(None);
    }
    // 5. the strategy's seat on the clone, with every action the pair's flip calls, both legs counted.
    let Some(seat) = book.delegate((clone, strategy)) else {
        return Ok(None);
    };
    let needs = flip_actions(market, pair, (r, other), min_eligible)?;
    let allowed = seat.all_markets || seat.market_permissions.get(&key.0) == Some(&true);
    if seat.retired || seat.expiry <= now(state) || seat.actions & needs != needs || !allowed {
        return Ok(None);
    }
    Ok(Some(FlipJit {
        clone,
        strategy,
        pair_id,
        pair_version: pair.version,
        is_bid: !r.is_bid,
        tick: o_tick,
        pos: o_pos,
        open: o,
        stored: n,
    }))
}

/// A flip-pending leg `r` (ALGORITHMS.md 7.3): its record, what a claim of it pays, counted as 7.1 counts claimable
/// (7.2: the maker part included, at the fee of the record's version), and the JIT order its flip shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlipPendingLeg {
    /// `r`'s position: its market, version and position.
    pub key: PositionKey,
    /// Its record's incarnation.
    pub incarnation: u32,
    /// Its side.
    pub is_bid: bool,
    /// Its unclaimed fill, base wei.
    pub unclaimed: U256,
    /// What a claim of it pays in base wei: a bid's fill; 0 for an ask.
    pub base: U256,
    /// And in quote wei: an ask's `quoteDown(unclaimed, tick)`, plus the maker part either way.
    pub quote: U256,
    /// The JIT order: on `O`'s side at `O`'s tick, `n` its `stored` and `o` its `open`, of size `n − o`.
    pub jit: FlipJit,
    /// The version the JIT order rests in: the market's current one.
    pub jit_version: VersionNo,
}

/// The flip-pending leg at `key`, or none when it is not one (ALGORITHMS.md 7.3).
pub fn flip_pending_leg(
    state: &DeploymentState,
    key: PositionKey,
) -> Result<Option<FlipPendingLeg>, DerivedError> {
    let Some(jit) = flip_pending(state, key)? else {
        return Ok(None);
    };
    let (Some(record), Some(order)) = (
        state.book().position(key),
        live_order(state, OrderKey::Pool(key)),
    ) else {
        return Ok(None);
    };
    let market = market_of(state, &order)?;
    let paid = owed(state, &order)?;
    let (base, quote) = if order.is_bid {
        (paid.proceeds, paid.part)
    } else {
        let quote = paid
            .proceeds
            .checked_add(paid.part)
            .ok_or(ArithmeticError {
                op: "a flip-pending claim",
            })?;
        (U256::ZERO, quote)
    };
    Ok(Some(FlipPendingLeg {
        key,
        incarnation: record.incarnation,
        is_bid: order.is_bid,
        unclaimed: order.unclaimed,
        base,
        quote,
        jit,
        jit_version: market.current_version,
    }))
}

/// The owner's flip-pending legs and their flips (ALGORITHMS.md 7.3), by position.
pub fn flip_pending_records(
    state: &DeploymentState,
    owner: Address,
) -> Result<Vec<(PositionKey, FlipJit)>, DerivedError> {
    let mut out = Vec::new();
    for key in state.owned(owner) {
        if let OrderKey::Pool(position) = key
            && let Some(rest) = flip_pending(state, *position)?
        {
            out.push((*position, rest));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
