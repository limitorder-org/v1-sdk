# v1-sdk

OloBook's SDK repository: the Rust workspace that holds `olobook-core`, the one implementation of OloBook's protocol,
state, derived and engine rules, and `olobook-sdk`, the Rust SDK that adds the I/O around it. The design they follow
lives in `v1-indexing-service` `docs/` ("The Rust workspace in v1-sdk" in its ARCHITECTURE.md).

Each release is a commit on `main` with a tag named for its version, such as `v0.5.1`, which `olobook-core` and
`olobook-sdk` share. Tags are never moved or deleted, so every release stays fetchable: depend on a release by its tag.
The repository takes no pull requests and has no issue tracker.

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

## Minimum Rust version

`olobook-core` and `olobook-sdk`, with or without the `alloy` feature, build with Rust 1.94.1 and later
(`rust-version` in `Cargo.toml`), the version alloy 2.8.0 declares; a release that raises it says so in
[CHANGELOG.md](CHANGELOG.md). The toolchain of `rust-toolchain.toml` is newer: it is the one the repository is developed
with, not a requirement of a caller.

## Changes

What each version changes for a caller is in [CHANGELOG.md](CHANGELOG.md), newest first.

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

CI (`.github/workflows/check.yml`) runs exactly this: rustfmt, clippy with `-D warnings`, the tests (cargo-nextest), the
doctests, cargo-deny, the core's wasm32 build and dependency tree, the layers, file lengths, the spec references of
every module and test, the markers, and clippy and the tests of the `alloy` feature, which the steps before leave off,
and the minimum Rust version; no test passes without a file it needs. It needs:

- the Rust toolchain of `rust-toolchain.toml` (1.100.0, with the wasm32 target), which rustup installs on the first
  cargo call. It is the development toolchain; the oldest Rust a caller can build with is lower, 1.94.1
  (`rust-version` in `Cargo.toml`), and the gate builds with exactly that, installing it as it needs;
- cargo-nextest and cargo-deny;
- anvil (Foundry 1.8.5) on the `PATH`: the script sets `OLOBOOK_REQUIRE_ANVIL=1`, so a missing anvil fails the tests
  that need it. No test reaches the internet.

## Contributing

[CONTRIBUTING.md](CONTRIBUTING.md) holds the code rules (R1 to R31), each with what enforces it.

## Licence

MIT, copyright Limitorder Technology Pte. Ltd. ([LICENSE](LICENSE)).
