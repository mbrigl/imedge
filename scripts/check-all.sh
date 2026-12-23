#!/usr/bin/env bash
#
# Runs every consistency check this repository enforces, in one command.
#
# AGENTS.md §5 requires these checks to pass before pushing. The host's CI runs this script, once,
# in one job, with --ci (NUC-host-is-an-adapter §4); the rule docs/check-lists of check-docs.sh
# holds that every script under scripts/ runs here, and the check of the host's adapter holds that
# each gate job calls it and runs no script itself, and that the required status checks name that
# job. A script that runs on a human's instruction only is named on an '# On instruction:' line
# below, and a workflow that publishes rather than checks, such as a release, on a '# Not a gate:'
# line.
# The scripts of a host's adapter are not listed: the runner finds them in each subdirectory of
# scripts/host/ by their names, and one there that runs on instruction says so in its header
# (NUC-host-is-an-adapter §3, scripts/lib/host.sh). The runner names no host.
#
# Every check runs even after an earlier one fails, so a single run reports everything that is
# wrong instead of the first thing. The exit code is what a pre-push decision is made on.
#
# A check or self-test that passes shows its last line, its summary, and any line that says it
# skipped something, such as the shell lint without ShellCheck; so does a sensor run with
# --require, which is a check (NUC-checks-are-bash §4). A sensor shows its first line, the
# headline that says what it found, and how many more lines its report has, blank ones not
# counted. One that fails shows all it printed. A session reads every line a run prints, so a
# green run costs a line a check. With --verbose every check and sensor shows all it printed; the
# reviewer is handed that output. Each label is followed by the whole seconds the check ran, and
# the run names the slowest and its own time before its result, so a slow check or a slow
# platform shows in every run, CI's included, where the one job runs it with --verbose. A check
# skipped in changed mode shows no time.
#
# With --changed, a self-test (test-*.sh) runs only where the branch changed what it
# tests: the self-test itself or a path its '# Inputs:' header line names, changed in the working
# tree against the merge base with origin/main, else main, untracked files included. A path in
# that line is a file, or with a trailing '/' a directory. A self-test without the line or naming
# a path that does not exist runs, and so does everything on main or without such a merge base.
# The checks, the sensors, and a project's build, test, and lint always run. Where nuc is
# installed, the hooks run this list in this mode, by 'nuc gate --changed', before a push and on the
# conclusion of a conflicted merge (NUC-checks-are-bash §3). CI runs every self-test of a
# pull request that changes a path under scripts/, .agents/skills/, or .githooks/, and on main, so
# a change of a script is still decided before it reaches main; any other pull request runs a
# self-test by its inputs, as this mode does. A self-test that repeats the others, as its header
# says, runs by its inputs on every pull request.
#
# Pure bash + coreutils/git. The individual checks state their own dependencies — the shell lint
# needs ShellCheck and skips itself with a notice where it is missing.
#
# Usage:
#     scripts/check-all.sh [--changed] [--verbose] [--ci <target> <base> <head>]
#     (or: bash scripts/check-all.sh …)
# --ci <target> <base> <head> is how CI hands over the range of a pull request: the branch it goes
# into and the commits of its base and its head. The scripts that read a range get it, the
# tests-kept, binding ADRs, plain rules, and review binding sensors and the fixups check. An empty
# target is no pull request, as on a push or the weekly run, and the runner reads as without it.
# With a target, the paths the pull request changes decide which self-tests run, as said above.
# CHECK_ALL_JOBS=<n> runs at most n checks at once, 1 one after another; the default is the
# number of processors.
# One run holds a lock while it runs, and another waits for it; CHECK_ALL_LOCK=<dir> names the
# lock, by default /tmp/check-all-<uid>.lock: one path for every session of the user, whatever
# its environment.
# Exit code 0 when every check passes, 1 when any of them fails, 2 on an unknown argument, a --ci
# without its three values, or a CHECK_ALL_JOBS that is no number from 1 up.

set -uo pipefail

# shellcheck source-path=SCRIPTDIR source=lib/bash.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/bash.sh"
# shellcheck source-path=SCRIPTDIR source=lib/git.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/git.sh"
# shellcheck source-path=SCRIPTDIR source=lib/host.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/host.sh"

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

changed_mode=0
verbose=0
ci=()
usage="usage: scripts/check-all.sh [--changed] [--verbose] [--ci <target> <base> <head>]"
while (($#)); do
  case "$1" in
    --changed) changed_mode=1 ;;
    --verbose) verbose=1 ;;
    --ci)
      (($# >= 4)) || { echo "check-all: --ci wants a target, a base, and a head — $usage" >&2; exit 2; }
      ci=("$2" "$3" "$4")
      shift 3 ;;
    *) echo "check-all: unknown argument '$1' — $usage" >&2; exit 2 ;;
  esac
  shift
done

# The range of a pull request, which CI hands over with --ci, for the scripts that read one, each
# in the form it takes: the sensors the base, the review-binding sensor and the repeats check the
# base and the head, and the fixups check all three. The checkout of a pull request is the merge
# of its head into the target, which the sensors read as their head. Without the option, or with
# an empty target, as on a push or the weekly run, each reads as it does locally.
range_base=() range_review=() range_fixups=()
if [[ -n "${ci[0]:-}" ]]; then
  range_base=("${ci[1]}") range_review=("${ci[1]}" "${ci[2]}") range_fixups=("${ci[@]}")
fi

# The paths changed against the merge base with origin/main, else main, read once: the local
# main may lag the remote's, or a clone without the hooks may have moved it. On main, or without
# a merge base, changed mode is off and everything runs.
changed=()
if ((changed_mode)); then
  branch="$(git -C "$ROOT" symbolic-ref --short -q HEAD 2>/dev/null || true)"
  base="$(cd "$ROOT" && main_merge_base HEAD)"
  if [[ "$branch" == "main" || -z "$base" ]]; then
    changed_mode=0
  else
    # NUL-separated: on lines, git quotes a path with a special character, which then matches no
    # input.
    mapfile -d '' -t changed < <(
      git -C "$ROOT" diff -z --name-only --no-renames "$base" --
      git -C "$ROOT" ls-files -z --others --exclude-standard
    )
  fi
fi

# On a pull request, which CI names with --ci, a self-test runs as in changed mode, by the paths
# the pull request changes from its merge base with the target to the head checked out. A pull
# request that changes a path under scripts/, .agents/skills/, or .githooks/ runs every self-test:
# there an '# Inputs:' line that names too little would let a red self-test reach main. One whose
# header has a '# Repeats the others:' line runs the other self-tests again, so it costs about what
# they do, and it runs by its inputs on every pull request. Where the
# checkout is the merge of the head into the target, as CI's is, the first parent is the target
# as merged, which the base CI names may lag. A base that names no commit here runs every
# self-test, and the runner says so. A push to main and the weekly run name no pull request, and
# every self-test runs (NUC-checks-are-bash §6).
every_test=0
skipped_note="neither it nor its inputs changed against main"
if [[ -n "${ci[0]:-}" ]]; then
  changed_mode=0
  merged="$(git -C "$ROOT" rev-parse -q --verify 'HEAD^2^{commit}' 2>/dev/null)"
  if [[ -n "$merged" && "$merged" == "$(git -C "$ROOT" rev-parse -q --verify "${ci[2]}^{commit}" 2>/dev/null)" ]]; then
    base="$(git -C "$ROOT" rev-parse 'HEAD^1')"
  else
    base="$(git -C "$ROOT" merge-base "${ci[1]}" HEAD 2>/dev/null)"
  fi
  if [[ -z "$base" ]]; then
    echo "check-all: the base '${ci[1]}' names no commit here, so every self-test runs" >&2
  else
    mapfile -d '' -t changed < <(git -C "$ROOT" diff -z --name-only --no-renames "$base" HEAD --)
    changed_mode=1
    skipped_note="neither it nor its inputs changed in the pull request; the run on main runs it"
    for c in "${changed[@]}"; do
      case "$c" in
        scripts/* | .agents/skills/* | .githooks/*) every_test=1; break ;;
      esac
    done
  fi
fi

# needs_run <script> — whether a script runs in changed mode: it is no self-test, it names no
# inputs or one that does not exist, or a changed path is the self-test or one of its inputs. Where
# every self-test runs, so does each but one that repeats the others.
needs_run() {
  local script="$1" line path c
  local -a inputs
  [[ "${script##*/}" == test-*.sh ]] || return 0
  ((!every_test)) || grep -q '^# Repeats the others:' "$ROOT/$script" || return 0
  line="$(grep -m1 '^# Inputs:' "$ROOT/$script")" || return 0
  read -r -a inputs <<< "${line#"# Inputs:"}"
  ((${#inputs[@]})) || return 0
  for path in "${inputs[@]}"; do
    [[ -e "$ROOT/$path" ]] || return 0
  done
  for c in "${changed[@]}"; do
    [[ "$c" == "$script" ]] && return 0
    for path in "${inputs[@]}"; do
      if [[ "$path" == */ ]]; then
        [[ "$c" == "$path"* ]] && return 0
      else
        [[ "$c" == "$path" ]] && return 0
      fi
    done
  done
  return 1
}

# The checks run side by side, as many at once as the machine has processors, or as
# CHECK_ALL_JOBS says; 1 runs them one after another. Each writes to a file of its own, and the
# files are printed in the order of the list below, each as soon as its check and every check
# before it have ended, so the output reads as a run one after another would, and a check that
# fails in seconds is named before the slowest ends. A check therefore depends on no other and
# writes nowhere another reads: the self-tests build their fixtures in a directory of their own,
# and a run line added for a project's build keeps to the same. A runner stopped by a signal
# keeps what it printed, prints no further block, stops the checks it started, and waits for them;
# a TERM in the middle of a block may cut it short. What a check started in turn may outlive it.
max_jobs="${CHECK_ALL_JOBS:-$(nproc 2>/dev/null || getconf _NPROCESSORS_ONLN 2>/dev/null || echo 4)}"
if [[ ! "$max_jobs" =~ ^[1-9][0-9]*$ ]]; then
  echo "check-all: CHECK_ALL_JOBS is '$max_jobs', not a number of checks from 1 up" >&2
  exit 2
fi
out="$(mktemp -d)"
labels=() kinds=() pids=() running=0 shown=0
lock_held=0
# stop — on every exit, a signal's included: stop every job the runner still has, the one started
# an instant before included, wait for them, and remove their files.
# shellcheck disable=SC2317,SC2329 # run by the trap
stop() {
  local running_jobs
  running_jobs="$(jobs -p)"
  # shellcheck disable=SC2086 # one process id per word
  [[ -n "$running_jobs" ]] && kill $running_jobs 2>/dev/null
  wait
  rm -rf "$out"
  if ((lock_held)); then rm -rf "$lock"; fi
}
trap stop EXIT

# One run at a time per user and machine: a second run, such as a reviewer's beside an
# implementer's in another worktree, waits for the lock and says so, since two at once overload the
# machine until timed tests fail. The lock is a directory, which mkdir creates or refuses at once,
# on macOS too; it holds the process id of its run. A lock whose run has ended, killed before it
# removed it, is taken over. A run started beneath the run that holds it, such as a copy a
# self-test starts, inherits CHECK_ALL_LOCK_HOLDER and takes no lock.
lock="${CHECK_ALL_LOCK:-/tmp/check-all-$(id -u).lock}"
lock_said=0
if [[ -z "${CHECK_ALL_LOCK_HOLDER:-}" ]]; then
  until mkdir "$lock" 2>/dev/null; do
    holder="$(cat "$lock/pid" 2>/dev/null)"
    if [[ "$holder" =~ ^[0-9]+$ ]] && ! kill -0 "$holder" 2>/dev/null; then
      echo "check-all: takes over the lock $lock of run $holder, which has ended" >&2
      rm -rf "$lock"
      continue
    fi
    if ((!lock_said)); then
      echo "check-all: waits for run ${holder:-?} to end, which holds the lock $lock" >&2
      lock_said=1
    fi
    sleep 1
  done
  lock_held=1
  echo "$$" > "$lock/pid"
  export CHECK_ALL_LOCK_HOLDER="$$"
fi

# run <label> <script> [args...] — start one check, its output and exit code kept under $out. The
# subshell passes a TERM on to the check and waits for it, so stop() returns once each has ended.
# Its trap stands before the check starts. A TERM that comes before the subshell holds the
# check's process id, between the fork and '$!' included, is noted, and the subshell stops the
# check as soon as it holds the id: an exit there would leave the check running, orphaned. A check
# that has ended leaves the file <i>.done last, and each time the runner waits for a free job it
# shows what has ended (flush).
run() {
  local label="$1" script="$2" i="${#labels[@]}"
  shift 2
  labels+=("$label")
  kinds+=("$([[ "${script##*/}" == sensor-*.sh && " $* " != *" --require "* ]] && echo sensor || echo check)")
  if ((changed_mode)) && ! needs_run "$script"; then
    echo "skipped — $skipped_note" > "$out/$i"
    echo 0 > "$out/$i.rc"
    : > "$out/$i.done"
    pids+=("")
    return
  fi
  while ((running >= max_jobs)); do wait -n; running=$((running - 1)); flush; done
  {
    check="" stopped=0 start=$SECONDS
    trap 'stopped=1; [[ -z "$check" ]] || { kill "$check" 2>/dev/null; wait "$check"; exit 143; }' TERM
    bash "$ROOT/$script" "$@" > "$out/$i" 2>&1 &
    check=$!
    if ((stopped)); then kill "$check" 2>/dev/null; wait "$check"; exit 143; fi
    wait "$check"
    echo $? > "$out/$i.rc"
    echo $((SECONDS - start)) > "$out/$i.s"
    : > "$out/$i.done"
  } &
  pids+=("$!")
  running=$((running + 1))
}

failed=()
slowest="" slowest_s=-1
# show <i> — print the block of check i, as its kind and the mode say, and note its time and
# whether it failed.
show() {
  local i="$1" secs took last first more
  # The seconds the check ran, after its label; a check skipped in changed mode did not run.
  secs="$(cat "$out/$i.s" 2>/dev/null)" took=""
  if [[ -n "$secs" ]]; then
    took=" ($secs s)"
    ((secs > slowest_s)) && slowest="${labels[i]}" slowest_s="$secs"
  fi
  if [[ "$(cat "$out/$i.rc" 2>/dev/null)" != 0 ]]; then
    failed+=("${labels[i]}")
  elif ((!verbose)) && [[ "${kinds[i]}" == check ]]; then
    last="$(grep -v '^[[:space:]]*$' "$out/$i" | tail -n 1)"
    printf 'ok: %s%s%s\n' "${labels[i]}" "$took" "${last:+ — $last}"
    grep -iE 'skip' "$out/$i" | grep -vxF -- "$last" | sed 's/^/    /'
    return
  elif ((!verbose)); then
    first="$(grep -m1 -v '^[[:space:]]*$' "$out/$i")"
    more="$(grep -cv '^[[:space:]]*$' "$out/$i")"
    more=$((more - 1))
    printf 'sensor: %s%s%s%s\n' "${labels[i]}" "$took" "${first:+ — $first}" \
      "$( ((more > 0)) && echo " (+$more line$( ((more == 1)) || echo s); --verbose shows them)")"
    return
  fi
  printf '\n==> %s%s\n' "${labels[i]}" "$took"
  cat "$out/$i"
}

# flush — show, in the order of the list, each check not yet shown whose job has ended, up to
# the first that has not.
flush() {
  while ((shown < ${#labels[@]})) && [[ -e "$out/$shown.done" ]]; do
    show "$shown"
    shown=$((shown + 1))
  done
}

# The hooks pre-commit and pre-merge-commit run the documentation check by its label, by 'nuc gate
# --only "Documentation consistency"', so the label stays as it is.
run "Documentation self-test" scripts/test-check-docs.sh
run "Documentation consistency" scripts/check-docs.sh
run "Budget check self-test" scripts/test-check-budget.sh
run "Budget check" scripts/check-budget.sh
run "Boundary check self-test" scripts/test-check-boundary.sh
run "Boundary check" scripts/check-boundary.sh
run "Template setup self-test" scripts/test-template-setup.sh
run "Normalize map self-test" scripts/test-normalize-remap.sh
run "Normalize tree self-test" scripts/test-normalize-tree.sh
# The readiness script rebases a branch on a human's instruction, as step 7 of
# Integration branches in CONTRIBUTING.md; its self-test runs here.
# On instruction: scripts/ready-for-main.sh
run "Readiness script self-test" scripts/test-ready-for-main.sh
# The drop script moves main and deletes a branch on a human's instruction, as step 8 of the
# Integration branches of CONTRIBUTING.md; its self-test runs here.
# On instruction: scripts/drop-merged-branch.sh
run "Drop script self-test" scripts/test-drop-merged-branch.sh
# The description of the PHP hub's central schema, held to itself; given the clones of the PHP
# repositories, the same script compares it with them.
run "PHP hub schema self-test" scripts/test-check-php-hub-schema.sh
run "PHP hub schema" scripts/check-php-hub-schema.sh
# The tracked test data holds no value of the host it was made on: no path of the Dev
# Container, no host name, kernel, processor, or MAC address of the machine the check runs on.
run "Host values self-test" scripts/test-check-host-values.sh
run "Host values" scripts/check-host-values.sh
run "Cited commits self-test" scripts/test-check-cited-commits.sh
run "Cited commits" scripts/check-cited-commits.sh
run "ADR Applies to paths self-test" scripts/test-check-adr-applies-paths.sh
run "ADR Applies to paths" scripts/check-adr-applies-paths.sh
run "Traceability self-test" scripts/test-check-traceability.sh
run "Traceability" scripts/check-traceability.sh
run "Dev Container self-test" scripts/test-check-devcontainer.sh
run "Dev Container" scripts/check-devcontainer.sh
run "Tests-kept sensor self-test" scripts/test-sensor-tests-kept.sh
run "Tests-kept sensor" scripts/sensor-tests-kept.sh "${range_base[@]}"
run "Binding ADRs sensor self-test" scripts/test-sensor-binding-adrs.sh
run "Binding ADRs sensor" scripts/sensor-binding-adrs.sh "${range_base[@]}"
run "Plain rules sensor self-test" scripts/test-sensor-plain-rules.sh
run "Plain rules check" scripts/sensor-plain-rules.sh --require "${range_base[@]}"
run "Fixups check self-test" scripts/test-check-fixups.sh
run "Fixups check" scripts/check-fixups.sh "${range_fixups[@]}"
# No commit of the branch carries the message of another of its commits, as a retry with the
# message file of the commit before it does.
run "Repeats check self-test" scripts/test-check-repeats.sh
run "Repeats check" scripts/check-repeats.sh "${range_review[@]}"
run "Revision-due sensor self-test" scripts/test-sensor-revision-due.sh
run "Revision-due sensor" scripts/sensor-revision-due.sh
run "Plan frontier sensor self-test" scripts/test-sensor-plan-frontier.sh
run "Plan frontier sensor" scripts/sensor-plan-frontier.sh
run "Backlog sensor self-test" scripts/test-sensor-backlog.sh
run "Backlog sensor" scripts/sensor-backlog.sh
run "Test hooks sensor self-test" scripts/test-sensor-test-hooks.sh
run "Test hooks sensor" scripts/sensor-test-hooks.sh
run "Review binding sensor self-test" scripts/test-sensor-review-binding.sh
run "Review binding sensor" scripts/sensor-review-binding.sh "${range_review[@]}"
run "Work measures sensor self-test" scripts/test-sensor-work-measures.sh
run "Work measures sensor" scripts/sensor-work-measures.sh
run "Release notes sensor self-test" scripts/test-sensor-release-notes.sh
run "Release notes sensor" scripts/sensor-release-notes.sh
run "Rule load sensor self-test" scripts/test-sensor-rule-load.sh
run "Rule load sensor" scripts/sensor-rule-load.sh
# The red commits sensor runs the checks of every commit it reads and runs on a human's
# instruction for its cost (NUC-checks-are-bash §7); its self-test runs here.
# On instruction: scripts/sensor-red-commits.sh
run "Red commits sensor self-test" scripts/test-sensor-red-commits.sh
# The mutants sensor runs cargo-mutants on the functions a range of commits changed, a build and a
# run of a package's tests per mutant, on a human's instruction or where a ticket asks for it
# (NUC-checks-are-bash §7); its self-test runs here, and skips its mutating cases without
# cargo-mutants. mutants.yml runs it on the commits of the past week, on the maintainer's
# instruction, and reports and gates nothing.
# On instruction: scripts/sensor-mutants.sh
# Not a gate: .github/workflows/mutants.yml
run "Mutants sensor self-test" scripts/test-sensor-mutants.sh
run "Check runner self-test" scripts/test-check-all.sh
run "Git hooks self-test" scripts/test-git-hooks.sh
run "Hooks pin self-test" scripts/test-check-hooks.sh
run "Hooks pin" scripts/check-hooks.sh
run "Build script self-test" scripts/test-check-build.sh
run "Install check self-test" scripts/test-check-install.sh
# The installation changes the system it runs on: here it skips itself with a notice, and the
# build script runs it in CI, in a container of each distribution the specification names.
run "Install check" scripts/check-install.sh
# The release archives of a tag: release.yml builds them and drafts the release on GitHub; it
# publishes rather than checks (OPS-node-and-hub-released-apart).
# Not a gate: .github/workflows/release.yml
run "Release self-test" scripts/test-release.sh
# A workspace outside this repository builds the protocol crates at HEAD, offline from Cargo's
# cache, which must hold the release of async-snmp that this workspace patches away (G-13). CI's
# cache lacks it, so it runs on a human's instruction; NUC-checks-are-bash §7 names no such kind,
# which the maintainer decides. Its self-test runs here.
# On instruction: scripts/check-outside-consumer.sh
run "Outside consumer self-test" scripts/test-check-outside-consumer.sh
# The baseline benchmark runs for minutes against the PHP node, on a human's instruction only.
# On instruction: scripts/bench-baseline.sh
run "Benchmark self-test" scripts/test-bench-baseline.sh
run "Walks self-test" scripts/test-walks.sh
run "Build, test, and lint" scripts/check-build.sh
run "Shell lint self-test" scripts/test-check-shell.sh
run "Shell lint" scripts/check-shell.sh
# The adapter of each host (NUC-host-is-an-adapter §3): every self-test, check, and sensor of a
# subdirectory of scripts/host/, found by its name, but a sensor whose header says it runs on
# instruction. Deleting a host's subdirectory deletes its checks.
while IFS= read -r script; do
  host="${script#scripts/host/}"
  run "${host%%/*}: ${script##*/}" "$script"
done < <(host_scripts "$ROOT")

# The rest, in the order of the list: wait for each job that has not ended, then show it. A job
# the runner already took back while it waited for a free one is no longer its child, and its
# wait returns at once; should a later job have taken over its process id, the wait lasts until
# that job ends, which delays the block and changes nothing else.
for ((i = shown; i < ${#labels[@]}; i++)); do
  [[ -z "${pids[i]}" ]] || wait "${pids[i]}" 2>/dev/null
  show "$i"
done

printf '\n'
[[ -n "$slowest" ]] && echo "Slowest: $slowest, $slowest_s s; the run took $SECONDS s."
if ((${#failed[@]})); then
  echo "FAILED:" >&2
  printf '  - %s\n' "${failed[@]}" >&2
  exit 1
fi
echo "All checks passed."
