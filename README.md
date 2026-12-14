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
  adds no rule of its own. OloBook's backend is built on it, as are market makers and bots.
- **`crates/olobook-conformance`**: tests only, holding the core to the frozen data of `testdata/`.

The indexing service depends on `olobook-core` alone, the backend on `olobook-sdk`. Both pin a commit of this
repository as a git dependency:

```toml
olobook-core = { git = "https://github.com/limitorder-org/v1-sdk", rev = "<commit>" }
```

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
every module and test, and the markers; no test passes without a file it needs. It needs:

- the Rust toolchain of `rust-toolchain.toml` (1.100.0, with the wasm32 target), which rustup installs on the first
  cargo call;
- cargo-nextest and cargo-deny;
- anvil (Foundry 1.8.5) on the `PATH`: the script sets `OLOBOOK_REQUIRE_ANVIL=1`, so a missing anvil fails the tests
  that need it. No test reaches the internet.

## Contributing

[CONTRIBUTING.md](CONTRIBUTING.md) holds the code rules (R1 to R31), each with what enforces it.

## Licence

MIT, copyright Limitorder Technology Pte. Ltd. ([LICENSE](LICENSE)).
