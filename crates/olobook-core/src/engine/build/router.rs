//! Builds that go through the router: what a router row's take and a swap's both do with a take once it is quoted
//! (TRANSACTIONS 2, the router rows; 3, "Recipient", "Flips"). A take with flips is a `swapRoute` of one hop, `FROM_PAYER
//! | TO_RECIPIENT | FLIPS` with a keep of 0, that carries the take and the list `swap` would; any other is `swap`. A
//! router row's bounds are the user's: `amountIn` at most `maxIn`, `amountOut` at least `minOut` and an exact output's
//! target, the deadline in `dest`; native ETH goes in by value and out by UNWRAP_OUT; a hard minOut on a fee-on-transfer
//! output is refused.

use alloy_primitives::{Address, U256};

use super::{
    BuildContext, BuildError, Picking, Planned, missing, take_quote, tokens, unenforceable,
};
use crate::engine::error::EngineError;
use crate::engine::estimate::EstimatedTake;
use crate::engine::jit::flips_of;
use crate::engine::overlay::Overlay;
use crate::engine::quote::TakeQuote;
use crate::protocol::calls::{Call, RouterCall, Swap};
use crate::protocol::enforce;
use crate::protocol::ids::{MarketId, TokenId};
use crate::protocol::intent::{Amount, ConfirmedBounds, Exact, Fixed, Illegal, Intent, Side};
use crate::protocol::params::{Tag, TakeParams, hop};
use crate::protocol::router_words::{Amounts, Dest, Hop};

/// The recipient a router call of `from` names for the one its request does (TRANSACTIONS 3, "Recipient"): 0, the
/// sender, for the sender itself or none. An address the router refuses (OLO_ROUTER, `BadRecipient`: the router, the
/// book, its WETH) is refused here, and so is the zero address, which the router would read as the sender.
pub(crate) fn recipient(
    view: &Overlay<'_>,
    ctx: &BuildContext,
    from: Address,
    named: Option<Address>,
) -> Result<Address, BuildError> {
    let Some(to) = named else {
        return Ok(Address::ZERO);
    };
    if [Address::ZERO, ctx.router, ctx.book].contains(&to) || Some(to) == weth_address(view, ctx) {
        return Err(BuildError::Illegal(Illegal {
            parameter: "recipient",
        }));
    }
    Ok(if to == from { Address::ZERO } else { to })
}

/// The router's call of a take of `market` (TRANSACTIONS 3, "Flips"): `swapRoute` of one hop when it carries flips,
/// else `swap`.
pub(crate) fn call_of(
    view: &Overlay<'_>,
    market: MarketId,
    take: &TakeQuote,
    amounts: Amounts,
    dest: Dest,
) -> Result<RouterCall, BuildError> {
    let c = view
        .config_word((market, take.version))
        .ok_or(EngineError::UnknownVersion(market, take.version))?;
    // The router writes the version's tag itself.
    let params = TakeParams {
        tag: Tag::default(),
        ..take.params
    };
    let list = take.list.clone();
    if take.flips.is_empty() {
        return Ok(RouterCall::Swap(Swap {
            c,
            take: params,
            amounts,
            dest,
            list,
        }));
    }
    let flips = flips_of(&list, &take.flips)?;
    Ok(RouterCall::SwapRoute {
        amounts,
        dest,
        hops: vec![Hop {
            c,
            take: TakeParams {
                router: hop::FROM_PAYER | hop::TO_RECIPIENT | hop::FLIPS,
                ..params
            },
            keep: U256::ZERO,
            list,
            flips,
        }],
    })
}

/// A router call of a take planned: native ETH in is its value, and `estimated` has the call's gas and flips.
pub(crate) fn planned(
    ctx: &BuildContext,
    call: RouterCall,
    estimated: EstimatedTake,
    native: Option<U256>,
) -> Planned {
    Planned {
        value: native.unwrap_or_default(),
        ..Planned::taking(Call::Router(call), ctx.router, estimated)
    }
}

/// The address of the router's WETH, when it has one.
pub(crate) fn weth_address(view: &Overlay<'_>, ctx: &BuildContext) -> Option<Address> {
    let weth = view.state().book().token(ctx.weth?)?;
    Some(weth.address)
}

/// Whether native ETH can stand for the token a call pays or delivers: only for the router's WETH.
pub(crate) fn is_weth(ctx: &BuildContext, token: TokenId) -> bool {
    ctx.weth == Some(token)
}

pub(super) type TakeShape = (Exact, bool, Side, Amount);

/// The router row's take (TRANSACTIONS 2, the first two rows), refused when on the view itself the router would revert
/// it: a take that pays more than `amountIn` or gives less than `amountOut` misses the user's bound there.
pub(super) fn take(
    view: &Overlay<'_>,
    intent: &Intent,
    bounds: &ConfirmedBounds,
    ctx: &BuildContext,
    (exact, fok, side, amount): TakeShape,
    picking: Picking,
) -> Result<Planned, BuildError> {
    let recipient = recipient(view, ctx, intent.from, intent.recipient)?;
    let max_in = bounds.max_in.ok_or(missing("maxIn"))?;
    let min_out = bounds.min_out.ok_or(missing("minOut"))?;
    let fixed = Fixed::of(side, amount);
    let (base, quote) = tokens(view, intent.market)?;
    let (token_in, token_out) = if fixed.buy() {
        (quote, base)
    } else {
        (base, quote)
    };
    if enforce::fee_on_transfer_refuses(token_out, min_out, &ctx.fee_on_transfer) {
        return Err(unenforceable("minOut"));
    }
    // Native ETH stands for WETH alone (BACKEND_API 3.6, `nativeIn` and `nativeOut`).
    let native = [
        ("nativeIn", intent.native_in, token_in),
        ("nativeOut", intent.native_out, token_out),
    ];
    if let Some((parameter, ..)) = native
        .into_iter()
        .find(|(_, asked, token)| *asked && !is_weth(ctx, *token))
    {
        return Err(BuildError::Illegal(Illegal { parameter }));
    }
    let q = take_quote(view, intent, bounds, ctx, (fixed, fok), picking)?;
    let amounts = Amounts {
        amount_in: match exact {
            Exact::In => q.params.amount,
            // The word holds 128 bits: a looser bound than that is held as tightly.
            Exact::Out => max_in.min(U256::from(u128::MAX)),
        },
        amount_out: match fixed {
            Fixed::BaseOut(x) | Fixed::QuoteOut(x) => x.max(min_out),
            Fixed::BaseIn(_) | Fixed::QuoteIn(_) => min_out,
        },
    };
    let (pays, gives) = q.amounts();
    if pays > amounts.amount_in {
        return Err(unenforceable("maxIn"));
    }
    if gives < amounts.amount_out {
        return Err(unenforceable("minOut"));
    }
    let dest = Dest {
        recipient,
        deadline: bounds.deadline.unwrap_or(u64::MAX),
        unwrap: intent.native_out,
    };
    let call = call_of(view, intent.market, &q, amounts, dest)?;
    let native = intent.native_in.then_some(amounts.amount_in);
    let estimated = q.estimated(view, intent.market, true)?;
    Ok(planned(ctx, call, estimated, native))
}
