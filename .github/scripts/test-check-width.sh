#!/usr/bin/env bash
#
# Self-test of .github/scripts/check-width.sh.
#
# Each case of .github/scripts/fixtures/check-width.txt, which says its format, builds a
# throwaway git repository with a copy of the table, writes the files of its tree, runs the check
# against it, and asserts the exit code and, for a failing case, the line that names the finding. A
# fill of a text is built here and its width asserted, so that a case of 101 columns has 101.
#
# Verifies: NUC-checks-run-by-nuc
# Inputs: .github/scripts/ scripts/lib/
#
# Usage:
#     .github/scripts/test-check-width.sh
# Exit code 0 when every case passes, 1 otherwise.

set -uo pipefail

# shellcheck source-path=SCRIPTDIR source=../../.agents/lib/bash.sh
source "$(dirname "${BASH_SOURCE[0]}")/../../.agents/lib/bash.sh"
# shellcheck source-path=SCRIPTDIR source=../../scripts/lib/selftest.sh
source "$(dirname "${BASH_SOURCE[0]}")/../../scripts/lib/selftest.sh"
CHECK="$ROOT/.github/scripts/check-width.sh"
TABLE="$ROOT/.github/scripts/fixtures/check-width.txt"
export LC_ALL=C.UTF-8

# filled <text> — sets FILLED to the text with each fill '{words to <n>}' or '{letters to <n>}'
# put in, as the table says, or returns 1 on a fill that cannot reach its column.
filled() {
  local before after unit n
  if [[ ! "$1" =~ ^(.*)\{(words|letters)\ to\ ([0-9]+)\}(.*)$ ]]; then
    FILLED="$1"
    return 0
  fi
  before="${BASH_REMATCH[1]}" unit=" wrap" n="${BASH_REMATCH[3]}" after="${BASH_REMATCH[4]}"
  [[ "${BASH_REMATCH[2]}" == words ]] || unit="a"
  # The match is greedy: this is the last fill, and the text before it may hold another.
  filled "$before" || return 1
  before="$FILLED"
  ((${#before} < n)) || return 1
  while ((${#before} < n)); do before+="$unit"; done
  before="${before:0:n}"
  [[ "$before" != *" " ]] || before="${before%?}x"
  FILLED="$before$after"
}

# fills_to <text> <filled> — whether the text is filled as given.
# shellcheck disable=SC2317,SC2329 # run by check
fills_to() { filled "$1" && [[ "$FILLED" == "$2" ]]; }

# fills_width <text> <n> — whether the filled text has n characters.
# shellcheck disable=SC2317,SC2329 # run by check
fills_width() { filled "$1" && ((${#FILLED} == $2)); }

check "a fill of words reaches its column" fills_width "// A{words to 101}" 101
check "a fill of words ends in no space" fills_to "{words to 6}" " wrapx"
check "a fill of letters reaches its column" fills_to "// {letters to 9}x" "// aaaaaax"
check "a fill counts characters" fills_to "—{words to 3}" "— w"
check "each fill of a text is put in" fills_to "{letters to 2}x{words to 8}" "aax wrap"

mapfile -t lines < "$TABLE"
n=0
for line in "${lines[@]}"; do
  table_row "$line" '^(pass|fail) \| ' '^exclude \| ' || continue
  IFS=$'\x1f' read -r want field name tree <<< "${line// | /$'\x1f'}"
  tree="${tree//$'\x1f'/ | }"
  n=$((n + 1))
  dir="$work/case-$n"
  mkdir -p "$dir/.github/scripts/fixtures"
  cp "$TABLE" "$dir/.github/scripts/fixtures/"
  git -C "$dir" init -q
  fixture "$dir"
  while IFS= read -r step; do
    word="${step%% *}" rest=""
    [[ "$step" != *" "* ]] || rest="${step#* }"
    case "$word" in
      notable) rm "$dir/.github/scripts/fixtures/check-width.txt" ;;
      table) echo "$rest" >> "$dir/.github/scripts/fixtures/check-width.txt" ;;
      untracked)
        filled "${rest#* }" || { echo "fixture table: '$name' has a fill it cannot reach" >&2; exit 2; }
        mkdir -p "$dir/$(dirname "${rest%% *}")" && printf '%s\n' "$FILLED" >> "$dir/${rest%% *}" ;;
      *)
        filled "$rest" || { echo "fixture table: '$name' has a fill it cannot reach" >&2; exit 2; }
        mkdir -p "$dir/$(dirname "$word")"
        printf '%s\n' "$FILLED" >> "$dir/$word"
        git -C "$dir" add -- "$word" ;;
    esac
  done <<< "${tree//; /$'\n'}"
  out="$(bash "$CHECK" --root "$dir" 2>&1)"; rc=$?
  table_case "$name" "$want" "$field" "$rc" "$out"
done

out="$(bash "$CHECK" --unknown 2>&1)"; rc=$?
check "an argument the check does not read exits 2" test "$rc" -eq 2

summary "Width self-test"
