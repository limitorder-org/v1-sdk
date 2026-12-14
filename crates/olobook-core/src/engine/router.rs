//! The router replayed exactly on the view (OLO_ROUTER "Interface", "Takes", "Routes", "Flips", "How an SDK builds a
//! swap": "Replay the router to quote"): the checks in their normative order (Expired, BadRecipient, BadValue,
//! BadUnwrap, each take's BadHop for its tokens, its mode and tag bits and the auto rule, its flips, the take,
//! HopOverspent; a route's last hop's BadHop, SameToken; the delivery's BadUnwrap, InsufficientOutput), each take
//! walked as the book walks it, a route's holdings and keeps as the router keeps them. A permit entry is replayed as
//! its swap: the permit itself is the token's (v1 builds and signs no permit entry).

use alloy_primitives::{Address, U256};
use std::collections::BTreeMap;

use crate::engine::error::TakeRefusal;
use crate::engine::flip::{FlipCall, flip};
use crate::engine::overlay::Overlay;
use crate::engine::walk::{TakeOutcome, take};
use crate::protocol::calls::{RouterCall, Swap};
use crate::protocol::config_word::ConfigWord;
use crate::protocol::ids::{Pos, TokenId};
use crate::protocol::params::{Tag, TakeParams, hop, mode};
use crate::protocol::router_words::{Amounts, Dest, Hop};
use crate::protocol::take_list::{Segment, TakeList};

/// What the router refuses a swap with (OLO_ROUTER, the errors table).
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum RouterRefusal {
    /// `Expired()`.
    #[error("Expired")]
    Expired,
    /// `NoHops()`.
    #[error("NoHops")]
    NoHops,
    /// `BadRecipient()`.
    #[error("BadRecipient")]
    BadRecipient,
    /// `BadValue()`.
    #[error("BadValue")]
    BadValue,
    /// `BadUnwrap()`.
    #[error("BadUnwrap")]
    BadUnwrap,
    /// `BadHop(i)`.
    #[error("BadHop({0})")]
    BadHop(usize),
    /// `HopOverspent(i)`.
    #[error("HopOverspent({0})")]
    HopOverspent(usize),
    /// `SameToken()`.
    #[error("SameToken")]
    SameToken,
    /// `InsufficientOutput(amountOut, minAmountOut)`.
    #[error("InsufficientOutput")]
    InsufficientOutput {
        /// What the swap delivered.
        delivered: U256,
        /// amountOut.
        min: U256,
    },
    /// A take's own revert, bubbled up.
    #[error("take {index}: {refusal}")]
    Take {
        /// The take.
        index: usize,
        /// Its refusal.
        refusal: TakeRefusal,
    },
}

/// The facts a replay needs that the calldata does not hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RouterContext {
    /// The router.
    pub router: Address,
    /// The book.
    pub book: Address,
    /// WETH's registry id, when the router has one.
    pub weth: Option<TokenId>,
    /// WETH's address.
    pub weth_address: Option<Address>,
    /// The sender (`msg.sender`).
    pub sender: Address,
    /// `msg.value`.
    pub value: U256,
    /// The block's time.
    pub now: u64,
}

/// What a swap charged and delivered (its returns), and each take on the view.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SwapOutcome {
    /// What the payer was charged, of the input token.
    pub charged: U256,
    /// What the swap delivered to the recipient.
    pub received: U256,
    /// What goes back to the sender at the end, per token (a route's leftovers past its keeps).
    pub refunds: Vec<(TokenId, U256)>,
    /// Each take, in order (none for a hop skipped with nothing to spend).
    pub takes: Vec<TakeOutcome>,
}

/// The largest take amount, 2^112 − 1.
const AMOUNT_LIMIT: U256 = U256::from_limbs([u64::MAX, (1 << 48) - 1, 0, 0]);

/// A take's input and output tokens: a buy pays quote and receives base.
fn tokens(c: U256, buy: bool) -> (TokenId, TokenId) {
    let w = ConfigWord::decode(c);
    if buy {
        (w.quote_id, w.base_id)
    } else {
        (w.base_id, w.quote_id)
    }
}

fn checks(dest: &Dest, ctx: &RouterContext, amount_in: U256) -> Result<(), RouterRefusal> {
    if ctx.now > dest.deadline {
        return Err(RouterRefusal::Expired);
    }
    let weth = ctx.weth_address.unwrap_or(ctx.book);
    if dest.recipient == ctx.router || dest.recipient == ctx.book || dest.recipient == weth {
        return Err(RouterRefusal::BadRecipient);
    }
    if !ctx.value.is_zero() && (ctx.weth.is_none() || amount_in != ctx.value) {
        return Err(RouterRefusal::BadValue);
    }
    if dest.unwrap && ctx.weth.is_none() {
        return Err(RouterRefusal::BadUnwrap);
    }
    Ok(())
}

/// A take word's checks (OLO_ROUTER "Takes"): only QUOTE and FOK among the mode bits, no tag; an auto amount
/// input-sized (an auto sell base mode, an auto buy quote mode) and below 2^112 once written.
fn take_word(take: &TakeParams, index: usize, source: U256) -> Result<TakeParams, RouterRefusal> {
    if take.mode & !(mode::QUOTE | mode::FOK) != 0 || !take.tag.is_none() {
        return Err(RouterRefusal::BadHop(index));
    }
    let mut word = *take;
    if take.amount.is_zero() {
        let quote = take.mode & mode::QUOTE != 0;
        if quote != take.buy_base || source >= AMOUNT_LIMIT.saturating_add(U256::from(1u8)) {
            return Err(RouterRefusal::BadHop(index));
        }
        word.amount = source;
    }
    Ok(word)
}

/// One take on the view, settled as the router's (WALLET | CALLBACK from the payer, nothing from its own account),
/// with the version's tag the C carries.
fn run(
    view: &mut Overlay<'_>,
    c: U256,
    word: &TakeParams,
    list: &TakeList,
    index: usize,
) -> Result<TakeOutcome, RouterRefusal> {
    let k = ConfigWord::decode(c).key();
    let p = TakeParams {
        tag: Tag::of_config(c),
        router: 0,
        ..*word
    };
    take(view, k, &p, list).map_err(|refusal| RouterRefusal::Take { index, refusal })
}

/// What a take paid (its input) and received (its output).
fn flows(t: &TakeOutcome, buy: bool) -> (U256, U256) {
    if buy {
        (t.quote_amount, t.base)
    } else {
        (t.base, t.quote_amount)
    }
}

/// `swap(c, take, amounts, dest, list)` on the view.
pub fn replay_swap(
    view: &mut Overlay<'_>,
    swap: &Swap,
    ctx: &RouterContext,
) -> Result<SwapOutcome, RouterRefusal> {
    let Amounts {
        amount_in,
        amount_out,
    } = swap.amounts;
    checks(&swap.dest, ctx, amount_in)?;
    // A swap's router bits are not read.
    let word = take_word(
        &TakeParams {
            router: 0,
            ..swap.take
        },
        0,
        amount_in,
    )?;
    let t = run(view, swap.c, &word, &swap.list, 0)?;
    let (paid, got) = flows(&t, word.buy_base);
    if paid > amount_in {
        return Err(RouterRefusal::HopOverspent(0));
    }
    let (_, out_token) = tokens(swap.c, word.buy_base);
    deliver(&swap.dest, ctx, out_token, got, amount_out)?;
    Ok(SwapOutcome {
        charged: paid,
        received: got,
        refunds: Vec::new(),
        takes: vec![t],
    })
}

fn deliver(
    dest: &Dest,
    ctx: &RouterContext,
    token: TokenId,
    got: U256,
    min: U256,
) -> Result<(), RouterRefusal> {
    if dest.unwrap && !got.is_zero() && Some(token) != ctx.weth {
        return Err(RouterRefusal::BadUnwrap);
    }
    if got < min {
        return Err(RouterRefusal::InsufficientOutput {
            delivered: got,
            min,
        });
    }
    Ok(())
}

/// A FLIPS hop's flips before its take (OLO_ROUTER "Flips"): each strategy's `flip` replayed on the view in order
/// (`engine::flip`), and its entry's position rewritten when the leg it returns is on the side the hop takes; a flip
/// that reverts or grows no leg is skipped, its entry as the list gave it.
fn flips(view: &mut Overlay<'_>, h: &Hop, list: &mut TakeList, now: u64) {
    for f in &h.flips {
        let call = FlipCall {
            strategy: f.strategy,
            pair_id: f.pair_id,
            version_tag: f.version_tag,
            probes: f.probes,
        };
        if let Ok(done) = flip(view, h.c, &call, now)
            && let Some((pos, is_bid)) = done.rest
            && is_bid != h.take.buy_base
        {
            patch(list, f.entry, pos);
        }
    }
}

/// Rewrites the position of the pool entry at byte offset `entry` of the list.
fn patch(list: &mut TakeList, entry: u16, pos: Pos) {
    let offsets = crate::protocol::take_list::pool_entry_offsets(list).unwrap_or_default();
    let Some(index) = offsets.iter().position(|o| *o == usize::from(entry)) else {
        return;
    };
    let mut seen = 0usize;
    for segment in &mut list.segments {
        if let Segment::Pool(entries) = segment {
            if let Some(e) = index.checked_sub(seen).and_then(|i| entries.get_mut(i)) {
                e.pos = pos;
                return;
            }
            // Entries of a list held in memory: the count stays below usize::MAX.
            seen = seen.saturating_add(entries.len());
        }
    }
}

/// `swapRoute(amounts, dest, hops)` on the view.
pub fn replay_route(
    view: &mut Overlay<'_>,
    amounts: Amounts,
    dest: &Dest,
    hops: &[Hop],
    ctx: &RouterContext,
) -> Result<SwapOutcome, RouterRefusal> {
    if hops.is_empty() {
        return Err(RouterRefusal::NoHops);
    }
    checks(dest, ctx, amounts.amount_in)?;
    let mut route = Route {
        left_in: amounts.amount_in,
        now: ctx.now,
        ..Route::default()
    };
    for (i, h) in hops.iter().enumerate() {
        route.hop(view, i, h)?;
    }
    // hops is not empty here.
    let last = hops.len().saturating_sub(1);
    if hops
        .last()
        .is_none_or(|h| h.take.router & hop::TO_RECIPIENT == 0)
    {
        return Err(RouterRefusal::BadHop(last));
    }
    if route.pay_token.is_some() && route.pay_token == route.out_token {
        return Err(RouterRefusal::SameToken);
    }
    let refunds = route.refunds();
    let out = route.out_token.unwrap_or_default();
    deliver(dest, ctx, out, route.delivered, amounts.amount_out)?;
    Ok(SwapOutcome {
        // left_in only falls from amount_in: no saturation.
        charged: amounts.amount_in.saturating_sub(route.left_in),
        received: route.delivered,
        refunds,
        takes: route.takes,
    })
}

/// A route's running state (OLO_ROUTER "Routes").
#[derive(Default)]
struct Route {
    /// The block's time, which a flip's seat checks.
    now: u64,
    left_in: U256,
    held: BTreeMap<TokenId, U256>,
    keeps: BTreeMap<TokenId, U256>,
    pay_token: Option<TokenId>,
    out_token: Option<TokenId>,
    delivered: U256,
    takes: Vec<TakeOutcome>,
}

impl Route {
    fn hop(&mut self, view: &mut Overlay<'_>, i: usize, h: &Hop) -> Result<(), RouterRefusal> {
        let (in_token, out_token) = tokens(h.c, h.take.buy_base);
        let from_payer = h.take.router & hop::FROM_PAYER != 0;
        let to_recipient = h.take.router & hop::TO_RECIPIENT != 0;
        if from_payer && *self.pay_token.get_or_insert(in_token) != in_token {
            return Err(RouterRefusal::BadHop(i));
        }
        if to_recipient && *self.out_token.get_or_insert(out_token) != out_token {
            return Err(RouterRefusal::BadHop(i));
        }
        let source = if from_payer {
            self.left_in
        } else {
            self.held.get(&in_token).copied().unwrap_or_default()
        };
        let word = take_word(&h.take, i, source)?;
        if h.take.amount.is_zero() && source.is_zero() {
            return Ok(());
        }
        let mut list = h.list.clone();
        if h.take.router & hop::FLIPS != 0 {
            flips(view, h, &mut list, self.now);
        }
        let t = run(view, h.c, &word, &list, i)?;
        let (paid, got) = flows(&t, word.buy_base);
        if paid > source {
            return Err(RouterRefusal::HopOverspent(i));
        }
        // paid ≤ source: the subtractions do not saturate.
        if from_payer {
            self.left_in = self.left_in.saturating_sub(paid);
        } else {
            let held = self.held.entry(in_token).or_default();
            *held = held.saturating_sub(paid);
        }
        if to_recipient {
            self.delivered = self.delivered.saturating_add(got);
        } else {
            // Holdings are amounts of one route, below 2^256 by far.
            let held = self.held.entry(out_token).or_default();
            *held = held.saturating_add(got);
            let keep = self.keeps.entry(out_token).or_default();
            *keep = (*keep).max(h.keep);
        }
        self.takes.push(t);
        Ok(())
    }

    /// What goes back to the sender: each token held past the largest keep of the hops that put it there.
    fn refunds(&self) -> Vec<(TokenId, U256)> {
        self.held
            .iter()
            .map(|(token, held)| {
                (
                    *token,
                    held.saturating_sub(self.keeps.get(token).copied().unwrap_or_default()),
                )
            })
            .filter(|(_, amount)| !amount.is_zero())
            .collect()
    }
}

/// Any router call on the view (a permit entry replayed as its swap).
pub fn replay(
    view: &mut Overlay<'_>,
    call: &RouterCall,
    ctx: &RouterContext,
) -> Result<SwapOutcome, RouterRefusal> {
    match call {
        RouterCall::Swap(swap) | RouterCall::SwapWithPermit(swap, _) => {
            replay_swap(view, swap, ctx)
        }
        RouterCall::SwapRoute {
            amounts,
            dest,
            hops,
        }
        | RouterCall::SwapRouteWithPermit {
            amounts,
            dest,
            hops,
            ..
        } => replay_route(view, *amounts, dest, hops, ctx),
    }
}

#[cfg(test)]
mod tests;
