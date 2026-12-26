#!/usr/bin/env bash
#
# Self-test of scripts/check-repeats.sh.
#
# Each case builds a history in a throwaway git repository, runs the check against it with a
# range or none, and asserts the exit code and the key and data of the line that names a repeat.
# The cases stand in the table scripts/fixtures/check-repeats.txt, which says its format
# and what each case decides, so that a port of the check is held to them.
#
# Its other cases take the messages of pull request #43 of this repository from the table
# scripts/fixtures/check-repeats-pr-43.txt: a copy of them as it merged passes, and one in which
# 1058b715 carries the message of the commit before it, as it first did, fails naming it.
#
# Inputs: scripts/check-repeats.sh scripts/lib/ scripts/fixtures/
#
# Usage:
#     scripts/test-check-repeats.sh
# Exit code 0 when every case passes, 1 otherwise.

set -uo pipefail

# shellcheck source-path=SCRIPTDIR source=lib/selftest.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/selftest.sh"
CHECK="$ROOT/scripts/check-repeats.sh"
TABLE="$ROOT/scripts/fixtures/check-repeats.txt"

# g <dir> <git args...> — git in the fixture with an identity, so that commits need no config.
g() {
  local dir="$1"; shift
  fixture "$dir"
  git -C "$dir" -c user.name=fixture -c user.email=fixture@example.invalid "$@"
}

# repo <name> — a fixture repository on main with one commit, 'start', printed as its path.
repo() {
  local dir="$work/$1"
  mkdir -p "$dir"
  git -C "${dir:?}" init -q -b main
  g "$dir" commit -q --allow-empty -m start
  echo "$dir"
}

# step <dir> <step> — apply one step of a history to the fixture.
step() {
  local dir="$1" op arg
  read -r op arg <<< "$2"
  case "$op" in
    commit)
      if [[ "$arg" == *' / '* ]]; then
        g "$dir" commit -q --allow-empty -m "${arg%% / *}" -m "${arg#* / }"
      else
        g "$dir" commit -q --allow-empty -m "$arg"
      fi
      ;;
    tag) g "$dir" tag "$arg" ;;
    base) g "$dir" tag base ;;
    head) g "$dir" tag head ;;
    branch) g "$dir" checkout -q -b "$arg" ;;
    checkout) g "$dir" checkout -q "$arg" ;;
    merge) g "$dir" merge -q --no-ff -m merge "$arg" ;;
    drop) g "$dir" branch -q -D "$arg" ;;
    remote) g "$dir" update-ref refs/remotes/origin/main HEAD ;;
    detach) g "$dir" checkout -q --detach ;;
    *) echo "fixture table: unknown step '$op'" >&2; exit 2 ;;
  esac
}

# field_of <dir> <field> — the field with each datum '{<tag>}' replaced by the abbreviated hash of
# the commit the tag marks in the fixture.
field_of() {
  local dir="$1" field="$2" tag
  while [[ "$field" =~ \{([A-Za-z0-9_-]+)\} ]]; do
    tag="${BASH_REMATCH[1]}"
    field="${field//\{$tag\}/$(g "$dir" log -1 --format=%h "refs/tags/$tag")}"
  done
  echo "$field"
}

# table_cases <prefix> — run each case of the table against $CHECK.
table_cases() {
  local n=0 line want needle name argv history s d out rc
  local -a args
  while IFS= read -r line; do
    table_row "$line" "^(pass|fail) \\| " || continue
    n=$((n + 1))
    IFS=$'\x1f' read -r want needle name argv history <<< "${line// | /$'\x1f'}"
    args=()
    [[ "$argv" == - ]] || read -r -a args <<< "$argv"
    d="$(repo "$1-$n")"
    while IFS= read -r s; do [[ -z "$s" ]] || step "$d" "$s"; done <<< "${history//; /$'\n'}"
    out="$(bash "$CHECK" --root "$d" "${args[@]}" 2>&1)"; rc=$?
    table_case "$name" "$want" "$(field_of "$d" "$needle")" "$rc" "$out"
  done < "$TABLE"
  ((n > 0)) || { echo "FAIL: no case read from $TABLE" >&2; failed=$((failed + 1)); }
}
table_cases table

# --- pull request #43 -----------------------------------------------------------------------------

# put_message <dir> [<commit>] — commit the message copy_pr has read so far, as the commit $at,
# in the fixture; the commit given carries the message before its own.
put_message() {
  [[ -n "$at" ]] || return 0
  if [[ "$at" == "${2:-}" ]]; then
    printf '%s' "$previous" | g "$1" commit -q --allow-empty --cleanup=whitespace -F -
    g "$1" tag reworded
  else
    printf '%s' "$message" | g "$1" commit -q --allow-empty --cleanup=whitespace -F -
  fi
  previous="$message" message=""
}

# copy_pr <name> [<commit>] — a fixture repository whose branch above the tag 'base' carries each
# message of scripts/fixtures/check-repeats-pr-43.txt as an empty commit, in its order; the
# commit, by its hash in the table, carries the message before its own, as 1058b715 first did,
# and the tag 'reworded' marks it. Prints the path.
copy_pr() {
  local d message="" previous="" at="" line
  d="$(repo "$1")"
  g "$d" tag base
  g "$d" checkout -q -b feat/protocol-crates-extraction
  while IFS= read -r line || [[ -n "$line" ]]; do
    if [[ "$line" =~ ^===\ ([0-9a-f]{7,40})$ ]]; then
      put_message "$d" "${2:-}"
      at="${BASH_REMATCH[1]}"
    elif [[ -n "$at" ]]; then
      message+="$line"$'\n'
    elif [[ ! "$line" =~ ^[[:space:]]*(#|$) ]]; then
      echo "fixture table ${PR_TABLE#"$ROOT/"}: a line before the first message that is no comment: $line" >&2
      exit 2
    fi
  done < "$PR_TABLE"
  put_message "$d" "${2:-}"
  echo "$d"
}
PR_TABLE="$ROOT/scripts/fixtures/check-repeats-pr-43.txt"

d="$(copy_pr pr-43)"
check "the copy of pull request #43 carries its 18 commits" \
  test "$(g "$d" rev-list --count base..HEAD)" -eq 18
out="$(bash "$CHECK" --root "$d" base HEAD 2>&1)"; rc=$?
check "the range of pull request #43 as it merged passes" test "$rc" -eq 0
d="$(copy_pr pr-43-first 1058b715)"
check "the copy marks the commit that carries the message before its own" \
  test -n "$(g "$d" tag --list reworded)"
out="$(bash "$CHECK" --root "$d" base HEAD 2>&1)"; rc=$?
check "pull request #43 with 1058b715 under the message of 65d608f8 fails" test "$rc" -eq 1
check "it names the commit that carries the message before its own" \
  output_holds "$out" "[history/repeats:repeated] @ $(g "$d" log -1 --format=%h reworded)"

# --- arguments -----------------------------------------------------------------------------------

d="$(repo args)"
out="$(bash "$CHECK" --root "$d" nothing HEAD 2>&1)"; rc=$?
check "a base that names no commit is refused" test "$rc" -eq 2 -a -n "$out"
out="$(bash "$CHECK" --root "$d" HEAD nothing 2>&1)"; rc=$?
check "a head that names no commit is refused" test "$rc" -eq 2 -a -n "$out"
out="$(bash "$CHECK" --root "$d" a b c 2>&1)"; rc=$?
check "a third argument is refused" test "$rc" -eq 2
out="$(bash "$CHECK" --root "$d" --all 2>&1)"; rc=$?
check "an option it does not read is refused" test "$rc" -eq 2

# --- summary -------------------------------------------------------------------------------------

summary "Repeats check self-test"
