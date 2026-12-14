#!/usr/bin/env bash
# R2: olobook-core is pure computation. No async runtime, HTTP or database crate may enter its dependency tree,
# for any target (dev-dependencies are not part of what a dependent builds).
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"

banned='tokio|reqwest|sqlx|hyper'
tree=$(cargo tree -p olobook-core -e normal,build --target all --prefix none --format '{p}' --locked)
if hits=$(printf '%s\n' "$tree" | grep -E "^($banned) "); then
  printf 'R2: olobook-core depends on a banned crate:\n%s\n' "$hits" >&2
  exit 1
fi
echo "core dependency tree: ok ($(printf '%s\n' "$tree" | sort -u | wc -l | tr -d ' ') crates)"
