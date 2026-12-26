#!/usr/bin/env bash
#
# Self-test of scripts/check-cited-commits.sh.
#
# Each case of scripts/fixtures/check-cited-commits.txt, which says its format, builds a throwaway
# git repository by the steps of its tree, runs the check against it, and asserts the exit code
# and, for a failing case, the line that names the finding.
#
# Verifies: NUC-checks-run-by-nuc
# Inputs: scripts/check-cited-commits.sh scripts/lib/ scripts/fixtures/check-cited-commits.txt
#
# Usage:
#     scripts/test-check-cited-commits.sh
# Exit code 0 when every case passes, 1 otherwise.

set -uo pipefail

# shellcheck source-path=SCRIPTDIR source=lib/selftest.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/selftest.sh"
CHECK="$ROOT/scripts/check-cited-commits.sh"
TABLE="$ROOT/scripts/fixtures/check-cited-commits.txt"

g() { git -C "$dir" -c user.name=t -c user.email=t@t -c commit.gpgsign=false "$@"; }

# object <name> — the SHA of the object the case named so; a name the case did not make stops
# the self-test.
declare -A objects
object() {
  [[ -n "$1" && -n "${objects[$1]:-}" ]] \
    || { echo "fixture table: '$1' names no object of the case '$name'" >&2; exit 2; }
  printf '%s' "${objects[$1]}"
}

# named <name> — a name for an object a step makes; an empty one stops the self-test.
named() {
  [[ "$1" =~ ^[a-z]+$ ]] \
    || { echo "fixture table: the step '$step' of '$name' names no object" >&2; exit 2; }
}

# expand <text> — the text with each '{<name>}' and '{<name>:<n>}' replaced by the first 7 or n
# hex digits of the object the case named so, and each '{<name>^}' by its first 7 or more in upper
# case, up to the first letter: 7 digits alone read the same in either case, and the case would
# then cite the commit, about once in 27 runs, as the hashes of its commits change with the clock.
expand() {
  local text="$1" sha digits match upper
  while [[ "$text" =~ \{([a-z]+)(:([0-9]+)|\^)?\} ]]; do
    match="${BASH_REMATCH[0]}" upper="${BASH_REMATCH[2]}"
    sha="$(object "${BASH_REMATCH[1]}")" || exit 2
    digits="${sha:0:${BASH_REMATCH[3]:-7}}"
    if [[ "$upper" == ^ ]]; then
      while [[ "$digits" =~ ^[0-9]+$ && ${#digits} -lt ${#sha} ]]; do
        digits="${sha:0:$((${#digits} + 1))}"
      done
      digits="${digits^^}"
    fi
    text="${text/"$match"/"$digits"}"
  done
  printf '%s' "$text"
}

mapfile -t lines < "$TABLE"
n=0
for line in "${lines[@]}"; do
  table_row "$line" '^(pass|fail) \| ' || continue
  IFS=$'\x1f' read -r want field name tree <<< "${line// | /$'\x1f'}"
  tree="${tree//$'\x1f'/ | }"
  n=$((n + 1))
  dir="$work/case-$n"
  mkdir -p "$dir"
  git -C "$dir" init -q -b main
  fixture "$dir"
  objects=()
  while IFS= read -r step; do
    word="${step%% *}" rest=""
    [[ "$step" != *" "* ]] || rest="${step#* }"
    case "$word" in
      commit)
        named "$rest"
        g commit -q --allow-empty -m "$rest"
        objects[$rest]="$(g rev-parse HEAD)" ;;
      branch) named "$rest"; g branch "$rest" ;;
      reset) sha="$(object "$rest")" || exit 2; g reset -q --soft "$sha" ;;
      tree) named "$rest"; objects[$rest]="$(g write-tree)" ;;
      tag)
        named "$rest"
        g tag -a -m "$rest" "$rest"
        objects[$rest]="$(g rev-parse "refs/tags/$rest")" ;;
      shallow) object "$rest" > "$dir/.git/shallow" ;;
      blob)
        named "${rest%% *}"
        objects[${rest%% *}]="$(printf '%s\n' "${rest#* }" | g hash-object -w --stdin)" ;;
      untracked)
        mkdir -p "$dir/$(dirname "${rest%% *}")"
        expand "${rest#* }" >> "$dir/${rest%% *}"; echo >> "$dir/${rest%% *}" ;;
      */*.* | *.*)
        mkdir -p "$dir/$(dirname "$word")"
        expand "$rest" >> "$dir/$word"; echo >> "$dir/$word"
        g add -- "$word" ;;
      *) echo "fixture table: the step '$step' of '$name' is none the table names" >&2; exit 2 ;;
    esac
  done <<< "${tree//; /$'\n'}"
  field="$(expand "$field")" || exit 2
  out="$(bash "$CHECK" --root "$dir" 2>&1)"; rc=$?
  table_case "$name" "$want" "$field" "$rc" "$out"
done

out="$(bash "$CHECK" --unknown 2>&1)"; rc=$?
check "an argument the check does not read exits 2" test "$rc" -eq 2

summary "Cited commits self-test"
