//! The user's side of both modes (v1-indexing-service docs/ARCHITECTURE.md, "The SDK's two modes"; TRANSACTIONS
//! 1-5): a [`Client`] builds an intent's transactions, in thick mode with the engine on the state its `IndexerSource`
//! follows, adding the approvals the build needs from the allowances it reads (TRANSACTIONS 4), in thin mode by a
//! backend's build (BACKEND_API 3.6); either way it sends them through the same checks before signing
//! ([`crate::send`]). [`Taker`] quotes (BACKEND_API 3.4; OLO_INDEXING 6), [`Maker`] makes the order intents
//! (TRANSACTIONS 1), [`Router`] searches routes (OLO_ROUTER, "Routes"; thick only, BACKEND_API 3.3) and [`OrderBook`]
//! follows a market's depth (BACKEND_API 2).

mod book;
mod maker;
mod router;
mod taker;

pub use book::{DepthUpdate, OrderBook};
pub use maker::Maker;
pub use router::Router;
pub use taker::{Quote, QuoteMaker, Taker, quote_query};

use std::collections::BTreeSet;
use std::sync::Arc;

use alloy_primitives::{Address, U256};
use olobook_core::engine::build::{Build, BuildContext, build};
use olobook_core::engine::overlay::Overlay;
use olobook_core::protocol::calls::{Call, encode_call};
use olobook_core::protocol::intent::{ApprovalMode, ConfirmedBounds, Intent};
use olobook_core::protocol::verify::{TxKind, UnsignedTx};

use crate::backend::BackendSource;
use crate::confirm::Confirmation;
use crate::error::SdkError;
use crate::facts::{ChainConfig, read};
use crate::indexer::IndexerSource;
use crate::pending::PendingTxs;
use crate::rpc::{BlockRef, Rpc};
use crate::send::{Outcome, send};
use crate::signer::Signer;

/// Where builds come from.
pub enum Mode {
    /// Thick: the engine on the state an `IndexerSource` follows.
    Thick {
        /// The followed state.
        source: Arc<IndexerSource>,
        /// The engine's context (the configured contracts, the seed of position draws).
        ctx: BuildContext,
        /// Tokens that refuse to change a non-zero allowance: an `approve(spender, 0)` goes before their approve
        /// (TRANSACTIONS 4, "Reset first").
        approve_reset: BTreeSet<Address>,
    },
    /// Thin: a backend's builds.
    Thin {
        /// The backend.
        backend: BackendSource,
    },
}

/// A client: a mode, the SDK's own node, its configuration of the chain, and the transactions it signed.
pub struct Client {
    mode: Mode,
    rpc: Rpc,
    config: ChainConfig,
    pending: PendingTxs,
}

impl Client {
    /// A client of `mode` on `rpc` for the chain `config` describes.
    pub fn new(mode: Mode, rpc: Rpc, config: ChainConfig) -> Self {
        Self {
            mode,
            rpc,
            config,
            pending: PendingTxs::new(),
        }
    }

    /// The transactions this client signed and follows (BACKEND_API 4.1).
    pub fn pending(&self) -> &PendingTxs {
        &self.pending
    }

    /// The mode.
    pub fn mode(&self) -> &Mode {
        &self.mode
    }

    /// The SDK's own node.
    pub fn rpc(&self) -> &Rpc {
        &self.rpc
    }

    /// The configuration of the chain.
    pub fn config(&self) -> &ChainConfig {
        &self.config
    }

    /// A taker.
    pub fn taker(&self) -> Taker<'_> {
        Taker::new(self)
    }

    /// A maker.
    pub fn maker(&self) -> Maker<'_> {
        Maker::new(self)
    }

    /// A router (thick mode only, BACKEND_API 3.3).
    pub fn router(&self) -> Result<Router<'_>, SdkError> {
        Router::new(self)
    }

    /// An intent's transactions under the bounds the user confirmed: `[approve_reset?, approve?]` for each token the
    /// main pulls from the wallet, base first, then the main (TRANSACTIONS 4; BACKEND_API 3.6).
    pub async fn prepare(
        &self,
        intent: &Intent,
        bounds: &ConfirmedBounds,
    ) -> Result<Vec<UnsignedTx>, SdkError> {
        match &self.mode {
            Mode::Thick {
                source,
                ctx,
                approve_reset,
            } => {
                let built = build_thick(source, intent, bounds, ctx)?;
                transactions(&self.rpc, source, intent, &built, approve_reset).await
            }
            Mode::Thin { backend } => backend
                .build(intent, bounds)
                .await?
                .transactions
                .ok_or(SdkError::MissingFact("a build without transactions")),
        }
    }

    /// Reads the facts on the SDK's own node at its latest block, then checks, simulates, reserves, signs and sends
    /// (TRANSACTIONS 5): the approvals alone when the response has any, else the main.
    pub async fn submit<S: Signer>(
        &self,
        signer: &S,
        confirmation: &Confirmation,
        txs: &[UnsignedTx],
    ) -> Result<Outcome, SdkError> {
        let (_, _, now) = self.rpc.latest().await?;
        let facts = read(
            &self.rpc,
            &self.config,
            &confirmation.intent,
            txs,
            BlockRef::Latest,
            now,
        )
        .await?;
        send(&self.rpc, signer, confirmation, &facts, txs, &self.pending).await
    }
}

/// A thick build: the engine's on the followed state.
pub fn build_thick(
    source: &IndexerSource,
    intent: &Intent,
    bounds: &ConfirmedBounds,
    ctx: &BuildContext,
) -> Result<Build, SdkError> {
    source
        .read(|state| build(&Overlay::new(state), intent, bounds, ctx))?
        .map_err(SdkError::from)
}

/// A token the main pulls from the wallet, as the approvals before it see it: its address, the spender, the need, the
/// allowance read, whether it is the market's base token and whether it must be reset first (TRANSACTIONS 4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pulled {
    /// The token's address.
    pub token: Address,
    /// The spender: the main's target.
    pub spender: Address,
    /// The need: what the main pulls at most.
    pub need: U256,
    /// The allowance the user's wallet gives the spender now.
    pub allowance: U256,
    /// The market's base token (its group goes first).
    pub base: bool,
    /// A token of the approve_reset list.
    pub reset: bool,
}

/// A build's response (TRANSACTIONS 4; BACKEND_API 3.6): for each token the main pulls from the wallet whose allowance
/// is below its need, `[approve_reset?, approve]`, the base token's first; then the main. An approve is exactly the
/// need, or all ones when the user asked for unlimited; a token whose allowance covers its need has no group.
pub fn with_approvals(
    intent: &Intent,
    pulled: &[Pulled],
    main: UnsignedTx,
) -> Result<Vec<UnsignedTx>, SdkError> {
    let mut ordered: Vec<&Pulled> = pulled.iter().collect();
    ordered.sort_by_key(|p| !p.base);
    let mut txs = Vec::new();
    for p in ordered {
        if p.allowance >= p.need {
            continue;
        }
        let amount = if intent.approval == ApprovalMode::Unlimited {
            U256::MAX
        } else {
            p.need
        };
        if p.reset {
            txs.push(approve(
                intent,
                p.token,
                p.spender,
                U256::ZERO,
                TxKind::ApproveReset,
            )?);
        }
        txs.push(approve(
            intent,
            p.token,
            p.spender,
            amount,
            TxKind::Approve,
        )?);
    }
    txs.push(main);
    Ok(txs)
}

/// A token of `market` as the followed state holds it: its address, and whether it is the market's base token.
pub fn token_of(
    state: &olobook_core::state::DeploymentState,
    market: olobook_core::protocol::ids::MarketId,
    token: olobook_core::protocol::ids::TokenId,
) -> Option<(Address, bool)> {
    let book = state.book();
    // A deposit's or a withdrawal's market is none: its one token is no market's base.
    let base = book.market(market).is_some_and(|m| m.base_id == token);
    book.token(token).map(|t| (t.address, base))
}

/// A thick build's response: the tokens' addresses and base from the followed state, the allowances read on the
/// SDK's node, then [`with_approvals`].
pub async fn transactions(
    rpc: &Rpc,
    source: &IndexerSource,
    intent: &Intent,
    built: &Build,
    approve_reset: &BTreeSet<Address>,
) -> Result<Vec<UnsignedTx>, SdkError> {
    let mut pulled = Vec::new();
    for need in &built.needs {
        let (token, base) = source
            .read(|state| token_of(state, intent.market, need.token))?
            .ok_or(SdkError::MissingFact("an unknown token"))?;
        let allowance = rpc
            .allowance(token, intent.from, need.spender, BlockRef::Latest)
            .await?;
        pulled.push(Pulled {
            token,
            spender: need.spender,
            need: need.amount,
            allowance,
            base,
            reset: approve_reset.contains(&token),
        });
    }
    let data = encode_call(&built.main).map_err(|_| SdkError::MissingFact("calldata"))?;
    let main = UnsignedTx {
        kind: TxKind::Main,
        chain_id: intent.chain_id,
        from: intent.from,
        to: built.to,
        value: built.value,
        data,
    };
    with_approvals(intent, &pulled, main)
}

fn approve(
    intent: &Intent,
    token: Address,
    spender: Address,
    amount: U256,
    kind: TxKind,
) -> Result<UnsignedTx, SdkError> {
    let data = encode_call(&Call::Approve { spender, amount })
        .map_err(|_| SdkError::MissingFact("approve"))?;
    Ok(UnsignedTx {
        kind,
        chain_id: intent.chain_id,
        from: intent.from,
        to: token,
        value: U256::ZERO,
        data,
    })
}

#[cfg(test)]
mod tests;
