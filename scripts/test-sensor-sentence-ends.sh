#!/usr/bin/env bash
#
# Self-test of scripts/sensor-sentence-ends.sh.
#
# Each case of scripts/fixtures/sensor-sentence-ends.txt, which says its format, builds a
# throwaway git repository by the steps of its tree, runs the sensor against it, and asserts the
# exit code and the line that names the finding, or that no line names it.
#
# Verifies: NUC-checks-run-by-nuc
# Inputs: scripts/sensor-sentence-ends.sh scripts/lib/ scripts/fixtures/sensor-sentence-ends.txt scripts/fixtures/sensor-sentence-ends-readme-e91a0330.txt
#
# Usage:
#     scripts/test-sensor-sentence-ends.sh
# Exit code 0 when every case passes, 1 otherwise.

set -uo pipefail

# shellcheck source-path=SCRIPTDIR source=lib/selftest.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/selftest.sh"
SENSOR="$ROOT/scripts/sensor-sentence-ends.sh"
TABLE="$ROOT/scripts/fixtures/sensor-sentence-ends.txt"

refuse() { echo "fixture table: $1 (case '$name')" >&2; exit 2; }

mapfile -t lines < "$TABLE"
n=0
for line in "${lines[@]}"; do
  table_row "$line" '^pass \| ' || continue
  IFS=$'\x1f' read -r want field name tree <<< "${line// | /$'\x1f'}"
  tree="${tree//$'\x1f'/ | }"
  n=$((n + 1))
  dir="$work/case-$n"
  mkdir -p "$dir"
  git -C "$dir" init -q -b main
  fixture "$dir"
  while IFS= read -r step; do
    word="${step%% *}" rest=""
    [[ "$step" != *" "* ]] || rest="${step#* }"
    case "$word" in
      fixture)
        src="$ROOT/scripts/fixtures/${rest%% *}" dest="${rest#* }"
        [[ "$rest" == *" "* && -f "$src" && "${rest%% *}" != */* ]] \
          || refuse "'fixture $rest' names no fixture and path"
        mkdir -p "$dir/$(dirname "$dest")"
        cp -- "$src" "$dir/$dest"
        git -C "$dir" add -- "$dest" ;;
      untracked)
        mkdir -p "$dir/$(dirname "${rest%% *}")"
        printf '%s\n' "${rest#* }" >> "$dir/${rest%% *}" ;;
      *.md | *.txt)
        mkdir -p "$dir/$(dirname "$word")"
        printf '%s\n' "$rest" >> "$dir/$word"
        git -C "$dir" add -- "$word" ;;
      *) refuse "the step '$step' is none the table names" ;;
    esac
  done <<< "${tree// ;; /$'\n'}"
  out="$(bash "$SENSOR" --root "$dir" 2>&1)"; rc=$?
  table_case "$name" "$want" "$field" "$rc" "$out"
done

out="$(bash "$SENSOR" --unknown 2>&1)"; rc=$?
check "an argument the sensor does not read exits 2" test "$rc" -eq 2

summary "Sentence ends sensor self-test"
