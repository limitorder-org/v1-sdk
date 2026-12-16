# v1-sdk

OloBook's SDK repository: the Rust workspace that holds `olobook-core`, the one implementation of OloBook's protocol,
state, derived and engine rules, and `olobook-sdk`, the Rust SDK that adds the I/O around it. The design they follow
lives in `v1-indexing-service` `docs/` ("The Rust workspace in v1-sdk" in its ARCHITECTURE.md).

Each release replaces this repository's history with a single commit, so a commit an earlier release published may no
longer be fetched: build the current one. The repository takes no pull requests and has no issue tracker.

## References

Comments, tests and documents cite their sources by short names. A design document named with its section (`EVENTS.md
4.6`, `STATE 9.1`, `IS API 4.3`) is that file of `v1-indexing-service` `docs/`. The periphery's specifications and
sources are cited by their path in `v1-periphery`: OLO_INDEXING, or OI, is `docs/OLO_INDEXING.md`; OLO_ROUTER is
`docs/OLO_ROUTER.md`; BROKER_HOSTING is `docs/BROKER_HOSTING.md`; IBROKER is `src/broker/IBroker.sol`; and a contract
named alone (Broker, BrokerFactory, FlipStrategy, FlipStrategyFactory, OloRouter) is its source under `src/`. The core
is `v1-core`. TRANSACTIONS and BACKEND_API are this repository's `docs/spec/TRANSACTIONS.md` and
`docs/spec/BACKEND_API.md`: the backend's transaction building (sections 1 to 5) and its API, copied from the backend's
specification.

## The crates

- **`crates/olobook-core`**: pure computation. Strict log decoding, the reducer and its undo journal, the canonical
  encoding and the state hashes, every number of ALGORITHMS.md, and the engine that quotes takes and builds takes,
  orders, ladders and routes. No I/O, async, logging, clock, environment or randomness; it builds for
  `wasm32-unknown-unknown`. The indexing service (`v1-indexing-service`) runs it to keep every book's state, and every
  SDK runs it through `olobook-sdk`.
- **`crates/olobook-sdk`**: `olobook-core` with the I/O around it. An `IndexerSource` that follows an indexing service
  with the core's reducer (thick mode), a typed client of the backend (thin mode), JSON-RPC simulation and sending,
  EIP-1559 signing, and the checks before signing (TRANSACTIONS 5). It re-exports the core as `olobook_sdk::core` and
  adds no rule of its own. OloBook's backend is built on it, as are market makers and bots. Its requests to a backend,
  an indexing service and a node, the stream's handshake included, name it as their `User-Agent`
  (`olobook-sdk/<version>`; `with_user_agent` on each client sets another); an indexing service at an `https` address
  streams over TLS (`wss`); every request has time limits, a connect's and a request's among them (`backend::Timeouts`,
  `indexer::Timeouts` and `rpc::Timeouts`, which `with_timeouts` on each client sets), and a request past its limit is a
  `Timeout` error; and an answer that is not a success is an error with its status, the API's error when the body is
  one, else the start of the body. `BackendError` and `IndexerError` gained that `Status` variant, and `BackendError`
  and `RpcError` a `Timeout` variant, while the crate stayed at version 0.2.0 (it is used by git commit): a `match` that
  names every variant of one of them needs an arm for each. At 0.3.0 `SdkError` gained `NotSynced`, a build asked of
  a view at or above a block that the view has not reached (`Client::prepare_at`, `BackendSource::build_at`;
  BACKEND_API 1.4), and `BackendError::Api` its `details`.
- **`crates/olobook-conformance`**: tests only, holding the core to the frozen data of `testdata/`.

The indexing service depends on `olobook-core` alone, the backend on `olobook-sdk`. Both pin a commit of this
repository as a git dependency:

```toml
olobook-core = { git = "https://github.com/limitorder-org/v1-sdk", rev = "<commit>" }
```

## Changes in 0.4.0

`olobook-sdk` 0.4.0 changes what a caller compiles against:

- **`trades` reads the fill feed.** `trades` takes a `TradesQuery` and `min_block` in place of a market, `before` and
  `limit`: a market, or none for every market's fills, a proprietary one's only with `include_proprietary`; a
  `TradePage`, the newest fills (`Newest`), those below a newest-first page's `next` (`Before`), or oldest first from a
  block (`FromBlock`) or above an oldest-first page's `next` (`After`), so that asking again with each page's `next`
  follows the fills as they come; and `limit` (BACKEND_API 2, "Trades"). Each `Trade` gains `market_id`, `maker`, the
  account whose order filled, `maker_owner`, the wallet behind it, and `rebate`, the fill's maker rebate, each none
  where a backend that predates it leaves it out (1.1); `@trade`'s messages carry them too (6).
- **A level's orders.** `DepthQuery` gains `orders`: each level of `depth` with the orders that make it up (2, "A
  level's orders"). `Level` is generic over its orders, `Level<BookOrder>`, which `Level` names, for `bids` and `asks`,
  each `BookOrder` with its position, the account holding it, the wallet behind it and its open amount, and
  `Level<JitOrder>` for `jit_bids` and `jit_asks`, each `JitOrder` with its Broker clone, the clone's owner, its Flip to
  Make pair and what a flip would add. A level's `orders` is none unless asked, and in `@depth`'s messages.
  `thin_markets` and `thin_trades` follow the new types.

## Changes in 0.3.0

`olobook-sdk` 0.3.0 changes what a caller compiles against:

- **Typed market data.** `BackendSource` reads `GET /v1/info` (`info`) and the market data of BACKEND_API 1.3 and 2
  into the types of `backend::types`, each read field by field as `wire` reads the indexing service's answers. Amounts
  are `U256`, ticks and ids the core's types, and prices stay the API's decimal strings. `exchange_info` and `depth`
  return `Viewed<ExchangeInfo>` and `Viewed<Depth>`, a value with the view it was read at, instead of JSON;
  `exchange_info` takes `include_proprietary`, `depth` takes a `MarketId` and a `DepthQuery`, and both take
  `min_block`. `trades`,
  `klines`, `ticker_24hr`, `tickers_24hr`, `ticker_price` and `ticker_prices` are new. `BackendView` moved to
  `backend::types`, is still `backend::BackendView`, and gained the view's `time`. `get` stays for any other read.
- **Typed account, orders, quotes and builds.** `account` returns `Viewed<Account>` and `open_orders` `Orders`, of an
  `OrderPage` (a market, `before` and `limit`); `all_orders`, `order` (by `OrderLookup`, a pool order's id or a
  sub-order's slot and index) and `my_trades` are new, each with `min_block` (BACKEND_API 4.3, 5.1). An order's
  `kind` and `status` read a value this version does not know as `Other`. `quote` takes `min_block` and returns a
  `BackendQuote`, and `trade::Quote::Backend` holds one. A build's `enforced`, `estimated` and `simulation` are
  `Option<Enforced>`, `Option<Estimated>` and `Option<Simulation>`, none in a preview, and `simulation_skipped` is new
  (3.6).
- **A thin-mode stream.** `backend::BackendStream` follows the backend's WebSocket (BACKEND_API 6): `Topic`s of depth,
  trades, candles and a wallet, read into `StreamEvent`s; its handshake names the client's `User-Agent` within the
  client's connect limit. The caller drives it with `next`, and no task runs in the background. After any close, error,
  or silence longer than `StreamOptions::idle`, it reconnects by itself: at once after a connection that carried
  anything, otherwise after a wait doubling from `StreamOptions::reconnect` to 30 s. It then subscribes every topic again
  and gives `Reconnected`, after which the caller re-aligns as 6, "Closes", says. `BackendSource::ws_url` names the
  WebSocket, and `thin_stream` uses the stream.
- **The fields `v1` added.** The typed reads take what BACKEND_API added to `v1` since its first backends, each new
  field `None` where a backend that predates it leaves it out (1.1). `ExchangeInfo` holds the book's `listing` settings
  beside its `markets`, each market with its `versions` and `listed_time` and each token with its `token_id` and `name`
  (1.3). `DepthQuery` names `limit`, `merged`, `crossing` and `version`, and `Depth` holds the JIT levels apart
  (`jit_bids`, `jit_asks`). `trades` takes `before` and its page gives `next`, each `Trade` its `taker` and `version`;
  `Ticker24h` gains `quote_fee`, `base_usd_price` and `quote_usd_price` (2). `myTrades`' rows gain `version` (4.3), and
  `brokers` reads a wallet's Broker clones, with their strategies and delegates' seats (5.3). The stream follows
  `Topic::CrossingDepth` (`@depth@crossing`), its `StreamEvent::Depth` says `crossing`, and `StreamEvent::User` carries
  the wallet's `trades` and `trades_complete` (6). `thin_markets` shows the listing settings and the JIT levels,
  `thin_account` the wallet's Broker clones.
- **A wallet's history, Flip to Make pairs and rebates.** `history` reads a page of a wallet's history (BACKEND_API
  4.4), of the `HistoryKind`s and the `MarketScope` (a market or a pair) a `HistoryQuery` names, each `HistoryRow` with
  its `HistoryEvent`: a fill, claim or cancel of the wallet's orders, a market order, a swap, a flip, a batch settle, a
  Flip to Make pair's change, or `Other` for a kind this version does not know. `open_order_list` reads the wallet's
  live Flip to Make pairs as `OrderList`s of their legs, each leg with its stored amount, and the JIT orders a flip
  would add now (4.5); `rebates` reads its maker rebates in a `MarketScope` (5.4), saved vs taking in signed quote wei
  (`I256`). An `Order`'s `orig_qty` is an `Option`: its filled total plus the amount it holds open, none for a closed
  order whose closing row the indexing service no longer holds. Orders gain `maker`, `flip_pending` and `order_list_id`,
  and an account's rows `accounts`, the wallet's and each clone's part (4.3, 5.1), each none where a backend that
  predates it leaves it out. An account's rows also gain `flip_pending`, what claims of the wallet's flip-pending legs
  would pay now, in neither `claimable` nor `locked` (5.1), none where the indexing service says null and where a
  backend that predates it leaves it out. `thin_account` shows each order's remaining amount, the account holding it
  and its Flip to Make pair, each account's part of a balance, and the wallet's Flip to Make pairs, its latest history
  and its rebates in one market (`OLO_MARKET`).

## Examples

`crates/olobook-sdk/examples/` holds one example per task, in each mode: the thin ones read the hosted API
(`https://api.limitorder.org`), the thick ones follow an indexing service you run yourself (`v1-indexing-service`).
Each file's header gives its command and the environment it reads; `OLO_CHAIN` picks the chain: 1 (Ethereum, the
default), 4663 (Robinhood Chain) or 8453 (Base).

| Example          | Mode  | What it does                                                                                               |
| ---------------- | ----- | ---------------------------------------------------------------------------------------------------------- |
| `thin_markets`   | thin  | the markets the backend serves (`exchangeInfo`), one market's day and depth                                |
| `thin_trades`    | thin  | a market's latest trades and candles                                                                       |
| `thin_account`   | thin  | an address's balances, open orders, Broker clones, Flip to Make pairs, history and rebates (`OLO_ADDRESS`) |
| `thin_order`     | thin  | a small LIMIT_MAKER bid far below the book, built by the backend, then checked                             |
| `thin_contracts` | thin  | a chain's contracts as the backend lists them, checked on your node, to compare and set                    |
| `thin_stream`    | thin  | a market's trades and depth changes on the API's WebSocket                                                 |
| `thick_book`     | thick | the markets and one market's depth from the followed state, and its latest fills                           |
| `thick_account`  | thick | an address's balances and live orders, computed from the followed state                                    |
| `thick_order`    | thick | the same order, built by the engine on the followed state, then checked                                    |
| `thick_stream`   | thick | each block the service streams, applied and checked, and a market's depth                                  |
| `aws_kms`        | thin  | `thin_order`'s order with its key in AWS KMS (the `alloy` feature, below)                                  |

```bash
cargo run -p olobook-sdk --example thin_markets
OLO_CHAIN=8453 OLO_MARKET=1 cargo run -p olobook-sdk --example thin_trades
OLO_INDEXER=http://127.0.0.1:8080 cargo run -p olobook-sdk --example thick_book
```

Nothing is signed or sent unless you ask: the order examples build their transactions, run the checks before signing
(TRANSACTIONS 5) on facts read from your node (`RPC_URL`), and stop. The checks hold a build to the chain's contracts as
your configuration names them: `thin_order` reads the book and the router from `OLO_BOOK` and `OLO_ROUTER`, which the
developer docs list for each chain (<https://docs.limitorder.org/resources/supported-networks>), or `thin_contracts`
prints as the backend lists them (`BackendSource::discover_contracts`, BACKEND_API 1.1), checked on your node, for you
to compare with the docs before you set them (the checks never read the backend's list), and `thick_order` from the
indexing service it follows (`ChainConfig::from_source`, with the router's WETH). A thick client finds the tokens whose
approve needs a reset to 0 first (TRANSACTIONS 4) by simulating the approve on your node, keeps them for its life, and
draws each build's position seed itself (`trade::ThickOptions`). With `--send` they place the order with the key in
`PRIVATE_KEY` (its address is printed, never the key) and cancel it right after, the cancel built from a view at or
above the block the order landed in (`Client::prepare_at`; a thick client waits for its state with
`IndexerSource::wait_for_block`). OloBook's chains are mainnets, so that spends gas and needs the order's tokens. The
gate runs the read-only examples against mock services (`crates/olobook-sdk/tests/examples.rs`), so an example that no
longer matches the SDK or the APIs fails it.

## Signing

`olobook_sdk::signer::Signer` is what signs: it is handed the whole EIP-1559 transaction and returns its signature, and
the SDK hands it nothing it has not checked (TRANSACTIONS 5). `LocalSigner` is a local key for development and tests; it
signs with the `secp256k1` crate (bitcoin-core's libsecp256k1). With the `alloy` feature, `signer::alloy::AlloySigner`
makes any alloy transaction signer one: AWS KMS (`alloy-signer-aws`), GCP KMS (`alloy-signer-gcp`), a Ledger
(`alloy-signer-ledger`) or a Trezor (`alloy-signer-trezor`), which you add to your own dependencies at alloy 2.x, the
version `signer::alloy` re-exports (`alloy_signer`, `alloy_network`, `alloy_consensus`). The SDK holds alloy's encoding
of each transaction to its own before the signer sees it, and the signature to the signer's address after. A failure
alloy reports as happening before any signature (an operation the signer does not support, another chain id) releases
the user's confirmation; anything else, a device's "user denied" among them, may have been signed and spends it, so the
user confirms again. `aws_kms` places `thin_order`'s order with a key in AWS KMS:

```bash
AWS_KMS_KEY_ID=… cargo run -p olobook-sdk --features alloy --example aws_kms -- --send
```

`Signer` changed at version 0.3.0: its `sign_hash(hash)` became `sign_transaction(tx)`, since a hardware wallet signs no
bare hash, so a signer of your own implements the new method. alloy's signer crates bring k256 0.13, and with it
crypto-bigint 0.5, whose advisory (RUSTSEC-2026-0387) `deny.toml` ignores for them alone until alloy moves to k256 0.14;
without the feature, neither is in the build.

## Layers

`olobook-core` has four layers, and they depend one way (CONTRIBUTING.md R1, checked by `scripts/check/layers.sh`):

| Layer      | Contents                                                                                                     | Depends on                     |
| ---------- | ------------------------------------------------------------------------------------------------------------ | ------------------------------ |
| `protocol` | ids, strict log decoding, packed words, the price grid; calls, params words, take lists, op streams, intents | nothing else in the crate      |
| `state`    | the state types, the reducer, crossing classes, the undo journal, the encoding, the hashes, history rows     | `protocol`                     |
| `derived`  | every number of ALGORITHMS.md                                                                                | `protocol`, `state`            |
| `engine`   | the book, take simulation and quotes, limit orders, ladders, routes, the build rules (TRANSACTIONS 1 to 4)   | `protocol`, `state`, `derived` |

The state changes only through its journal (STATE.md 6), so a block can be undone on a reorg. Every module names the
design sections it implements in its `//!` header, and every test the sections its expected values come from.

## Test data and conformance

`testdata/` is frozen conformance data, made once and never edited by hand ([testdata/README.md](testdata/README.md)
describes every file):

- event streams of a local devnet (`streams/<name>/blocks.jsonl`);
- the oracle's book hash (STATE.md 9.1) after every block of the streams it follows (`ts-book-hashes.jsonl`);
- the chain's own words, read with `eth_call` at every block of the devnet streams (`chain-words.jsonl`,
  `hosting-words.jsonl`), and the anvil dump of one devnet;
- the core contracts' own values for the price grid, the encoders and the walk (`vectors/solidity-f223b4e.jsonl`);
- the oracle's takes on the devnet's last state (`engine/ts-a89514f.jsonl`).

The oracle is a reference reducer, not published. `olobook-conformance` replays the streams through the core and
requires, block by block, the oracle's book hash and the chain's words wherever they were recorded; it holds the walk to
the Solidity vectors and the engine's takes to the oracle's.

Some fixtures are not published, and neither are the tests that read them.

## The gate

```bash
scripts/check.sh
```

CI (`.github/workflows/check.yml`) runs exactly this: rustfmt, clippy with `-D warnings`, the tests (cargo-nextest),
the doctests, cargo-deny, the core's wasm32 build and dependency tree, the layers, file lengths, the spec references of
every module and test, the markers, and clippy and the tests of the `alloy` feature, which the steps before leave off; no
test passes without a file it needs. It needs:

- the Rust toolchain of `rust-toolchain.toml` (1.100.0, with the wasm32 target), which rustup installs on the first
  cargo call;
- cargo-nextest and cargo-deny;
- anvil (Foundry 1.8.5) on the `PATH`: the script sets `OLOBOOK_REQUIRE_ANVIL=1`, so a missing anvil fails the tests
  that need it. No test reaches the internet.

## Contributing

[CONTRIBUTING.md](CONTRIBUTING.md) holds the code rules (R1 to R31), each with what enforces it.

## Licence

MIT, copyright Limitorder Technology Pte. Ltd. ([LICENSE](LICENSE)).
