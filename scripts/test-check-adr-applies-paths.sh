#!/usr/bin/env bash
#
# Self-test of scripts/check-adr-applies-paths.sh.
#
# Each case of scripts/fixtures/check-adr-applies-paths.txt, which says its format, builds a
# throwaway git repository: main by the steps of its main, the branch 'work' by the steps of its
# work. It runs the check on 'work' with the case's base and head, if any, and asserts the exit
# code and, for a failing case, the line that names the finding. Two cases of its own hold the
# arguments the check refuses.
#
# Verifies: NUC-checks-run-by-nuc
# Inputs: scripts/check-adr-applies-paths.sh scripts/lib/ scripts/fixtures/check-adr-applies-paths.txt
#
# Usage:
#     scripts/test-check-adr-applies-paths.sh
# Exit code 0 when every case passes, 1 otherwise.

set -uo pipefail

# shellcheck source-path=SCRIPTDIR source=lib/selftest.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/selftest.sh"
CHECK="$ROOT/scripts/check-adr-applies-paths.sh"
TABLE="$ROOT/scripts/fixtures/check-adr-applies-paths.txt"

g() { git -C "$dir" -c user.name=t -c user.email=t@t -c commit.gpgsign=false "$@"; }

# adr <path> <applies to> — an accepted ADR with that Applies to.
adr() {
  mkdir -p "$(dirname "$1")"
  printf '# %s: X\n\n- **Status:** 🟢 accepted\n- **Applies to:** %s\n\n## Decision\n\nX.\n' \
    "$(basename "$1" .md)" "$2" > "$1"
}

# steps <steps> — run the steps of a list of the table in $dir.
steps() {
  local step word id rest
  [[ "$1" != - ]] || return 0
  while IFS= read -r step; do
    word="${step%% *}" rest="${step#* }" id="${rest%% *}"
    [[ "$step" == *" "* && -n "$id" ]] \
      || { echo "fixture table: the step '$step' of '$name' names nothing" >&2; exit 2; }
    case "$word" in
      adr) adr "$dir/docs/adr/$id.md" "${rest#* }"; g add -- "docs/adr/$id.md" ;;
      untracked) adr "$dir/docs/adr/$id.md" "${rest#* }" ;;
      status)
        sed "s/^- \*\*Status:\*\* .*/- **Status:** ${rest#* }/" "$dir/docs/adr/$id.md" \
          > "$dir/status.tmp" && mv "$dir/status.tmp" "$dir/docs/adr/$id.md"
        g add -- "docs/adr/$id.md" ;;
      delete) g rm -q -- "docs/adr/$id.md" ;;
      file)
        mkdir -p "$dir/$(dirname "$id")"
        printf '%s\n' "${rest#* }" > "$dir/$id"
        g add -- "$id" ;;
      *) echo "fixture table: the step '$step' of '$name' is none the table names" >&2; exit 2 ;;
    esac
  done <<< "${1//; /$'\n'}"
}

mapfile -t lines < "$TABLE"
n=0
for line in "${lines[@]}"; do
  table_row "$line" '^(pass|fail) \| ' || continue
  line="$(table_hyphens "$line")"
  IFS=$'\x1f' read -r want field name args main branch rest <<< "${line// | /$'\x1f'}"
  [[ -n "$branch" && -z "$rest" ]] \
    || { echo "fixture table: the case '$name' has no six fields" >&2; exit 2; }
  n=$((n + 1))
  dir="$work/case-$n"
  mkdir -p "$dir"
  git -C "$dir" init -q -b main
  fixture "$dir"
  steps "$main"
  g commit -q --allow-empty -m main
  g switch -q -c work
  steps "$branch"
  g commit -q --allow-empty -m work
  argv=()
  [[ "$args" == - ]] || read -ra argv <<< "$args"
  out="$(bash "$CHECK" --root "$dir" "${argv[@]}" 2>&1)"; rc=$?
  table_case "$name" "$want" "$field" "$rc" "$out"
done

out="$(bash "$CHECK" --unknown 2>&1)"; rc=$?
check "an argument the check does not read exits 2" test "$rc" -eq 2
out="$(bash "$CHECK" --root "$dir" no-such-base 2>&1)"; rc=$?
check "a base that does not resolve exits 2" test "$rc" -eq 2

summary "ADR Applies to paths self-test"
