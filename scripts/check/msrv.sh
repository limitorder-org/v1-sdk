#!/usr/bin/env bash
# R32: the minimum Rust version the repository declares, `rust-version` of [workspace.package] in Cargo.toml, is the one
# the library crates build with. The check installs that toolchain if it is missing and builds olobook-core and
# olobook-sdk with it, with and without the `alloy` feature, from Cargo.lock (`--locked`), with cargo's own rust-version
# check on (no --ignore-rust-version), so a dependency that needs a newer compiler than the declared one fails it as it
# fails a caller's build. It fails when the code stops building on the declared minimum, which is when a change needs a
# newer compiler or the lock takes a dependency that does; the fix is to raise the declared value deliberately
# (CONTRIBUTING.md R32), never to skip the build. A declared value higher than what builds does not fail it: lowering
# is the same deliberate change, made when the minimum is measured again (R32).
#
# Usage: scripts/check/msrv.sh              build with the declared minimum
#        scripts/check/msrv.sh --print DIR  print the toolchain the workspace at DIR declares (what the tests read)
set -euo pipefail

# The declared version as a toolchain name: `1.94` is `1.94.0`, `1.94.1` is itself; anything else is refused.
declared_toolchain() { # directory of the workspace
  local file=$1/Cargo.toml version
  [ -r "$file" ] || { echo "R32: cannot read $file" >&2; return 1; }
  version=$(awk '
    /^\[/ { in_section = ($0 == "[workspace.package]"); next }
    in_section && $1 == "rust-version" && $2 == "=" { gsub(/"/, "", $3); print $3; exit }
  ' "$file")
  [ -n "$version" ] || { echo "R32: $file has no [workspace.package] rust-version" >&2; return 1; }
  case "$version" in
    [1-9].[0-9] | [1-9].[0-9][0-9] | [1-9].[0-9][0-9][0-9]) printf '%s.0\n' "$version" ;;
    [1-9].[0-9].[0-9]* | [1-9].[0-9][0-9].[0-9]* | [1-9].[0-9][0-9][0-9].[0-9]*) printf '%s\n' "$version" ;;
    *) echo "R32: '$version' is not a Rust version (1.94 or 1.94.1)" >&2; return 1 ;;
  esac
}

if [ "${1:-}" = --print ]; then
  [ "$#" -eq 2 ] || { echo "usage: scripts/check/msrv.sh [--print DIR]" >&2; exit 2; }
  declared_toolchain "$2"
  exit 0
fi
[ "$#" -eq 0 ] || { echo "usage: scripts/check/msrv.sh [--print DIR]" >&2; exit 2; }

cd "$(git rev-parse --show-toplevel)"
toolchain=$(declared_toolchain .)

# Its own target directory: the gate's builds are not disturbed, and these are of another compiler.
target_dir="${CARGO_TARGET_DIR:-target}/msrv"

# --no-self-update: only the toolchain is wanted; a no-op when it is installed
rustup toolchain install --profile minimal --no-self-update "$toolchain"
echo "== msrv: rustc $toolchain: cargo check -p olobook-core -p olobook-sdk"
cargo "+$toolchain" check --locked --target-dir "$target_dir" -p olobook-core -p olobook-sdk
echo "== msrv: rustc $toolchain: cargo check -p olobook-sdk --features alloy"
cargo "+$toolchain" check --locked --target-dir "$target_dir" -p olobook-sdk --features alloy
echo "msrv: olobook-core and olobook-sdk build on $toolchain, with and without the alloy feature"
