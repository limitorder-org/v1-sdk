#!/usr/bin/env bash
# R4, R27: every module of olobook-core and olobook-sdk names the design sections it implements in its `//!` header,
# and every test names the sections its expected values come from in a `/// Spec:` line above it. Besides the
# indexing service's documents, sections cite the backend's, TRANSACTIONS and BACKEND_API (docs/spec/), and
# v1-periphery's by their short names (README.md, "References"): OLO_INDEXING for docs/OLO_INDEXING.md, OLO_ROUTER
# for docs/OLO_ROUTER.md, BROKER_HOSTING for docs/BROKER_HOSTING.md, IBROKER for src/broker/IBroker.sol.
#
#   spec-map.sh --check   fail on a module or test without its reference (default)
#   spec-map.sh --table   print "section<TAB>test" for every test, sorted: the documentation-to-tests map
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"

mode=${1:---check}
docs='(EVENTS|STATE|SCHEMA|SYNC|ALGORITHMS|ACCEPTANCE|VERIFICATION|CONFIG|API|TRANSACTIONS|BACKEND_API)(\.md)? [0-9]|OLO_INDEXING|OLO_ROUTER|BROKER_HOSTING|IBROKER|ARCHITECTURE'
status=0

rust_files() {
  git ls-files --cached --others --exclude-standard -- "$1" | while IFS= read -r f; do [ -f "$f" ] && echo "$f"; done
}

modules=0
while IFS= read -r file; do
  modules=$((modules + 1))
  if ! grep -E '^//!' "$file" | grep -qE "$docs"; then
    echo "R4: $file has no //! header naming the design sections it implements" >&2
    status=1
  fi
done < <(rust_files 'crates/olobook-core/src/*.rs'; rust_files 'crates/olobook-sdk/src/*.rs')

table=$(rust_files 'crates/*.rs' | xargs awk '
  function trim(s) { sub(/^[ \t]+/, "", s); return s }
  FNR == 1 { spec = ""; pending = 0 }
  { line = trim($0) }
  line ~ /^\/\/\/ Spec:/ { spec = line; sub(/^\/\/\/ Spec:[ ]*/, "", spec); next }
  line ~ /^\/\/\// { next }
  line ~ /^#\[test\]/ { pending = 1; next }
  line ~ /^#\[/ { next }
  line ~ /^(pub(\([a-z]+\))? )?fn / {
    if (pending) {
      name = line; sub(/^.*fn /, "", name); sub(/[(<].*/, "", name)
      if (spec == "") { printf "R27: %s: test %s has no /// Spec: line\n", FILENAME, name > "/dev/stderr"; bad = 1 }
      else { printf "%s\t%s::%s\n", spec, FILENAME, name }
    }
    spec = ""; pending = 0; next
  }
  { if (!pending) spec = "" }
  END { exit bad }
') || status=1

case "$mode" in
  --table) printf '%s\n' "$table" | sort ;;
  --check)
    tests=$(printf '%s\n' "$table" | grep -c . || true)
    if [ "$status" -eq 0 ]; then echo "spec references: ok ($modules core and sdk modules, $tests tests)"; fi
    ;;
  *) echo "usage: $0 [--check|--table]" >&2; exit 2 ;;
esac
exit "$status"
