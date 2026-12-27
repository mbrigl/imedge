#!/usr/bin/env bash
#
# Self-test of scripts/sensor-test-hooks.sh.
#
# Each case of scripts/fixtures/sensor-test-hooks.txt, which says its format, builds a throwaway
# git repository by the steps of its tree, runs the sensor against it, and asserts the exit code
# and the line that names the finding, or that no line names it.
#
# Verifies: NUC-checks-run-by-nuc
# Inputs: scripts/sensor-test-hooks.sh scripts/lib/ scripts/fixtures/sensor-test-hooks.txt crates/
#
# Usage:
#     scripts/test-sensor-test-hooks.sh
# Exit code 0 when every case passes, 1 otherwise.

set -uo pipefail

# shellcheck source-path=SCRIPTDIR source=lib/selftest.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/selftest.sh"
SENSOR="$ROOT/scripts/sensor-test-hooks.sh"
TABLE="$ROOT/scripts/fixtures/sensor-test-hooks.txt"

refuse() { echo "fixture table: $1 (case '$name')" >&2; exit 2; }

# uncfg <file> <name> — drop the cfg of the feature testing among the attributes and doc comments
# above 'pub fn <name>' in the fixture's file.
uncfg() {
  local file="$dir/$1" at cfg="" i
  local -a body
  [[ -f "$file" ]] || refuse "'$1' is no file"
  at="$(grep -nE "^[[:space:]]*pub fn $2\(" "$file" | cut -d: -f1)"
  [[ "$at" =~ ^[0-9]+$ ]] || refuse "'$1' holds no one 'pub fn $2'"
  mapfile -t body < "$file"
  for ((i = at - 2; i >= 0; i--)); do
    [[ "${body[i]}" =~ ^[[:space:]]*(#\[|///) ]] || break
    [[ "${body[i]}" =~ ^[[:space:]]*#\[cfg\(feature\ =\ \"testing\"\)\][[:space:]]*$ ]] \
      && { cfg="$i"; break; }
  done
  [[ -n "$cfg" ]] || refuse "no cfg of the feature testing stands above 'pub fn $2' in '$1'"
  printf '%s\n' "${body[@]:0:cfg}" "${body[@]:cfg+1}" > "$file"
}

# expand <field> — the field with each '{fn:<name>}' replaced by '<file>:<line>' of the one
# 'pub fn <name>' under crates/*/src/ of the fixture.
expand() {
  local text="$1" found
  while [[ "$text" =~ \{fn:([A-Za-z_][A-Za-z0-9_]*)\} ]]; do
    found="$(cd "$dir" && grep -nE "^[[:space:]]*pub fn ${BASH_REMATCH[1]}\(" crates/*/src -r)"
    [[ -n "$found" && "$found" != *$'\n'* ]] || refuse "'${BASH_REMATCH[0]}' names no one function"
    text="${text/"${BASH_REMATCH[0]}"/"$(cut -d: -f1,2 <<< "$found")"}"
  done
  printf '%s' "$text"
}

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
      copy)
        [[ -n "$rest" ]] || refuse "'copy' names no directory"
        git -C "$ROOT" ls-files -z -- "$rest" | (cd "$ROOT" && tar --null -T - -cf -) \
          | tar -xf - -C "$dir" || refuse "'copy $rest' copied nothing"
        git -C "$dir" add -- "$rest" ;;
      uncfg) uncfg "${rest%% *}" "${rest#* }" ;;
      untracked)
        mkdir -p "$dir/$(dirname "${rest%% *}")"
        printf '%s\n' "${rest#* }" >> "$dir/${rest%% *}" ;;
      crates/*.rs)
        mkdir -p "$dir/$(dirname "$word")"
        printf '%s\n' "$rest" >> "$dir/$word"
        git -C "$dir" add -- "$word" ;;
      *) refuse "the step '$step' is none the table names" ;;
    esac
  done <<< "${tree// ;; /$'\n'}"
  field="$(expand "$field")" || exit 2
  out="$(bash "$SENSOR" --root "$dir" 2>&1)"; rc=$?
  table_case "$name" "$want" "$field" "$rc" "$out"
done

out="$(bash "$SENSOR" --unknown 2>&1)"; rc=$?
check "an argument the sensor does not read exits 2" test "$rc" -eq 2

summary "Test hooks sensor self-test"
