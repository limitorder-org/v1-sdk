#!/usr/bin/env bash
# R1: olobook-core's layers depend one way: protocol on nothing else in the crate, state on protocol only, derived on
# protocol and state, engine on protocol, state and derived. Paths across modules are written `crate::<layer>::...`
# (never `super::super`), which makes the direction a matter of grep.
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"

core=crates/olobook-core/src
status=0

forbid() { # directory, pattern, message
  local hits
  if [ -d "$1" ] && hits=$(grep -rnE "$2" "$1" --include='*.rs'); then
    printf 'R1: %s\n%s\n' "$3" "$hits" >&2
    status=1
  fi
}

forbid "$core/protocol" 'crate::(state|engine|derived)([^a-z_]|$)' "the protocol layer depends on no other layer"
forbid "$core/state" 'crate::(engine|derived)([^a-z_]|$)' "the state layer depends on the protocol layer only"
forbid "$core/derived" 'crate::engine([^a-z_]|$)' "the derived layer depends on the protocol and state layers only"
forbid "$core" 'super::super' "reach another module through a crate:: path, not super::super"

if [ "$status" -eq 0 ]; then echo "layers: ok"; fi
exit "$status"
