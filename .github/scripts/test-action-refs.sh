#!/usr/bin/env bash
#
# Self-test of the check of the action references, which nuc.toml declares as
# 'nuc sense action-refs --require major-tag'.
#
# The decision is the project's: the workflows reference each action by its major tag, which
# Dependabot keeps current. The template's sensor script and its self-test left with scripts/ in
# template release v0.15.0, and nuc ports the sensor. These cases hold that the call nuc.toml
# declares decides the form the ADR chose: a tree of throwaway workflows on major tags with a
# github-actions entry of Dependabot passes, and a full version tag, a commit SHA, a branch, or a
# missing Dependabot entry fails. The last case runs the call on this repository.
#
# Verifies: OPS-actions-by-major-tag
# Inputs: nuc.toml .github/workflows/ .github/dependabot.yml
#
# Usage:
#     .github/scripts/test-action-refs.sh
# Exit code 0 when every case passes, 1 otherwise. Without nuc on PATH it fails, as the gate that
# runs it needs nuc too.

set -uo pipefail

# shellcheck source-path=SCRIPTDIR source=../../scripts/lib/bash.sh
source "$(dirname "${BASH_SOURCE[0]}")/../../scripts/lib/bash.sh"
# shellcheck source-path=SCRIPTDIR source=../../scripts/lib/selftest.sh
source "$(dirname "${BASH_SOURCE[0]}")/../../scripts/lib/selftest.sh"

command -v nuc > /dev/null \
  || { echo "Action references self-test FAILED: nuc is not on PATH." >&2; exit 1; }

# tree <name> <uses> [dependabot] — a throwaway repository with one workflow whose step uses the
# action reference <uses>, and with a github-actions entry of Dependabot unless the third argument
# is 'none'; prints its path.
tree() {
  local dir="$work/$1"
  mkdir -p "$dir/.github/workflows"
  git -C "$dir" init -q
  fixture "$dir"
  printf 'minimum = "0.13.0"\nrules = []\n' > "$dir/nuc.toml"
  printf '%s\n' 'on: push' 'jobs:' '  a:' '    runs-on: ubuntu-latest' '    steps:' \
    "      - uses: $2" > "$dir/.github/workflows/x.yml"
  if [[ "${3:-}" != none ]]; then
    printf '%s\n' 'version: 2' 'updates:' '  - package-ecosystem: github-actions' \
      '    directory: /' '    schedule:' '      interval: weekly' > "$dir/.github/dependabot.yml"
  fi
  printf '%s' "$dir"
}

# decided <dir> — the call of nuc.toml on the tree passes; refused <dir> — it fails with exit 1.
# shellcheck disable=SC2317,SC2329 # run by check
decided() { nuc sense action-refs --repo "$1" --require major-tag > /dev/null 2>&1; }
# shellcheck disable=SC2317,SC2329 # run by check
refused() { nuc sense action-refs --repo "$1" --require major-tag > /dev/null 2>&1; (($? == 1)); }

check "a major tag with Dependabot passes" decided "$(tree major actions/checkout@v4)"
check "a full version tag fails" refused "$(tree full actions/checkout@v4.1.0)"
check "a commit SHA fails" \
  refused "$(tree sha actions/checkout@0123456789abcdef0123456789abcdef01234567)"
check "a branch fails" refused "$(tree branch actions/checkout@main)"
check "a major tag without Dependabot fails" refused "$(tree bare actions/checkout@v4 none)"
check "this repository's workflows pass" decided "$ROOT"

summary "Action references self-test"
