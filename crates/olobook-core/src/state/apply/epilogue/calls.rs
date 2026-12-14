//! A book log as the transaction epilogue reads it (EVENTS.md 7.3, "Pre- and post-settle logs" and "A multicall TAKE
//! op"; 7.4, "Can move" and "caller").

use alloy_primitives::{Address, U256};

use crate::protocol::events::{BookEvent, Take};
use crate::protocol::ids::MarketId;
use crate::state::apply::context::{BookCall, LogAt, Moves, Settle};
use crate::state::deployment::DeploymentState;
use crate::state::error::ApplyError;

/// A market's base and quote addresses.
fn tokens(state: &DeploymentState, market: MarketId) -> Option<(Address, Address)> {
    let market = state.book().market(market)?;
    let base = state.book().token(market.base_id)?.address;
    let quote = state.book().token(market.quote_id)?.address;
    Some((base, quote))
}

/// The market's tokens, moved into the book, out of it, or either.
fn market(state: &DeploymentState, market_id: MarketId, into: bool, out: bool) -> Moves {
    tokens(state, market_id).map_or(Moves::Nothing, |(base, quote)| Moves::Market {
        base,
        quote,
        into,
        out,
    })
}

/// What a take moves (EVENTS.md 7.3): a buy pays quote + fee and gets base; a sell pays base and gets quote − fee.
fn take_moves(state: &DeploymentState, at: &LogAt, e: &Take) -> Result<Moves, ApplyError> {
    let (base, quote) =
        tokens(state, e.market_id).ok_or(at.state("a take's market without its tokens"))?;
    let overflow = || at.state("a take's paid or got amount");
    Ok(if e.buy_base {
        Moves::Take {
            input: quote,
            output: base,
            paid: e.quote.checked_add(e.fee).ok_or_else(overflow)?,
            got: e.base_amount,
        }
    } else {
        Moves::Take {
            input: base,
            output: quote,
            paid: e.base_amount,
            got: e.quote.checked_sub(e.fee).ok_or_else(overflow)?,
        }
    })
}

/// The book call a log was, from the state after it was applied.
pub(crate) fn book_call(
    state: &DeploymentState,
    at: &LogAt,
    event: &BookEvent,
) -> Result<BookCall, ApplyError> {
    let deferrable = matches!(event, BookEvent::Placed(_) | BookEvent::Take(_));
    let call = |settle, caller: Option<Address>, moves| BookCall {
        log_index: at.ordinal.log_index,
        settle,
        deferrable,
        caller,
        moves,
    };
    Ok(match event {
        BookEvent::Placed(e) => call(
            Settle::Pre,
            Some(e.maker),
            market(state, e.word.market_id, true, false),
        ),
        BookEvent::Claimed(e) => call(
            Settle::Post,
            Some(e.maker),
            market(state, e.word.market_id, false, true),
        ),
        BookEvent::Cancelled(e) => call(
            Settle::Post,
            Some(e.maker),
            market(state, e.word.market_id, false, true),
        ),
        BookEvent::Modified(e) => call(
            Settle::Post,
            Some(e.maker),
            market(state, e.word.market_id, true, true),
        ),
        BookEvent::BatchUpdated(e) => call(
            Settle::Post,
            Some(e.maker),
            market(state, e.packed.market_id, true, true),
        ),
        BookEvent::Ops(e) => call(Settle::Post, Some(e.maker), Moves::Any),
        BookEvent::Take(e) => call(Settle::Pre, Some(e.taker), take_moves(state, at, e)?),
        BookEvent::Deposit(e) => call(
            Settle::Pre,
            Some(e.user),
            Moves::Deposit {
                token: e.token,
                user: e.user,
                amount: e.amount,
            },
        ),
        BookEvent::Withdraw(e) => call(
            Settle::Pre,
            Some(e.user),
            Moves::Out {
                token: e.token,
                to: e.to,
                amount: e.amount,
            },
        ),
        BookEvent::FeesCollected(e) => call(
            Settle::Pre,
            None,
            Moves::Out {
                token: e.token,
                to: e.to,
                amount: e.amount,
            },
        ),
        BookEvent::MarketListed(_)
        | BookEvent::ProprietaryMarketListed(_)
        | BookEvent::ProprietaryListerSet(_)
        | BookEvent::MarketConfigSet(_)
        | BookEvent::PoolWarmed(_)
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
        | BookEvent::OwnerSet(_) => call(Settle::None, None, Moves::Nothing),
    })
}

/// A Take's amounts as the router moved them: `paid` of the input token, `got` of the output token.
pub(crate) fn take_amounts(call: &BookCall) -> Option<(Address, Address, U256, U256)> {
    match call.moves {
        Moves::Take {
            input,
            output,
            paid,
            got,
        } => Some((input, output, paid, got)),
        Moves::Nothing
        | Moves::Market { .. }
        | Moves::Deposit { .. }
        | Moves::Out { .. }
        | Moves::Any => None,
    }
}
