#!/usr/bin/env bash
#
# Sensor: the mutants that survive in the functions a range of commits changed.
#
# It runs cargo-mutants on the head of the range, in a temporary worktree of that commit, on every
# function of a Rust file that a commit of the range changed: a function counts as changed when
# the range adds, changes, or removes a line of it. It lists each mutant that the tests of its
# package did not catch, and each one whose tests ran past the time limit. It reports and never
# fails on a survivor
# (OPS-cargo-tests-name-all-failures §12; .github/workflows/mutants.yml runs it weekly).
#
# A changed function is found by git: the diff of the range with the whole function around each
# change, read with the function names of git's driver for Rust, and every line of it given to
# cargo-mutants as changed, through its option --in-diff. A change outside a function, such as to
# a struct or a constant, marks the item around it as git's driver finds it; a mutant there is
# rare. A change to the doc comment or the attributes of a function alone marks the item before
# it, which holds those lines for git, and of the function itself only the three lines after the
# change. Each mutant's tests are those of the package it is in, with every feature on, since
# cargo-mutants mutates the code behind a feature too; the few mutants of code that only a feature
# turned off compiles, cfg(not(feature = ...)), are then reported as missed. The time limit of a
# mutant's tests is --timeout, else cargo-mutants' own: five times the tests of the unmutated
# tree, at least 20 seconds.
#
# It needs git, cargo, and cargo-mutants, and the tools the tests of the mutated packages need,
# as the checks job of .github/workflows/checks.yml installs them. It runs on a human's instruction
# or where a ticket asks for it before a hand-off, not in nuc gate or checks.yml: a
# run builds the workspace anew and runs the tests of a package once per mutant, and no clause
# of NUC-checks-run-by-nuc asks a project to declare a sensor of its own. The weekly run of
# .github/workflows/mutants.yml runs it on the commits of the past week on main, split over jobs
# by --shard, on the maintainer's instruction (decision 67 of 2026-12-07).
# scripts/test-sensor-mutants.sh runs it on a fixture crate, with the cases of
# scripts/fixtures/sensor-mutants.txt.
#
# Usage:
#     scripts/sensor-mutants.sh [--root <dir>] [--list] [--shard <k/n>] [--timeout <seconds>]
#                               [--output <dir>] [<base> [<head>]]
# The head defaults to HEAD, and the base to the merge base of the head with origin/main, else
# main; the working tree is not read.
#
#   --list           list the mutants of the changed functions, mutating none
#   --shard <k/n>    mutate only shard k of n, counted from 0, the mutants dealt round robin
#   --timeout <s>    the time limit of a mutant's tests, in seconds, instead of cargo-mutants' own
#   --output <dir>   keep cargo-mutants' lists of the outcomes (caught.txt, missed.txt,
#                    timeout.txt, unviable.txt, outcomes.json) in the directory, made if missing
#
# Each finding ends in its key:
#
#     <file>:<line>:<column>: <mutant> [mutants/survivor:missed]    the tests passed with it
#     <file>:<line>:<column>: <mutant> [mutants/survivor:timeout]   its tests ran past the limit
#     <file>:<line>:<column>: <mutant> [mutants/mutant:listed]      with --list
#     ... [mutants/range:unchanged]   the range changes no Rust file
#     ... [mutants/run:undecided]     cargo-mutants decided nothing, such as on a failing test
#
# Exit code 0 when cargo-mutants decided, survivors or not; 1 when it decided nothing, its log's
# last lines printed; 143 when a TERM stopped it, the lists so far kept where --output names; 2
# on an unknown argument, a root that is no git repository, a base or head that is no commit, no
# cargo-mutants, or no temporary directory.

set -uo pipefail

# shellcheck source-path=SCRIPTDIR source=lib/bash.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/bash.sh"
# shellcheck source-path=SCRIPTDIR source=lib/git.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/git.sh"
# shellcheck source-path=SCRIPTDIR source=lib/root.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/root.sh"

NAME="Mutants sensor"
usage="scripts/sensor-mutants.sh [--root <dir>] [--list] [--shard <k/n>] [--timeout <seconds>] [--output <dir>] [<base> [<head>]]"
enter_root "${BASH_SOURCE[0]}" "$usage" "$@"
set -- "${ARGS[@]}"
list=0 shard="" timeout="" keep=""
positional=()
while (($#)); do
  case "$1" in
    --list) list=1; shift ;;
    --shard|--timeout|--output)
      (($# >= 2)) || { echo "$NAME: '$1' needs a value — usage: $usage" >&2; exit 2; }
      case "$1" in
        --shard) shard="$2" ;;
        --timeout) timeout="$2" ;;
        --output) keep="$2" ;;
      esac
      shift 2 ;;
    *) positional+=("$1"); shift ;;
  esac
done
rest_args "${BASH_SOURCE[0]}" "$usage" 2 "${positional[@]}"
[[ -z "$shard" || "$shard" =~ ^[0-9]+/[1-9][0-9]*$ && "${shard%/*}" -lt "${shard#*/}" ]] \
  || { echo "$NAME: '--shard $shard' is no shard k/n with k below n — usage: $usage" >&2; exit 2; }
[[ -z "$timeout" || "$timeout" =~ ^[1-9][0-9]*$ ]] \
  || { echo "$NAME: '--timeout $timeout' is no number of seconds — usage: $usage" >&2; exit 2; }
if [[ -n "$keep" ]] && ! { mkdir -p -- "$keep" && keep="$(cd -- "$keep" && pwd)"; }; then
  echo "$NAME: '--output $keep' is no directory it can make." >&2
  exit 2
fi
git rev-parse --git-dir > /dev/null 2>&1 \
  || { echo "$NAME: '$ROOT' is no git repository." >&2; exit 2; }
resolve_change "$NAME" "${positional[0]:-}" "${positional[1]:-HEAD}" || exit 0
base="$(git rev-parse "$CHANGE_BASE^{commit}")" head="$(git rev-parse "$CHANGE_HEAD^{commit}")"

tmp="$(mktemp -d)" || { echo "$NAME: no temporary directory." >&2; exit 2; }
wt=""
# On exit the worktree this run made is removed with its entry, and the rest of its files.
# shellcheck disable=SC2317,SC2329 # run by the trap
cleanup() {
  [[ -z "$wt" ]] || git worktree remove --force "$wt" > /dev/null 2>&1
  rm -rf "$tmp"
}
trap cleanup EXIT

# The diff of the range's Rust files, each change with its whole function (-W), the functions as
# git's driver for Rust finds them, renames as a removal and an addition. Every context line of a
# hunk becomes a line removed and added again: cargo-mutants reads the lines a diff adds as the
# changed ones, and holds them against the head's files.
printf '*.rs diff=rust\n' > "$tmp/attributes"
git -c core.attributesFile="$tmp/attributes" diff -W --no-renames --no-color --no-ext-diff \
  "$base" "$head" -- '*.rs' \
  | awk '/^diff --git/ { hunk = 0 } /^@@/ { hunk = 1; print; next }
         hunk && /^ / { print "-" substr($0, 2); print "+" substr($0, 2); next } { print }' \
  > "$tmp/functions.diff"
range="$(git log -1 --format=%h "$base")..$(git log -1 --format=%h "$head")"
if [[ ! -s "$tmp/functions.diff" ]]; then
  echo "$NAME: $range changes no Rust file — nothing to mutate [mutants/range:unchanged]"
  exit 0
fi

cargo mutants --version > /dev/null 2>&1 \
  || { echo "$NAME: needs cargo-mutants: cargo install --locked cargo-mutants" >&2; exit 2; }

wt="$tmp/head"
git worktree add -q --detach "$wt" "$head" > /dev/null 2>&1 \
  || { wt=""; echo "$NAME: no worktree of $range." >&2; exit 2; }
args=(--dir "$wt" --in-diff "$tmp/functions.diff" --all-features --colors never)
[[ -z "$shard" ]] || args+=(--shard "$shard" --sharding round-robin)
if ((list)); then
  cargo mutants "${args[@]}" --list > "$tmp/list" 2> "$tmp/run.log" || {
    echo "$NAME: cargo-mutants could not list the mutants of $range [mutants/run:undecided]"
    tail -n 20 "$tmp/run.log" | sed 's/^/    /'
    exit 1
  }
  n="$(grep -c . "$tmp/list")"
  echo "$NAME: $range — $n mutant$( ((n == 1)) || echo s) in the functions it changed${shard:+, shard $shard}."
  sed 's/$/ [mutants\/mutant:listed]/; s/^/  - /' "$tmp/list"
  exit 0
fi
[[ -z "$timeout" ]] || args+=(--timeout "$timeout")
echo "$NAME: mutating the functions $range changed${shard:+, shard $shard}, in a worktree of its head …" >&2
out="$tmp/mutants.out"
# keep_lists — copy cargo-mutants' lists to the directory --output names, as far as they go.
keep_lists() {
  local f
  [[ -n "$keep" ]] || return 0
  for f in caught.txt missed.txt timeout.txt unviable.txt outcomes.json; do
    [[ ! -f "$out/$f" ]] || cp -- "$out/$f" "$keep/$f"
  done
}
# cargo-mutants runs in the background, so that a TERM, such as the one of a time limit around the
# sensor, stops the wait at once: it stops cargo-mutants, keeps the lists it has written so far,
# and exits 143.
child=""
trap '[[ -z "$child" ]] || { kill "$child" 2>/dev/null; wait "$child"; }; keep_lists; exit 143' TERM
cargo mutants "${args[@]}" --in-place --output "$tmp" --no-shuffle > "$tmp/run.log" 2>&1 &
child=$!
wait "$child"
rc=$?
child=""
keep_lists

# cargo-mutants exits 0 when every mutant was caught or did not build, 2 when one was missed, 3
# when one ran past its time limit, and otherwise when it decided nothing.
if ((rc != 0 && rc != 2 && rc != 3)); then
  echo "$NAME: cargo-mutants exited $rc and decided nothing on $range [mutants/run:undecided]"
  tail -n 20 "$tmp/run.log" | sed 's/^/    /'
  exit 1
fi
count() { grep -c . "$out/$1.txt" 2>/dev/null || true; }
echo "$NAME: $range${shard:+, shard $shard} — $(count caught) caught, $(count missed) missed, $(count timeout) timed out, $(count unviable) unviable."
sed 's/$/ [mutants\/survivor:missed]/; s/^/  - /' "$out/missed.txt" 2>/dev/null
sed 's/$/ [mutants\/survivor:timeout]/; s/^/  - /' "$out/timeout.txt" 2>/dev/null
exit 0
