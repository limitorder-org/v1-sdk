//! TRANSACTIONS 5, the checks before signing: a build response accepted whole or not at all (its shape: for each token
//! the main pulls from the wallet, `[approve_reset?, approve]`, base before quote, then the main; TRANSACTIONS 4,
//! BACKEND_API 3.6), then every transaction checked against the user's intent and confirmed bounds and the SDK's own
//! facts, never values from the response: chain and sender (1), target (2), value (3), entry (4), parameters (5),
//! bounds recomputed from calldata (6), recipient (7), approvals (8). A check the SDK cannot make is a refusal, as is a
//! form these checks do not know. v1 builds and signs no permit entry (`swapWithPermit`, `swapRouteWithPermit`:
//! [`Refusal::PermitEntry`]; TRANSACTIONS 5, check 8) and no `swapRoute` but one hop with flips (check 5). A swap build
//! (BACKEND_API 3.7), whose bounds no user confirmed, is not signed: its take's amount of 0 fails check 6. Simulation
//! (9) and the confirmation's state are the SDK's. The facts the SDK reads for itself on its RPC provider are
//! [`Facts`]: the market's K and current tag (`configOf`), its tokens' addresses (`tokenAddr`), a clone's code and
//! owner, for an amend the order's side (`orderOf`, or the side bit of `batchOf`), for a ladder the slot's live
//! sub-orders (`batchOf`), and an older version's tag, proved by its storage: the book keys a version's positions and
//! slots by its whole C (v1-core `OloSlots.orderSlot`, `batchSlot`), so a C whose `orderWord` or `batchOf` reads
//! non-zero at the position or slot the main names ([`tag_claim`]) is that version's own. A tag no read proves is
//! refused, and no bound or need comes from a tag the SDK did not verify. The SDK's own configuration adds the output
//! tokens its caller knows to take a fee on transfer, empty unless the caller gives them (TRANSACTIONS 5).

mod account;
mod approvals;
mod checks;
mod claims;
mod router;

pub use claims::{Probe, tag_claim};

use alloy_primitives::{Address, U256};
use std::collections::BTreeSet;
use thiserror::Error;

use crate::protocol::calls::{Call, CallError, Target, decode_call};
use crate::protocol::ids::{MarketId, TokenId};
use crate::protocol::intent::{ConfirmedBounds, Illegal, Intent};
use crate::protocol::params::Tag;

/// A transaction's role in a build response (BACKEND_API 3.6).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TxKind {
    /// `approve(spender, 0)` before an approval.
    ApproveReset,
    /// `approve(spender, amount)`.
    Approve,
    /// The main transaction.
    Main,
}

/// An unsigned transaction of a response.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnsignedTx {
    /// Its role.
    pub kind: TxKind,
    /// `chainId`.
    pub chain_id: u64,
    /// `from`.
    pub from: Address,
    /// `to`.
    pub to: Address,
    /// `value`.
    pub value: U256,
    /// `data`.
    pub data: Vec<u8>,
}

/// The market as the SDK read it for itself (TRANSACTIONS 5: `configOf(marketId)`, `tokenAddr(id)`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MarketFacts {
    /// The market.
    pub id: MarketId,
    /// Its K.
    pub k: U256,
    /// Its base token's id.
    pub base: TokenId,
    /// Its quote token's id.
    pub quote: TokenId,
    /// The base token's address.
    pub base_address: Address,
    /// The quote token's address.
    pub quote_address: Address,
    /// The current version's tag.
    pub current: Tag,
}

/// The user's clone as the SDK read it (TRANSACTIONS 5, check 2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CloneFacts {
    /// The clone.
    pub address: Address,
    /// Its code is the configured BrokerFactory's clone of the factory's `implementation()`.
    pub factory_clone: bool,
    /// Its `owner()`.
    pub owner: Address,
}

/// What the SDK holds or reads for itself (TRANSACTIONS 5: "the SDK's own configuration").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Facts {
    /// The configured chain.
    pub chain_id: u64,
    /// The configured book.
    pub book: Address,
    /// The configured router.
    pub router: Address,
    /// WETH's registry id, when the router has one.
    pub weth: Option<TokenId>,
    /// The market; all zero for a deposit or a withdrawal, which names none and whose checks read none.
    pub market: MarketFacts,
    /// The user's clone, when the intent goes through one.
    pub clone: Option<CloneFacts>,
    /// For an amend, the order's side as read on chain (`orderOf`, or the side bit of `batchOf`).
    pub order_side: Option<bool>,
    /// For a ladder, the slot's sub-orders with open units in the current version, one bit an index (`batchOf`).
    pub live_mask: Option<u8>,
    /// An older version's tag the SDK proved on chain by its storage ([`tag_claim`]).
    pub older: Option<Tag>,
    /// The SDK's clock (unix seconds).
    pub now: u64,
    /// The output tokens the SDK's caller knows to take a fee on transfer (TRANSACTIONS 2, 5), by registry id: a hard
    /// minOut on one is refused. Empty unless the caller gives one, so the check is as good as the caller's list.
    pub fee_on_transfer: BTreeSet<TokenId>,
}

/// An approval a main transaction needs: of `token`, to `spender`, at most `amount`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Need {
    /// The token's address.
    pub token: Address,
    /// The spender.
    pub spender: Address,
    /// The most the entry pulls.
    pub amount: U256,
}

/// A response that passed every check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Verified {
    /// The main call, decoded.
    pub main: Call,
    /// What the main pulls from the wallet, per token.
    pub needs: Vec<Need>,
}

/// Why the SDK does not sign. New refusals may come in a minor version: a caller's match keeps an arm for others.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum Refusal {
    /// The response's shape is not `[(approve_reset?, approve) per token, main]`, a token twice, or its groups out of
    /// order.
    #[error("shape: {0}")]
    Shape(&'static str),
    /// Check 1: another chain.
    #[error("tx {index}: chain id")]
    Chain {
        /// The transaction.
        index: usize,
    },
    /// Check 1: another sender.
    #[error("tx {index}: from")]
    Sender {
        /// The transaction.
        index: usize,
    },
    /// Check 2: a target the intent does not allow.
    #[error("tx {index}: target")]
    Target {
        /// The transaction.
        index: usize,
    },
    /// Check 3: a value other than 0, or than a native swap's amountIn.
    #[error("tx {index}: value")]
    Value {
        /// The transaction.
        index: usize,
    },
    /// Calldata that is no call of its target.
    #[error("tx {index}: {error}")]
    Decode {
        /// The transaction.
        index: usize,
        /// Why.
        error: CallError,
    },
    /// Check 4: an entry the intent's row does not allow.
    #[error("entry: {0}")]
    Entry(&'static str),
    /// Check 4: a permit entry (v1 builds and signs none).
    #[error("a permit entry")]
    PermitEntry,
    /// Check 5: a parameter that is not the intent's, in the main call. No call v1 signs nests an operation: check 4
    /// refuses a `multicall` and a clone's `runBulk` (TRANSACTIONS 5), so `nested` is always none.
    #[error("parameter {field}")]
    Param {
        /// The parameter.
        field: &'static str,
        /// The nested operation's index.
        nested: Option<usize>,
    },
    /// Check 6: a bound recomputed from the calldata past the confirmed one.
    #[error("bound {which}")]
    Bound {
        /// The bound.
        which: &'static str,
    },
    /// Check 6: a bound the user did not confirm.
    #[error("{bound} was not confirmed")]
    Unconfirmed {
        /// The bound.
        bound: &'static str,
    },
    /// Check 7: a recipient other than the one the intent names, the user (or 0) without one.
    #[error("recipient")]
    Recipient,
    /// Check 7: an unwrap bit other than the user asked.
    #[error("unwrap")]
    Unwrap,
    /// Check 8: an approval's target, spender or amount.
    #[error("approval: {0}")]
    Approval(&'static str),
    /// A check the SDK cannot make with what it holds (TRANSACTIONS 5): it does not sign.
    #[error("cannot check {0}")]
    Unverifiable(&'static str),
    /// An intent no row allows.
    #[error(transparent)]
    Illegal(#[from] Illegal),
}

/// The main transaction's target kind (check 2): the book, the router, or the user's clone of the configured
/// factory's implementation, owned by `from`.
fn target_of(
    index: usize,
    tx: &UnsignedTx,
    intent: &Intent,
    facts: &Facts,
) -> Result<Target, Refusal> {
    if tx.to == facts.book {
        return Ok(Target::Book);
    }
    if tx.to == facts.router {
        return Ok(Target::Router);
    }
    match (intent.via, facts.clone) {
        (Some(via), Some(clone)) if tx.to == via && clone.address == via => {
            if clone.factory_clone && clone.owner == intent.from {
                Ok(Target::Broker)
            } else {
                Err(Refusal::Target { index })
            }
        }
        _ => Err(Refusal::Target { index }),
    }
}

/// TRANSACTIONS 5 on a build response.
pub fn verify_response(
    intent: &Intent,
    bounds: &ConfirmedBounds,
    facts: &Facts,
    txs: &[UnsignedTx],
) -> Result<Verified, Refusal> {
    approvals::shape(txs)?;
    for (index, tx) in txs.iter().enumerate() {
        if tx.chain_id != facts.chain_id || intent.chain_id != facts.chain_id {
            return Err(Refusal::Chain { index });
        }
        if tx.from != intent.from {
            return Err(Refusal::Sender { index });
        }
    }
    // The shape holds a main: at least one transaction.
    let main_index = txs.len().saturating_sub(1);
    let main = txs.last().ok_or(Refusal::Shape("no main"))?;
    let target = target_of(main_index, main, intent, facts)?;
    let call = decode_call(target, &main.data).map_err(|error| Refusal::Decode {
        index: main_index,
        error,
    })?;
    let checked = checks::main(intent, bounds, facts, main, &call)?;
    if main.value != checked.value {
        return Err(Refusal::Value { index: main_index });
    }
    let needs: Vec<Need> = checked
        .pays
        .iter()
        .map(|(token, amount)| Need {
            token: *token,
            spender: main.to,
            amount: *amount,
        })
        .collect();
    approvals::approvals(intent, facts, txs, &needs)?;
    Ok(Verified { main: call, needs })
}

#[cfg(test)]
mod tests;
