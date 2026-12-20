#!/usr/bin/env bash
#
# Self-test of scripts/host/github/check-workflow-shell.sh.
#
# Each case of scripts/host/github/fixtures/check-workflow-shell.txt, which says its format, builds
# a throwaway git repository, writes the files of its tree, runs the check against it, and asserts
# the exit code and, for a failing case, the line that names the finding. One more case reads the
# repository's own checks.yml: the step that calls the check runner sets CHECK_BUILD_CI, without
# which CI would install in no distribution and stay green.
#
# Verifies: NUC-checks-are-bash
# Inputs: scripts/host/github/ scripts/lib/ .github/workflows/checks.yml
#
# Usage:
#     scripts/host/github/test-check-workflow-shell.sh
# Exit code 0 when every case passes, 1 otherwise.

set -uo pipefail

# shellcheck source-path=SCRIPTDIR source=../../lib/selftest.sh
source "$(dirname "${BASH_SOURCE[0]}")/../../lib/selftest.sh"
CHECK="$ROOT/scripts/host/github/check-workflow-shell.sh"
TABLE="$ROOT/scripts/host/github/fixtures/check-workflow-shell.txt"

mapfile -t lines < "$TABLE"
n=0
for line in "${lines[@]}"; do
  table_row "$line" '^(pass|fail) \| ' || continue
  IFS=$'\x1f' read -r want field name tree <<< "${line// | /$'\x1f'}"
  tree="${tree//$'\x1f'/ | }"
  n=$((n + 1))
  dir="$work/case-$n"
  mkdir -p "$dir"
  git -C "$dir" init -q
  fixture "$dir"
  while IFS= read -r step; do
    word="${step%% *}" rest=""
    [[ "$step" != *" "* ]] || rest="${step#* }"
    case "$word" in
      empty) ;;
      untracked)
        mkdir -p "$dir/$(dirname "${rest%% *}")"
        printf '%s\n' "${rest#* }" >> "$dir/${rest%% *}" ;;
      *)
        mkdir -p "$dir/$(dirname "$word")"
        printf '%s\n' "$rest" >> "$dir/$word"
        git -C "$dir" add -- "$word" ;;
    esac
  done <<< "${tree//; /$'\n'}"
  out="$(bash "$CHECK" --root "$dir" 2>&1)"; rc=$?
  table_case "$name" "$want" "$field" "$rc" "$out"
done

out="$(bash "$CHECK" --unknown 2>&1)"; rc=$?
check "an argument the check does not read exits 2" test "$rc" -eq 2

# sets_build_ci <workflow> — whether the step that calls the check runner sets CHECK_BUILD_CI to a
# value that is not empty.
# shellcheck disable=SC2317,SC2329 # run by check
sets_build_ci() {
  awk '/^      - / { runner = 0 }
    /^ +run: bash scripts\/check-all\.sh/ { runner = 1 }
    runner && /^          CHECK_BUILD_CI: [^ "\047#]/ { found = 1 }
    END { exit !found }' "$1"
}
workflow="$ROOT/.github/workflows/checks.yml"
check "the step that calls the check runner sets CHECK_BUILD_CI" sets_build_ci "$workflow"
grep -v CHECK_BUILD_CI: "$workflow" > "$work/without.yml"
sets_build_ci "$work/without.yml"; rc=$?
check "a workflow without CHECK_BUILD_CI is seen" test "$rc" -eq 1

summary "Workflow shell self-test"
