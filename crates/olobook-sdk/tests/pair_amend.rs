//! An amend of a Flip to Make leg from the build to its result, on the contracts (TRANSACTIONS 2, 3 "Amending a leg", 5;
//! BACKEND_API 3.6, 4.2): the engine's build on the state devnet-cf530eb's stream leaves, the facts read on a local
//! anvil that holds that chain, the checks, the signature, and after it the pair as the strategy and the book say it is.
//! That chain's last block leaves one pair live in its market's current version: pair 4 of a clone of anvil's account 4,
//! on market 7, its bid leg with fills no flip has taken yet. Without anvil the tests are skipped, or fail under
//! `OLOBOOK_REQUIRE_ANVIL=1` (CONTRIBUTING.md R28).

#![cfg(test)]

#[path = "support/fresh_node.rs"]
mod fresh_node;

use alloy_primitives::{Address, U256, hex};
use fresh_node::{Node, answering, set_code, start};
use olobook_conformance::{Meta, blocks, initial_state, meta, testdata};
use olobook_core::derived::balances::leg_at;
use olobook_core::engine::build::{Build, BuildContext, build};
use olobook_core::engine::gas::GasPrices;
use olobook_core::engine::overlay::Overlay;
use olobook_core::protocol::calls::{BrokerCall, Call, encode_call};
use olobook_core::protocol::config_word::ConfigWord;
use olobook_core::protocol::ids::{MarketId, Pos, Tick, VersionNo};
use olobook_core::protocol::intent::{
    Action, ApprovalMode, ConfirmedBounds, Funding, Intent, OrderRef,
};
use olobook_core::protocol::market_op::MarketOp;
use olobook_core::protocol::params::{ModifyParams, Tag};
use olobook_core::protocol::verify::{
    Facts, HostingFacts, PairFacts, Refusal, TxKind, UnsignedTx, verify_response,
};
use olobook_core::state::{BlockInput, DeploymentState};
use olobook_sdk::confirm::Confirmation;
use olobook_sdk::error::SdkError;
use olobook_sdk::facts::{ChainConfig, read};
use olobook_sdk::pending::{OrderStatus, Outcome, PendingTx, PendingTxs, Status, outcome, status};
use olobook_sdk::rpc::{BlockRef, Receipt, Rpc};
use olobook_sdk::send::{Outcome as Sent, send};
use olobook_sdk::signer::{LocalSigner, Signer};
use olobook_sdk::trade::{Pulled, token_of, with_approvals};
use std::collections::BTreeSet;

const STREAM: &str = "devnet-cf530eb";
/// anvil's published account 4, the owner of pair 4's clone.
const OWNER: [u8; 32] = hex!("47e179ec197488593b187f80a00eb0da91f1b9d0b13f8733639f19c30a34926a");
/// anvil's published account 7, the owner of another clone with a strategy, on market 11.
const OTHER_OWNER: [u8; 32] =
    hex!("4bbbf85ce3377467afe5d46f804f221813b2bb87f24d81f60f1fcdbf7cbf4356");
const MARKET: MarketId = MarketId(7);
const BID: Pos = Pos(7040);
const ASK: Pos = Pos(7041);

fn u(v: u64) -> U256 {
    U256::from(v)
}

/// The state after the stream's last block.
fn state_of(meta: &Meta) -> DeploymentState {
    let mut state = initial_state(meta);
    for block in blocks(STREAM, "blocks.jsonl").unwrap() {
        let input = BlockInput {
            number: block.number,
            hash: block.hash,
            time: block.time,
            logs: &block.logs,
            senders: &block.senders,
        };
        state.apply_block(&input).unwrap();
    }
    state
}

/// The chain on a node of this test's own, its state, and the SDK's configuration of it.
struct Chain {
    _node: Node,
    rpc: Rpc,
    state: DeploymentState,
    config: ChainConfig,
}

impl Chain {
    /// None without anvil.
    async fn start() -> Option<Self> {
        let node = start(31_337)?;
        let rpc = fresh_node::rpc(&node);
        let dump = std::fs::read(testdata().join("anvil/devnet-cf530eb.state.json.gz")).unwrap();
        let params = serde_json::json!([format!("0x{}", hex::encode(dump))]);
        rpc.request("anvil_loadState", params).await.unwrap();
        let meta = meta(STREAM).unwrap();
        let state = state_of(&meta);
        assert_eq!(rpc.latest().await.unwrap().0, state.book().cursor().block);
        let config = ChainConfig {
            chain_id: 31_337,
            book: meta.book,
            router: meta.config.router.unwrap(),
            broker_factory: meta.config.broker_factory,
            flip_factory: meta.config.flip_factory,
            weth: None,
            fee_on_transfer: BTreeSet::new(),
        };
        Some(Self {
            _node: node,
            rpc,
            state,
            config,
        })
    }
}

/// The signer of an anvil account.
fn signer(key: [u8; 32]) -> LocalSigner {
    LocalSigner::from_bytes(key).unwrap()
}

/// The amend through `clone`, its owner's, of the order in `pos` of `market`'s version `version`.
fn amend_of(
    (clone, from): (Address, Address),
    (market, version, pos): (MarketId, VersionNo, Pos),
    (new_tick, new_quantity): (Tick, U256),
) -> Intent {
    Intent {
        chain_id: 31_337,
        from,
        market,
        action: Action::Amend {
            order: OrderRef::Pool { version, pos },
            new_tick,
            new_quantity,
        },
        funding: Funding::BookThenWallet,
        via: Some(clone),
        release: None,
        approval: ApprovalMode::Exact,
        native_in: false,
        native_out: false,
        recipient: None,
        max_flips: None,
    }
}

/// Any spend: what these amends pay is checked by the core's own tests.
fn bounds() -> ConfirmedBounds {
    ConfirmedBounds {
        max_in: Some(U256::MAX),
        ..ConfirmedBounds::default()
    }
}

impl Chain {
    /// The clone that made the order in `key`'s position, its owner, and the order's version, the market's current one.
    fn maker_of(&self, market: MarketId, pos: Pos) -> ((Address, Address), VersionNo) {
        let book = self.state.book();
        let version = book.market(market).unwrap().current_version;
        let order = book
            .positions()
            .find(|(key, _)| **key == (market, version, pos))
            .unwrap()
            .1;
        let clone = book.broker(order.maker).unwrap();
        ((order.maker, clone.owner), version)
    }

    /// The engine's build of `intent` on the chain's state.
    fn build(&self, intent: &Intent) -> Build {
        self.build_within(intent, &bounds())
    }

    fn build_within(&self, intent: &Intent, bounds: &ConfirmedBounds) -> Build {
        let ctx = BuildContext {
            book: self.config.book,
            router: self.config.router,
            weth: None,
            fee_on_transfer: BTreeSet::new(),
            seed: 1,
            gas: GasPrices::default(),
        };
        build(&Overlay::new(&self.state), intent, bounds, &ctx).unwrap()
    }

    /// The build's response, its approvals from the allowances on the node.
    async fn response(&self, intent: &Intent, built: &Build) -> Vec<UnsignedTx> {
        let mut pulled = Vec::new();
        for need in &built.needs {
            let (token, base) = token_of(&self.state, intent.market, need.token).unwrap();
            let spender = need.spender;
            let allowance = self
                .rpc
                .allowance(token, intent.from, spender, BlockRef::Latest)
                .await
                .unwrap();
            pulled.push(Pulled {
                token,
                spender,
                need: need.amount,
                allowance,
                base,
                reset: false,
            });
        }
        with_approvals(intent, &pulled, main_to(intent, built.to, &built.main)).unwrap()
    }

    /// The facts the SDK reads for `intent` with `config`.
    async fn facts(&self, config: &ChainConfig, intent: &Intent, txs: &[UnsignedTx]) -> Facts {
        let (_, _, now) = self.rpc.latest().await.unwrap();
        read(&self.rpc, config, intent, txs, BlockRef::Latest, now)
            .await
            .unwrap()
    }

    /// Builds, checks, signs and sends `intent`, its approvals first when the node's allowances call for any; the
    /// main's result.
    async fn deliver(&self, signer: &LocalSigner, intent: &Intent) -> Outcome {
        let pending = PendingTxs::new();
        for _ in 0..2 {
            let txs = self.response(intent, &self.build(intent)).await;
            let facts = self.facts(&self.config, intent, &txs).await;
            let confirmation = Confirmation::new(*intent, bounds());
            match send(&self.rpc, signer, &confirmation, &facts, &txs, &pending)
                .await
                .unwrap()
            {
                Sent::Approvals(sent) => {
                    for tx in &sent {
                        self.mined(tx).await;
                    }
                }
                Sent::Sent(sent) => {
                    let receipt = self.mined(&sent).await;
                    return outcome(&sent, self.config.book, self.config.router, &receipt);
                }
                other => panic!("{other:?}"),
            }
        }
        panic!("not sent after its approvals");
    }

    async fn mined(&self, tx: &PendingTx) -> Receipt {
        for _ in 0..100 {
            if let Status::Mined(receipt) = status(&self.rpc, tx).await.unwrap() {
                assert!(receipt.success);
                return receipt;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        panic!("not mined");
    }

    /// The order in `pos` of the pair's market on the chain: its side, its tick and its open amount.
    async fn order(&self, pos: Pos) -> (bool, u32, U256) {
        let c = self.current_c(MARKET).await;
        let (tick, open, _, is_bid, _) = self
            .rpc
            .order_of(self.config.book, c, pos.0, BlockRef::Latest)
            .await
            .unwrap();
        (is_bid, tick, open)
    }

    async fn current_c(&self, market: MarketId) -> U256 {
        self.rpc
            .config_of(self.config.book, market.0, BlockRef::Latest)
            .await
            .unwrap()
    }
}

fn main_to(intent: &Intent, to: Address, call: &Call) -> UnsignedTx {
    UnsignedTx {
        kind: TxKind::Main,
        chain_id: 31_337,
        from: intent.from,
        to,
        value: U256::ZERO,
        data: encode_call(call).unwrap(),
    }
}

/// Spec: TRANSACTIONS 3 ("Amending a leg": the bid's 10,000,000 of fills go to the ask at its own tick first, then the
/// order rests the quantity asked at the new tick), 4 (the approval's spender is the clone), 5 (checks 2, 4, 5: the
/// strategy, the pair and the other leg as the chain has them); BACKEND_API 3.6 (`expectedPair`), 4.2 (an `amendPair`:
/// NEW, or PARTIALLY_FILLED when it paid fills of the order; the order as the book stores it)
#[tokio::test]
async fn a_leg_is_amended_on_the_chain_as_the_build_expects() {
    // The bid of 30,184,615 at 36,550,000, 10,000,000 of it filled; the ask of 10,000,000 at 36,553,000.
    let (bid, ask) = ((true, 36_550_000), (false, 36_553_000));
    let cases = [
        // The ask to 36,554,000 with 12,000,000: not one of its own fills is paid.
        (
            ASK,
            (36_554_000, 12_000_000),
            [(bid.1, 30_184_615), (36_554_000, 12_000_000)],
            OrderStatus::New,
        ),
        // The bid to 36,549,000 with 20,000,000: its fills are paid, to the ask.
        (
            BID,
            (36_549_000, 20_000_000),
            [(36_549_000, 20_000_000), (ask.1, 20_000_000)],
            OrderStatus::PartiallyFilled,
        ),
    ];
    for (pos, (tick, quantity), after, filled) in cases {
        let Some(chain) = Chain::start().await else {
            return;
        };
        assert_eq!(chain.order(BID).await, (true, bid.1, u(30_184_615)));
        assert_eq!(chain.order(ASK).await, (false, ask.1, u(10_000_000)));
        let owner = signer(OWNER);
        let (maker, version) = chain.maker_of(MARKET, pos);
        assert_eq!(maker.1, owner.address());
        let intent = amend_of(maker, (MARKET, version, pos), (Tick(tick), u(quantity)));
        let built = chain.build(&intent);
        assert!(matches!(built.main, Call::Strategy(_)), "{built:?}");
        assert!(built.needs.iter().all(|need| need.spender == maker.0));
        let expected = built.expected_pair.unwrap();
        let legs = [expected.bid, expected.ask].map(|leg| (leg.tick.0, leg.quantity));
        assert_eq!(legs, after.map(|(tick, amount)| (tick, u(amount))));

        // What the SDK reads: the clone's strategy, and the pair it has the position bound to.
        let txs = [main_to(&intent, built.to, &built.main)];
        let facts = chain.facts(&chain.config, &intent, &txs).await;
        let is_bid = pos == BID;
        assert_eq!(facts.order_side, Some(is_bid));
        assert_eq!(
            facts.hosting,
            Some(HostingFacts {
                strategy: Some(built.to),
                order_tick: Tick(if is_bid { bid.1 } else { ask.1 }),
                pair: Some(PairFacts {
                    id: 4,
                    live: true,
                    bid_pos: BID,
                    ask_pos: ASK,
                    bid_tick: Tick(bid.1),
                    ask_tick: Tick(ask.1),
                }),
            })
        );

        let Outcome::Modified { status, order } = chain.deliver(&owner, &intent).await else {
            panic!("a modified order")
        };
        assert_eq!(status, filled);
        assert_eq!(
            (order.id.market, order.id.version, order.id.pos),
            (MARKET, version, pos)
        );
        assert_eq!(
            (order.tick, order.is_bid, order.amount),
            (Tick(tick), is_bid, u(quantity))
        );
        // The chain has both legs, and the pair at their ticks.
        let [bid_after, ask_after] = after;
        let chains_bid = chain.order(BID).await;
        assert_eq!(chains_bid, (true, bid_after.0, u(bid_after.1)));
        let chains_ask = chain.order(ASK).await;
        assert_eq!(chains_ask, (false, ask_after.0, u(ask_after.1)));
        let c = chain.current_c(MARKET).await;
        let pair = chain.rpc.pair_of(built.to, c, 4, BlockRef::Latest).await;
        assert_eq!(
            pair.unwrap(),
            ([BID.0, ASK.0, bid_after.0, ask_after.0], true)
        );
    }
}

/// Spec: TRANSACTIONS 5 (check 4: a leg is signed only as its strategy's `amendPair`; check 2: the strategy the
/// configured FlipStrategyFactory gives for the clone, and no order a leg where it gives none)
#[tokio::test]
async fn a_leg_is_what_the_configured_factorys_strategy_says() {
    let Some(chain) = Chain::start().await else {
        return;
    };
    let (intent, pairs, clones) = chain.both_forms();
    let facts = chain.facts(&chain.config, &intent, &pairs).await;
    assert!(verify_response(&intent, &bounds(), &facts, &pairs).is_ok());
    assert!(matches!(
        verify_response(&intent, &bounds(), &facts, &clones),
        Err(Refusal::Entry(_))
    ));
    // A factory that made the clone no strategy answers zero.
    let none = Address::repeat_byte(0xfa);
    set_code(&chain.rpc, none, &answering(Address::ZERO)).await;
    let config = ChainConfig {
        flip_factory: Some(none),
        ..chain.config.clone()
    };
    let facts = chain.facts(&config, &intent, &pairs).await;
    assert_eq!(
        facts.hosting,
        Some(HostingFacts {
            strategy: None,
            order_tick: Tick(36_553_000),
            pair: None
        })
    );
    assert_eq!(
        verify_response(&intent, &bounds(), &facts, &pairs),
        Err(Refusal::Target { index: 0 })
    );
    assert!(verify_response(&intent, &bounds(), &facts, &clones).is_ok());
}

/// Spec: TRANSACTIONS 5 (check 2: without a configured FlipStrategyFactory a leg cannot be told, and every amend of a
/// pool order through a clone is refused, a leg's and any other's, by either call)
#[tokio::test]
async fn no_amend_through_a_clone_is_checked_without_the_strategy_factory() {
    let Some(chain) = Chain::start().await else {
        return;
    };
    let config = ChainConfig {
        flip_factory: None,
        ..chain.config.clone()
    };
    let (leg, pairs, clones) = chain.both_forms();
    let (market, pos) = (MarketId(11), Pos(10));
    let (maker, version) = chain.maker_of(market, pos);
    let change = (Tick(34_200_200), u(700_000));
    let other = amend_of(maker, (market, version, pos), change);
    let built = chain.build(&other);
    let others = [main_to(&other, built.to, &built.main)];
    let (_, _, now) = chain.rpc.latest().await.unwrap();
    for (intent, txs) in [(&leg, &pairs), (&leg, &clones), (&other, &others)] {
        let facts = read(&chain.rpc, &config, intent, txs, BlockRef::Latest, now).await;
        assert!(matches!(
            facts,
            Err(SdkError::MissingFact("no FlipStrategyFactory configured"))
        ));
    }
    // A cancel through the clone asks nothing of it.
    let cancel = Intent {
        action: Action::Cancel {
            order: OrderRef::Pool { version, pos },
        },
        funding: Funding::BookOnly,
        ..other
    };
    let none = ConfirmedBounds::default();
    let built = chain.build_within(&cancel, &none);
    let txs = [main_to(&cancel, built.to, &built.main)];
    let facts = chain.facts(&config, &cancel, &txs).await;
    assert!(verify_response(&cancel, &none, &facts, &txs).is_ok());
}

impl Chain {
    /// The amend of the ask leg to 12,000,000 at 36,554,000, as its strategy's `amendPair` and as the clone's `amend`.
    fn both_forms(&self) -> (Intent, [UnsignedTx; 1], [UnsignedTx; 1]) {
        let (maker, version) = self.maker_of(MARKET, ASK);
        let change = (Tick(36_554_000), u(12_000_000));
        let intent = amend_of(maker, (MARKET, version, ASK), change);
        let built = self.build(&intent);
        let pairs = [main_to(&intent, built.to, &built.main)];
        let Call::Strategy(amend) = built.main else {
            panic!("the strategy's amendPair")
        };
        let clones = clones_amend(ASK, change, amend.c);
        (intent, pairs, [main_to(&intent, maker.0, &clones)])
    }
}

/// The clone's `amend` of the order in `pos` to `change` in the version of the word `c`, AUTO its flag.
fn clones_amend(pos: Pos, (new_tick, new_amount): (Tick, U256), c: U256) -> Call {
    let p = ModifyParams {
        pos,
        new_tick,
        new_amount,
        flags: 0x04,
        tag: Tag::of_config(c),
    };
    let k = ConfigWord::decode(c).key();
    Call::Broker(BrokerCall::Op {
        op: MarketOp::Modify { k, p },
        settlement: None,
    })
}

/// Spec: TRANSACTIONS 3 ("Amending a leg": any other order of the clone's gets its `amend`), 5 (check 4); BACKEND_API
/// 4.2 (an amend's result)
#[tokio::test]
async fn an_order_of_a_clone_with_a_strategy_that_is_no_leg_is_amended_by_the_clone() {
    let Some(chain) = Chain::start().await else {
        return;
    };
    // The ask of 600,000 at 34,200,100 that a clone with a strategy and no pair placed itself.
    let (market, pos) = (MarketId(11), Pos(10));
    let (maker, version) = chain.maker_of(market, pos);
    assert_eq!(leg_at(&chain.state, maker.0, (market, version, pos)), None);
    let owner = signer(OTHER_OWNER);
    assert_eq!(maker.1, owner.address());
    let intent = amend_of(
        maker,
        (market, version, pos),
        (Tick(34_200_200), u(700_000)),
    );
    let built = chain.build(&intent);
    assert_eq!((built.to, built.expected_pair), (maker.0, None));
    let txs = [main_to(&intent, built.to, &built.main)];
    let facts = chain.facts(&chain.config, &intent, &txs).await;
    let hosting = facts.hosting.unwrap();
    assert!(hosting.strategy.is_some());
    assert_eq!((hosting.order_tick, hosting.pair), (Tick(34_200_100), None));
    let Outcome::Modified { order, .. } = chain.deliver(&owner, &intent).await else {
        panic!("a modified order")
    };
    assert_eq!(
        (order.id.pos, order.tick, order.amount),
        (pos, Tick(34_200_200), u(700_000))
    );
}
