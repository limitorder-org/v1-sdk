//! Checks 3 to 7 of TRANSACTIONS 5 on a router row's main call, the row's two entries alike (TRANSACTIONS 2): a `swap`,
//! or a `swapRoute` in the one shape a take with flips has (3, "Flips"; OLO_ROUTER "Flips"), a single hop with the
//! router bits FROM_PAYER, TO_RECIPIENT and FLIPS, a `keep` of 0, the market's current version and at least one flip,
//! each flip's `entry` the start of a pool entry of its list, since the router writes a position over the 4 bytes there.
//! What else a flip names is not checked, since no bound rests on it. The recipient is the one the intent names, else
//! the user, the call's flips no more than the intent allows, and a hard minOut on an output token that the SDK's own
//! list flags as taking a fee on transfer is not signed (2, "Output tokens that take a fee on transfer").

use alloy_primitives::{Address, U256};

use super::checks::{expect, k_of, tag_of, take_word, unconfirmed};
use super::{Facts, Refusal};
use crate::protocol::calls::{Call, OneTake, RouterCall};
use crate::protocol::config_word::ConfigWord;
use crate::protocol::enforce;
use crate::protocol::intent::{Amount, ConfirmedBounds, Fixed, Intent, Side};
use crate::protocol::params::{Tag, hop};
use crate::protocol::router_words::Hop;
use crate::protocol::take_list::pool_entry_offsets;

/// The router call of a router row's intent; answers the value it may carry, a native input's `amountIn`.
pub(super) fn take(
    intent: &Intent,
    bounds: &ConfirmedBounds,
    facts: &Facts,
    call: &Call,
    (fok, side, amount): (bool, Side, Amount),
) -> Result<U256, Refusal> {
    let t = one_take(call)?;
    let fixed = Fixed::of(side, amount);
    k_of(ConfigWord::decode(t.c).key(), facts)?;
    let version = bounds.version.ok_or(unconfirmed("version"))?;
    tag_of(Tag::of_config(t.c), version, facts)?;
    take_word(t.take, fixed, fok, 0)?;
    expect(t.take.tag.is_none(), "take word")?;
    match t.hop {
        None => expect(t.take.router == 0, "take word")?,
        Some(hop) => flips(intent, facts, hop)?,
    }
    // BACKEND_API 3.5: on the router, an exact output's amountOut at least its target, a quote buy's amountIn at most
    // its quote.
    let (amount_in, amount_out) = (t.amounts.amount_in, t.amounts.amount_out);
    let in_the_request = match fixed {
        Fixed::BaseOut(x) | Fixed::QuoteOut(x) => amount_out >= x,
        Fixed::QuoteIn(q) => amount_in <= q,
        Fixed::BaseIn(_) => true,
    };
    if !in_the_request {
        return Err(Refusal::Bound { which: "amounts" });
    }
    destination(intent, bounds, facts, &t)?;
    Ok(if intent.native_in {
        amount_in
    } else {
        U256::ZERO
    })
}

/// The one take of the call, a permit entry and a route of any other number of hops refused.
fn one_take(call: &Call) -> Result<OneTake<'_>, Refusal> {
    match call {
        Call::Router(RouterCall::SwapWithPermit(..) | RouterCall::SwapRouteWithPermit { .. }) => {
            Err(Refusal::PermitEntry)
        }
        Call::Router(router) => router.one_take().ok_or(Refusal::Entry("swapRoute")),
        Call::Book(_) | Call::Broker(_) | Call::Strategy(_) | Call::Approve { .. } => {
            Err(Refusal::Entry("not a router swap"))
        }
    }
}

/// Check 5's shape of a route: one hop, which `one_take` found, that pays, delivers, keeps nothing and flips.
fn flips(intent: &Intent, facts: &Facts, hop: &Hop) -> Result<(), Refusal> {
    let bits = hop::FROM_PAYER | hop::TO_RECIPIENT | hop::FLIPS;
    expect(hop.take.router == bits, "take word")?;
    expect(hop.keep.is_zero(), "keep")?;
    // The router flips in a hop of the market's current version alone.
    expect(Tag::of_config(hop.c) == facts.market.current, "version")?;
    expect(!hop.flips.is_empty(), "flips")?;
    expect(
        intent
            .max_flips
            .is_none_or(|most| hop.flips.len() <= usize::from(most)),
        "maxFlips",
    )?;
    let starts = pool_entry_offsets(&hop.list).map_err(|_| Refusal::Entry("a take list"))?;
    expect(
        hop.flips
            .iter()
            .all(|f| starts.binary_search(&usize::from(f.entry)).is_ok()),
        "flip entry",
    )
}

/// Check 7, the deadline's own check (check 6 holds it to the user's) and what native ETH and a fee on transfer ask of
/// the tokens.
fn destination(
    intent: &Intent,
    bounds: &ConfirmedBounds,
    facts: &Facts,
    t: &OneTake<'_>,
) -> Result<(), Refusal> {
    // 0 is the sender, `from` (check 1), so an intent that names the zero address is met by no call.
    let recipient = if t.dest.recipient == Address::ZERO {
        intent.from
    } else {
        t.dest.recipient
    };
    if recipient != intent.recipient.unwrap_or(intent.from) {
        return Err(Refusal::Recipient);
    }
    let (input, output) = if t.take.buy_base {
        (facts.market.quote, facts.market.base)
    } else {
        (facts.market.base, facts.market.quote)
    };
    if t.dest.unwrap != intent.native_out || (t.dest.unwrap && Some(output) != facts.weth) {
        return Err(Refusal::Unwrap);
    }
    if t.dest.deadline <= facts.now {
        return Err(Refusal::Bound { which: "deadline" });
    }
    if bounds
        .min_out
        .is_some_and(|m| enforce::fee_on_transfer_refuses(output, m, &facts.fee_on_transfer))
    {
        return Err(Refusal::Bound { which: "minOut" });
    }
    if intent.native_in && Some(input) != facts.weth {
        return Err(Refusal::Unverifiable("native input"));
    }
    Ok(())
}
