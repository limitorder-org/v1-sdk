#!/usr/bin/env bash
# Counts and refusals over the Rust sources:
#   R5   no module named utils, helpers, common or misc;
#   R16  anyhow only in binaries;
#   R20  no #[allow] (use #[expect(lint, reason = "...")]), no #[ignore] without its reason;
#   R31  test seams are named *_for_test, live in a cfg(test)-gated test_support module, and no non-dev dependency
#        enables the test-support feature;
#   R18  each saturating_* or wrapping_* call in the core's non-test code has a comment within the 8 lines above it
#        (or on its line) saying why it cannot cross its bound, or why wrapping is the defined arithmetic.
# It prints the counts of TODO, #[ignore], #[allow] and #[expect] (by lint), and the core's saturating and wrapping
# calls with their places.
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"

status=0
fail() { printf '%s\n' "$1" >&2; status=1; }

files=$(git ls-files --cached --others --exclude-standard -- '*.rs' | while IFS= read -r f; do [ -f "$f" ] && echo "$f"; done)
manifests=$(git ls-files --cached --others --exclude-standard -- 'crates/*/Cargo.toml')

count() { # pattern
  if [ -z "$files" ]; then echo 0; return; fi
  printf '%s\n' "$files" | xargs grep -hoE "$1" | wc -l | tr -d ' '
}

# R5
if hits=$(printf '%s\n' "$files" | grep -E '(^|/)(utils|helpers|common|misc)(\.rs|/)'); then
  fail "R5: modules named after no domain:"$'\n'"$hits"
fi
if [ -n "$files" ] && hits=$(printf '%s\n' "$files" | xargs grep -nE '^[[:space:]]*(pub(\([a-z]+\))? )?mod (utils|helpers|common|misc)\b'); then
  fail "R5: modules named after no domain:"$'\n'"$hits"
fi

# R16
for manifest in $manifests; do
  dir=$(dirname "$manifest")
  if [ ! -f "$dir/src/main.rs" ] && [ ! -d "$dir/src/bin" ] && grep -qE '^anyhow' "$manifest"; then
    fail "R16: $manifest is a library and depends on anyhow"
  fi
done

# R20
if [ -n "$files" ] && hits=$(printf '%s\n' "$files" | xargs grep -nE '#!?\[allow\('); then
  fail "R20: #[allow] (use #[expect(lint, reason = \"...\")]):"$'\n'"$hits"
fi
if [ -n "$files" ] && hits=$(printf '%s\n' "$files" | xargs grep -nE '#\[ignore\]'); then
  fail "R20: #[ignore] without its reason (#[ignore = \"...\"]):"$'\n'"$hits"
fi

# R31
if [ -n "$files" ] && hits=$(printf '%s\n' "$files" | xargs grep -nE 'fn [a-z0-9_]+_for_test\b' | grep -vE '(^|/)test_support(\.rs|/[a-z_]+\.rs):'); then
  fail "R31: a *_for_test function outside a test_support module:"$'\n'"$hits"
fi
if [ -n "$files" ] && hits=$(printf '%s\n' "$files" | xargs grep -nE -B1 '^[[:space:]]*(pub\(crate\) )?mod test_support;' | grep -E 'mod test_support;' ); then
  while IFS= read -r hit; do
    file=${hit%%:*}
    if ! grep -B1 -E '^[[:space:]]*(pub\(crate\) )?mod test_support;' "$file" | head -1 | grep -qE '#\[cfg\((test|any\(test, feature = "test-support"\))\)\]'; then
      fail "R31: $file declares test_support without #[cfg(test)] or #[cfg(any(test, feature = \"test-support\"))]"
    fi
  done <<< "$hits"
fi
for manifest in $manifests; do
  if awk '/^\[/{ normal = ($0 ~ /^\[(target\..*\.)?(build-)?dependencies\]$/) } normal && /test-support/' "$manifest" | grep -q .; then
    fail "R31: $manifest enables test-support in a non-dev dependency"
  fi
done

# R18: the core's non-test code is every .rs file under crates/olobook-core/src but the test files, cut at its inline
# `mod tests {` (always a file's last item).
core_bounded=$(git ls-files --cached --others --exclude-standard -- 'crates/olobook-core/src/*.rs' \
  | grep -vE '(^|/)(tests\.rs|test_support\.rs)$|/tests/|/test_support/' \
  | while IFS= read -r f; do [ -f "$f" ] && echo "$f"; done \
  | xargs awk '
      FNR == 1 { delete recent }
      /^mod tests \{/ { nextfile }
      { recent[FNR] = $0 }
      /(saturating|wrapping)_[a-z]+/ {
        commented = ($0 ~ /\/\//)
        for (i = FNR - 8; i < FNR && !commented; i++) if ((i in recent) && recent[i] ~ /^[ \t]*\/\//) commented = 1
        n = gsub(/(saturating|wrapping)_[a-z]+/, "&")
        printf "%s:%d:%d:%s\n", FILENAME, FNR, n, (commented ? "ok" : "uncommented")
      }')
if hits=$(printf '%s\n' "$core_bounded" | grep ':uncommented$'); then
  fail "R18: a saturating or wrapping call without a comment saying why it is bounded:"$'\n'"$hits"
fi
bounded_total=$(printf '%s\n' "$core_bounded" | awk -F: 'NF >= 3 { n += $3 } END { print n + 0 }')

echo "markers: TODO $(count 'TODO|FIXME|XXX'), #[ignore] $(count '#\[ignore'), #[allow] $(count '#!?\[allow\('), #[expect] $(count '#!?\[expect\(')"
if [ -n "$files" ]; then
  printf '%s\n' "$files" | xargs grep -hoE '#!?\[expect\([a-z_:]+' | sed -E 's/#!?\[expect\(//' | sort | uniq -c | sed 's/^/  expect /' || true
fi
echo "markers: core non-test saturating_/wrapping_ calls: $bounded_total"
printf '%s\n' "$core_bounded" | awk -F: 'NF >= 3 { printf "  %s:%s (%s)\n", $1, $2, $3 }'
if [ "$status" -eq 0 ]; then echo "markers: ok"; fi
exit "$status"
