#!/usr/bin/env bash
# The gate of the Rust workspace (CONTRIBUTING.md): the checks of the tree as it is, which need neither the
# repository's history nor anything outside it. A change is done when it passes. Every step fails the run; none is
# skipped. Tests that need anvil fail when it is missing.
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"

export OLOBOOK_REQUIRE_ANVIL=1

step() { printf '\n== check: %s ==\n' "$1"; }

step "rustfmt"
cargo fmt --all --check

step "clippy"
cargo clippy --workspace --all-targets --locked -- -D warnings

step "tests (nextest)"
cargo nextest run --workspace --locked

step "doctests"
cargo test --workspace --doc --locked

step "cargo-deny"
cargo deny --locked check --hide-inclusion-graph

# The alloy feature (olobook-sdk's signer::alloy), which the steps above leave off: its adapter linted and tested, and
# the aws_kms example, which needs it, compiled.
step "the alloy feature: clippy"
cargo clippy -p olobook-sdk --features alloy --all-targets --locked -- -D warnings

# libtest's filter, not nextest's: the one nextest run above is the gate's whole run.
step "the alloy feature: tests"
cargo test -p olobook-sdk --features alloy --lib --locked -- alloy

# The declared minimum Rust version (R32): the library crates built with exactly it, on a toolchain it installs.
step "minimum Rust version (R32)"
scripts/check/msrv.sh

step "core layers (R1)"
scripts/check/layers.sh

step "core on wasm32 (R2)"
cargo check -p olobook-core --target wasm32-unknown-unknown --locked

step "core dependency tree (R2)"
scripts/check/core-deps.sh

step "file lengths (R7)"
scripts/check/lines.sh

step "spec references (R4, R27)"
scripts/check/spec-map.sh --check

step "markers (R5, R16, R18, R20, R28, R31)"
scripts/check/markers.sh

printf '\n== check: ok ==\n'
