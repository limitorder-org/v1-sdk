# Contributing to the Rust workspace

These are the code rules of the Rust workspace (`crates/`). Each names who enforces it: **clippy** (the lint
configuration in `Cargo.toml`, `clippy.toml`, `crates/olobook-core/clippy.toml` and `crates/olobook-core/src/lib.rs`),
**check.sh** (`scripts/check.sh` and its scripts in `scripts/check/`), or **review**. `scripts/check.sh` is the gate;
CI runs exactly it.

## Structure

- **R1.** `olobook-core`'s layers depend one way: `protocol` on nothing else in the crate, `state` on `protocol`
  only, `derived` on `protocol` and `state`, and `engine` on `protocol`, `state` and `derived`. Paths across modules
  are written `crate::<layer>::...`, never `super::super`. _check.sh (`layers.sh`)_
- **R2.** `olobook-core` is pure computation: no I/O, no async, no logging, no clock, no environment, no randomness.
  It builds for `wasm32-unknown-unknown`, and no async runtime, HTTP or database crate is in its dependency tree.
  _clippy (disallowed types and methods); check.sh (`core-deps.sh`, the wasm32 build)_
- **R3.** Every rule a client also runs is implemented once, in `olobook-core`. Services and SDKs persist and
  transport its outputs; they never re-derive them. _review_
- **R4.** Every module starts with a `//!` header naming the design sections it implements (`EVENTS.md 4.6`,
  `STATE.md 9.1`, `OLO_INDEXING 1.2`). _check.sh (`spec-map.sh`)_
- **R5.** Modules are named after their domain. No `utils`, `helpers`, `common` or `misc`. _check.sh (`markers.sh`)_
- **R6.** Items are `pub(crate)` unless the public API needs them. _clippy (`unreachable_pub`)_
- **R7.** A file above 500 lines is a warning, above 800 a failure; generated code and fixtures that must stay whole
  are listed in `scripts/check/lines.allow` with their reason. _check.sh (`lines.sh`)_
- **R8.** Generated code lives in a module of its own, says how it was generated, and is never edited by hand.
  _review_

## Functions and state

- **R9.** A function has at most 80 lines and 7 parameters. _clippy (`too_many_lines`, `too_many_arguments`)_
- **R10.** One event, one handler. A handler checks every condition of its section first and writes only after; an
  event that fails leaves the state exactly as it was (the journal undoes it at once as a backstop). _review;
  property tests_
- **R11.** The state changes only through the journal (STATE.md 6). The fields of `BookState` and
  `DeploymentState` are private; the reducer reads them through accessors and writes them only through the journal's
  setters. _Rust visibility; review_
- **R12.** Market and token ids, ticks, positions, versions, slots and ordinals are `#[repr(transparent)]` newtypes
  with exactly the encoding STATE.md 8.1 gives their integer. _review; encoding tests_
- **R13.** Domain states are enums, matched without `_ =>`. _clippy (`wildcard_enum_match_arm`, core)_
- **R14.** No `HashMap` or `HashSet` in the core: anything iterated is a `BTreeMap` or `BTreeSet` (STATE.md 1). The
  one exception, `BookState.token_ids` (never iterated, never encoded), carries an `#[expect]` with its reason.
  _clippy (`disallowed-types`)_
- **R15.** No floating point in the core. _clippy (`float_arithmetic`); review_

## Errors and arithmetic

- **R16.** Libraries define their errors as `thiserror` enums; `anyhow` only in binaries. _check.sh (`markers.sh`)_
- **R17.** An error carries its context: the block, log index and sub index of the log it came from. No error is
  swallowed: no `let _ =` on a result, no `.ok()` that drops one. _clippy (`let_underscore_must_use`); review_
- **R18.** Amounts use checked arithmetic, and every rounding function is named by its direction (`quote_down`,
  `quote_up`, `fee_down`, `floor`, `ceil`). A computation that would overflow is an error, never a value clamped to a
  bound or made up: no `saturating_*` or `wrapping_*` call stands in for a checked one. One is kept only with a
  comment beside it saying why its bound cannot be crossed (a value checked a line above, a constant) or that it is the
  defined arithmetic: the hashes are sums modulo 2^256, and an amount or a count no contract holds is held at its bound
  (EVENTS.md 1.5), by `held_add` and `held_next` alone. A capacity hint or an error's field may saturate with that
  comment. Prefer a few checked helpers over an `#[expect]` at each use. `markers.sh` prints the core's saturating and
  wrapping calls. _clippy (`arithmetic_side_effects`, `cast_*`, core); check.sh (`markers.sh`); review_
- **R19.** Outside tests: no `unwrap`, `expect`, `panic!`, `todo!`, `unimplemented!`, `dbg!`, `print!`, and no indexing
  or slicing that can panic in the core. _clippy_
- **R20.** Lints are silenced only with `#[expect(lint, reason = "...")]`, never `#[allow]`; `#[ignore]` carries its
  reason (`#[ignore = "..."]`). `markers.sh` prints the counts by lint. _clippy (`allow_attributes`,
  `allow_attributes_without_reason`); check.sh (`markers.sh`)_

## Simplicity

- **R21.** No premature abstraction: a trait with one implementation exists only as a test seam, and shared code is
  extracted at its third repetition, not before. _review_
- **R22.** No dead code, no commented-out code, no `todo!()`. _rustc; clippy; review_
- **R23.** Comments say why and cite the specification; every public item has a doc comment; names are the
  documents' words. _rustc (`missing_docs`, core); review_

## Services built on these crates

- **R24.** In async code: never hold a lock across an `.await`; channels are bounded; every network call has a
  timeout; every task stops on shutdown; heavy computation runs in `spawn_blocking`. _clippy
  (`await_holding_lock`); review_
- **R25.** Configuration comes only from the keys CONFIG.md lists; no magic numbers (a named constant cites the
  section it comes from). _review_
- **R26.** Logs use `tracing` with structured fields; secrets and RPC URLs are never logged. _review_

## Tests

- **R27.** Expected values come from the specification (worked out by hand) or from the oracle, never from the
  implementation's own output. Every test names the sections its values come from in a `/// Spec:` line.
  _review; check.sh (`spec-map.sh`)_
- **R28.** A test that needs an external tool fails when the tool is missing and `OLOBOOK_REQUIRE_<TOOL>=1` is set,
  as `scripts/check.sh` sets it; no test reaches the internet; `#[ignore]` needs its reason. A test never passes
  without a file it needs. _check.sh; review_
- **R31.** A test seam (a way to put a state together for a test) is named `*_for_test` and lives in a
  `test_support` module compiled only under `#[cfg(test)]` or a non-default `test-support` feature, which no
  non-dev dependency enables. _check.sh (`markers.sh`); the build_

## Dependencies and commits

- **R29.** A new dependency is justified in its commit message, and passes `cargo deny check` (licences, advisories,
  bans, sources). `deny.toml` ignores one advisory, RUSTSEC-2026-0387 (crypto-bigint 0.5, through k256 0.13, which
  alloy's signer crates use), held to elliptic-curve 0.13 and to an expiry date: it is removed, with the `k256` ban
  beside it, when alloy moves to k256 0.14 (alloy-rs/alloy#4445), and the check fails once it no longer matches.
  _check.sh (`cargo deny`); review_
- **R30.** The code, documentation and tests of one change are one change, which names the specification sections it
  follows, or says why none changed. _review_
- **R32.** The minimum Rust version is declared and built, not assumed: `rust-version` in `[workspace.package]` is the
  oldest compiler that builds `olobook-core` and `olobook-sdk`, with or without the `alloy` feature. Today it is 1.94.1,
  which alloy 2.8.0 declares and cargo enforces on a caller of the feature; the code itself builds on older compilers,
  down to 1.90, the lowest the other dependencies accept. `rust-toolchain.toml` is the development toolchain, newer, and
  is not the minimum. The gate builds both configurations with exactly the declared version, from `Cargo.lock`, with
  cargo's own check of the dependencies' `rust-version` on. Raising the minimum is a deliberate change of its own, made
  only when something needs it: a dependency bump that raises a dependency's `rust-version`, or a language or library
  feature the code uses that a release added. The change moves the declared value, the README's sentence that names it,
  and carries a CHANGELOG entry, since a caller on an older compiler can no longer build; the gate's step
  (`scripts/check/msrv.sh`) names the version it failed on. The minimum is lowered the same way, when a build on the
  lower version passes (`cargo +<version> check --locked -p olobook-core -p olobook-sdk [--features alloy]`), and not
  otherwise.
  _check.sh (`msrv.sh`); review_
