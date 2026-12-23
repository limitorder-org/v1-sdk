//! The facts the checks before signing read for themselves (TRANSACTIONS 5: a thin SDK needs an RPC provider, and does
//! not sign without it): the market's K and current tag (`configOf`), its tokens' addresses (`tokenAddr`), the user's
//! clone (its code the configured factory's clone of `implementation()`, its `owner()`), an amend's order side
//! (`orderOf`, or the side bit of `batchOf`), for an amend of a pool order through a clone what the clone's
//! FlipStrategy says of its position (`strategyOf`, `legPairOf`, `pairOf`), a ladder slot's live sub-orders
//! (`batchOf`), an older version's tag proved by the book's storage under it (`orderWord`, `batchOf`), and the SDK's
//! clock. A fact the node does not give is none, and the checks then refuse. A thick client's configuration of the
//! chain comes from the deployment its source follows and the router's `weth()` (IS API 2.1; OLO_ROUTER).

use alloy_primitives::{Address, U256};
use std::collections::BTreeSet;

use olobook_core::protocol::batch_word::MainWord;
use olobook_core::protocol::calls::{Call, Target, decode_call};
use olobook_core::protocol::config_word::ConfigWord;
use olobook_core::protocol::ids::{Pos, Tick, TokenId};
use olobook_core::protocol::intent::{Action, Intent, OrderRef};
use olobook_core::protocol::params::{Tag, config_of};
use olobook_core::protocol::verify::{
    CloneFacts, Facts, HostingFacts, MarketFacts, PairFacts, Probe, UnsignedTx, tag_claim,
};

use crate::error::SdkError;
use crate::indexer::IndexerSource;
use crate::rpc::{BlockRef, Rpc, clone_code};

/// The SDK's configuration of a chain (TRANSACTIONS 5, "the SDK's own configuration").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChainConfig {
    /// The chain.
    pub chain_id: u64,
    /// The book.
    pub book: Address,
    /// The router.
    pub router: Address,
    /// The Broker factory.
    pub broker_factory: Option<Address>,
    /// The FlipStrategyFactory, whose strategies are the only ones an amend of a Flip to Make leg is signed for.
    /// Without one a leg cannot be told from another order, so [`read`] refuses every amend of a pool order through a
    /// clone (TRANSACTIONS 5, check 2): a caller who makes them sets it.
    pub flip_factory: Option<Address>,
    /// WETH's registry id, when the router has one.
    pub weth: Option<TokenId>,
    /// The output tokens the caller knows to take a fee on transfer, empty unless it gives them: a hard `minOut` on
    /// one is refused, by a thick build and by the checks before signing alike (TRANSACTIONS 2, "Output tokens that
    /// take a fee on transfer"; 5, check 6), so the protection is as good as the list the caller keeps.
    pub fee_on_transfer: BTreeSet<TokenId>,
}

impl ChainConfig {
    /// A thick client's configuration of the chain its source follows: the book, the router, the Broker factory and the
    /// FlipStrategyFactory of the deployment, as the indexing service the client runs lists them (IS API 2.1,
    /// `sources`), its own configuration; and WETH, the router's `weth()` read on `rpc`, by its registry id in the
    /// followed state, none while the book has not registered it (OLO_ROUTER; OLO_INDEXING 1.3); no fee-on-transfer
    /// token, which only the caller knows. `rpc` must be on the deployment's chain.
    pub async fn from_source(source: &IndexerSource, rpc: &Rpc) -> Result<Self, SdkError> {
        let deployment = source.read(|state| *state.config())?;
        if rpc.chain_id().await? != deployment.chain_id {
            return Err(SdkError::MissingFact("the node is on another chain"));
        }
        let router = deployment
            .router
            .ok_or(SdkError::MissingFact("the deployment has no router"))?;
        let weth = rpc.weth_of(router, BlockRef::Latest).await?;
        Ok(Self {
            chain_id: deployment.chain_id,
            book: deployment.book,
            router,
            broker_factory: deployment.broker_factory,
            flip_factory: deployment.flip_factory,
            weth: source.read(|state| state.token_id(weth))?,
            fee_on_transfer: BTreeSet::new(),
        })
    }
}

/// The facts of an intent and its build's transactions, read at `block` on the SDK's own node; `now` the SDK's clock.
/// The transactions are read only for where an older version's storage is (`tag_claim`): what proves a tag is the
/// book's own storage under it, never the response.
pub async fn read(
    rpc: &Rpc,
    config: &ChainConfig,
    intent: &Intent,
    txs: &[UnsignedTx],
    block: BlockRef,
    now: u64,
) -> Result<Facts, SdkError> {
    if rpc.chain_id().await? != config.chain_id {
        return Err(SdkError::MissingFact("the node is on another chain"));
    }
    // A deposit or a withdrawal names no market: its checks read no market fact.
    let market = match intent.action {
        Action::Deposit { .. } | Action::Withdraw { .. } => no_market(intent),
        Action::Order { .. }
        | Action::Amend { .. }
        | Action::Cancel { .. }
        | Action::Claim { .. }
        | Action::Ladder { .. } => market_facts(rpc, config, intent, block).await?,
    };
    let clone = match intent.via {
        Some(via) => Some(clone_facts(rpc, config, via, block).await?),
        None => None,
    };
    let maker = intent.via.unwrap_or(intent.from);
    let older = match main_call(config, intent, txs).and_then(|call| tag_claim(&call, maker)) {
        Some((tag, probe)) if tag.version != market.current.version && !tag.is_none() => {
            proved(rpc, config.book, &market, (tag, probe), block).await?
        }
        Some(_) | None => None,
    };
    let current_c =
        config_of(market.k, market.current).map_err(|_| SdkError::MissingFact("tag"))?;
    let (order_side, hosting) =
        amend_facts(rpc, config, intent, (current_c, market.current), block).await?;
    let live_mask = match intent.action {
        Action::Ladder { slot, .. } => {
            let (word, _) = rpc
                .batch_of(config.book, current_c, maker, slot.0, block)
                .await?;
            let main = MainWord::decode(word, "batchOf")
                .map_err(|_| SdkError::MissingFact("a slot's word"))?;
            Some((0u8..4).zip(main.subs).fold(0u8, |m, (i, sub)| {
                if sub.open_units == 0 {
                    m
                } else {
                    m | 1u8.checked_shl(u32::from(i)).unwrap_or(0)
                }
            }))
        }
        Action::Order { .. }
        | Action::Amend { .. }
        | Action::Cancel { .. }
        | Action::Claim { .. }
        | Action::Deposit { .. }
        | Action::Withdraw { .. } => None,
    };
    Ok(Facts {
        chain_id: config.chain_id,
        book: config.book,
        router: config.router,
        weth: config.weth,
        market,
        clone,
        order_side,
        hosting,
        live_mask,
        older,
        now,
        fee_on_transfer: config.fee_on_transfer.clone(),
    })
}

/// No market's facts, for an intent that names none: every field zero.
fn no_market(intent: &Intent) -> MarketFacts {
    MarketFacts {
        id: intent.market,
        k: U256::ZERO,
        base: TokenId(0),
        quote: TokenId(0),
        base_address: Address::ZERO,
        quote_address: Address::ZERO,
        current: Tag::default(),
    }
}

/// The market as `configOf` and `tokenAddr` give it.
async fn market_facts(
    rpc: &Rpc,
    config: &ChainConfig,
    intent: &Intent,
    block: BlockRef,
) -> Result<MarketFacts, SdkError> {
    let c = rpc.config_of(config.book, intent.market.0, block).await?;
    if c.is_zero() {
        return Err(SdkError::MissingFact("no such market"));
    }
    let word = ConfigWord::decode(c);
    Ok(MarketFacts {
        id: intent.market,
        k: word.key(),
        base: word.base_id,
        quote: word.quote_id,
        base_address: rpc.token_addr(config.book, word.base_id.0, block).await?,
        quote_address: rpc.token_addr(config.book, word.quote_id.0, block).await?,
        current: Tag::of_config(c),
    })
}

/// The main of a response decoded for its target: the configured book or router, or the intent's clone.
fn main_call(config: &ChainConfig, intent: &Intent, txs: &[UnsignedTx]) -> Option<Call> {
    let main = txs.last()?;
    let target = if main.to == config.book {
        Target::Book
    } else if main.to == config.router {
        Target::Router
    } else if Some(main.to) == intent.via {
        Target::Broker
    } else {
        return None;
    };
    decode_call(target, &main.data).ok()
}

/// An older version's tag, proved when the book's storage under its C reads non-zero at the probe (v1-core `OloSlots`:
/// a position and a slot are keyed by the whole C), else none.
async fn proved(
    rpc: &Rpc,
    book: Address,
    market: &MarketFacts,
    claim: (Tag, Probe),
    block: BlockRef,
) -> Result<Option<Tag>, SdkError> {
    let (tag, probe) = claim;
    let Ok(c) = config_of(market.k, tag) else {
        return Ok(None);
    };
    let word = match probe {
        Probe::Pool(pos) => rpc.order_word(book, c, pos.0, block).await?,
        Probe::Batch { maker, slot } => rpc.batch_of(book, c, maker, slot.0, block).await?.0,
    };
    Ok((!word.is_zero()).then_some(tag))
}

/// What an amend's checks read, at the current version's C and tag: the order's side, and for a live pool order of the
/// clone's what the clone's FlipStrategy says of it; none for any other intent.
async fn amend_facts(
    rpc: &Rpc,
    config: &ChainConfig,
    intent: &Intent,
    current: (U256, Tag),
    block: BlockRef,
) -> Result<(Option<bool>, Option<HostingFacts>), SdkError> {
    let order = match intent.action {
        Action::Amend { order, .. } => order,
        Action::Order { .. }
        | Action::Cancel { .. }
        | Action::Claim { .. }
        | Action::Ladder { .. }
        | Action::Deposit { .. }
        | Action::Withdraw { .. } => return Ok((None, None)),
    };
    let maker = intent.via.unwrap_or(intent.from);
    let Some((is_bid, tick)) = amended(rpc, config.book, current, maker, order, block).await?
    else {
        return Ok((None, None));
    };
    let hosting = match (intent.via, order) {
        (Some(clone), OrderRef::Pool { pos, .. }) => {
            Some(hosting_facts(rpc, config, clone, (current.0, pos, tick), block).await?)
        }
        (None, _) | (Some(_), OrderRef::Batch { .. } | OrderRef::Slot { .. }) => None,
    };
    Ok((Some(is_bid), hosting))
}

/// An amend's order as the book holds it in the current version, its side and its tick: `orderOf`'s for a live pool order
/// of the maker, `batchOf`'s for a live sub-order; none for an older version's order or a dead one.
async fn amended(
    rpc: &Rpc,
    book: Address,
    current: (U256, Tag),
    maker: Address,
    order: OrderRef,
    block: BlockRef,
) -> Result<Option<(bool, Tick)>, SdkError> {
    let (c, tag) = current;
    match order {
        OrderRef::Pool { version, pos } => {
            if version != tag.version {
                return Ok(None);
            }
            let (tick, open, filled, is_bid, owner) = rpc.order_of(book, c, pos.0, block).await?;
            let live = !open.is_zero() || !filled.is_zero();
            Ok((live && owner == maker).then_some((is_bid, Tick(tick))))
        }
        OrderRef::Batch {
            version,
            slot,
            index,
        } => {
            if version != tag.version {
                return Ok(None);
            }
            let (word, _) = rpc.batch_of(book, c, maker, slot.0, block).await?;
            let main = MainWord::decode(word, "batchOf")
                .map_err(|_| SdkError::MissingFact("a slot's word"))?;
            let at = usize::from(index);
            let live = main.subs.get(at).filter(|sub| !sub.is_empty());
            let side = main.sides.get(at).copied();
            Ok(side.zip(live.map(|sub| sub.tick)))
        }
        // A slot names no one order: no amend reads it (TRANSACTIONS 3, "A batch claim names its slot").
        OrderRef::Slot { .. } => Ok(None),
    }
}

/// What the clone's FlipStrategy says of the position of an amended order of the clone's, at the current C: the strategy
/// the configured factory made for the clone, the pair that strategy bound the position to, and that pair; the order's
/// tick with them, which the checks hold the pair to (TRANSACTIONS 5). Without a configured factory it is not known
/// whether the order is a leg, so no facts are given to check its amend with.
async fn hosting_facts(
    rpc: &Rpc,
    config: &ChainConfig,
    clone: Address,
    (c, pos, order_tick): (U256, Pos, Tick),
    block: BlockRef,
) -> Result<HostingFacts, SdkError> {
    let factory = config
        .flip_factory
        .ok_or(SdkError::MissingFact("no FlipStrategyFactory configured"))?;
    let strategy = rpc.strategy_of(factory, clone, block).await?;
    if strategy.is_zero() {
        return Ok(HostingFacts {
            strategy: None,
            order_tick,
            pair: None,
        });
    }
    let pair = match rpc.leg_pair_of(strategy, c, pos.0, block).await? {
        Some(id) => {
            let ([bid_pos, ask_pos, bid_tick, ask_tick], live) =
                rpc.pair_of(strategy, c, id, block).await?;
            Some(PairFacts {
                id,
                live,
                bid_pos: Pos(bid_pos),
                ask_pos: Pos(ask_pos),
                bid_tick: Tick(bid_tick),
                ask_tick: Tick(ask_tick),
            })
        }
        None => None,
    };
    Ok(HostingFacts {
        strategy: Some(strategy),
        order_tick,
        pair,
    })
}

async fn clone_facts(
    rpc: &Rpc,
    config: &ChainConfig,
    via: Address,
    block: BlockRef,
) -> Result<CloneFacts, SdkError> {
    let factory = config
        .broker_factory
        .ok_or(SdkError::MissingFact("no broker factory configured"))?;
    let implementation = rpc.implementation(factory, block).await?;
    let owner = rpc.owner(via, block).await?;
    let code = rpc.code(via, block).await?;
    Ok(CloneFacts {
        address: via,
        factory_clone: code == clone_code(implementation, owner),
        owner,
    })
}

/// The allowance an approval would set, read for the need (TRANSACTIONS 4).
pub async fn allowance(
    rpc: &Rpc,
    token: Address,
    owner: Address,
    spender: Address,
) -> Result<U256, SdkError> {
    Ok(rpc
        .allowance(token, owner, spender, BlockRef::Latest)
        .await?)
}
