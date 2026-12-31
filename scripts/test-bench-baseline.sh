#!/usr/bin/env bash
#
# Self-test of scripts/bench-baseline.sh and the benchmark under bench/.
#
# The benchmark itself runs for hours and needs the PHP node, so this self-test decides what can
# be decided without them: the analysis of bench/analysis.py by its unit tests (every figure of
# Q-1 reported, two runs compared against 10 percent, the limiting resource named, a scenario
# without a recorded walk marked as simulated, the capacity search, the working directory, and
# the foreign load), the comparison of two reports that decides criterion 2 only for quiet runs
# of one boot, the comparison of two builds that fails only on a figure that got worse, the clock
# module of the simulator, the arguments the wrapper refuses and those it hands to the harness,
# and that the wrapper exits with the harness's exit code (OPS-baseline-benchmark-on-instruction
# §2).
#
# Verifies: Q-1 OPS-baseline-benchmark-on-instruction
# Inputs: scripts/bench-baseline.sh bench/ docs/SPECIFICATION.md
#
# Usage:
#     scripts/test-bench-baseline.sh
# Exit code 0 when every case passes, 1 otherwise.

set -uo pipefail

# shellcheck source-path=SCRIPTDIR source=lib/selftest.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/selftest.sh"
SCRIPT="$ROOT/scripts/bench-baseline.sh"

# shellcheck disable=SC2317,SC2329 # run by check
unit_tests() {
  python3 -B -m unittest discover -s "$ROOT/bench" -p 'test_*.py' 2> "$work/unit.log" \
    || { cat "$work/unit.log" >&2; return 1; }
}

# shellcheck disable=SC2317,SC2329 # run by check
clock_answers_milliseconds() {
  local out
  out="$(python3 -B -c '
import sys, time
sys.path.insert(0, sys.argv[1])
import clock
before = int(time.time() * 1000)
oid, tag, value = clock.variate("1.3.6.1.2.1.1.6.0", "4", "", nextFlag=False, exactMatch=True)
after = int(time.time() * 1000)
print("ok" if before <= int(value) <= after and tag == "4" else "bad", value)
' "$ROOT/bench/snmpsim")"
  [[ "$out" == ok* ]] || { echo "clock answered: $out" >&2; return 1; }
}

# shellcheck disable=SC2317,SC2329 # run by check
refuses() {
  local rc
  "$SCRIPT" "$@" > /dev/null 2>&1; rc=$?
  ((rc == 2)) || { echo "bench-baseline.sh $* exited $rc, not 2" >&2; return 1; }
}

# Writes a report with every figure at <value>, measured on <boot> with <other> cores of foreign
# load (default 0.1).
# shellcheck disable=SC2317,SC2329 # run by check
report() {
  python3 -B -c '
import json, sys
sys.path.insert(0, sys.argv[1])
import analysis
figures = {f["key"]: {"value": float(sys.argv[3]), "limited_by": "cpu", "evidence": "e"}
           for f in analysis.FIGURES}
json.dump({"hardware": {"boot_id": sys.argv[4], "kernel": "7.3.4"}, "figures": figures,
           "other_load_max_cores": float(sys.argv[5])}, open(sys.argv[2], "w"))
' "$ROOT/bench" "$1" "$2" "$3" "${4:-0.1}"
}

# shellcheck disable=SC2317,SC2329 # run by check
compare() {
  python3 -B "$ROOT/bench/baseline.py" compare "$@" > "$work/compare.out" 2>&1
}

# shellcheck disable=SC2317,SC2329 # run by check
one_boot_within_tolerance_passes() {
  report "$work/a.json" 100 boot-a && report "$work/b.json" 105 boot-a || return 1
  compare "$work/a.json" "$work/b.json" || { cat "$work/compare.out" >&2; return 1; }
  grep -q "criterion 2: met" "$work/compare.out"
}

# shellcheck disable=SC2317,SC2329 # run by check
disturbed_run_does_not_decide() {
  report "$work/a.json" 100 boot-a && report "$work/d.json" 100 boot-a 2.5 || return 1
  if compare "$work/a.json" "$work/d.json"; then
    echo "a disturbed run decided criterion 2" >&2
    return 1
  fi
  grep -q "criterion 2: NOT DECIDED: the second run was not quiet" "$work/compare.out" \
    || { cat "$work/compare.out" >&2; return 1; }
}

# shellcheck disable=SC2317,SC2329 # run by check
other_boot_is_refused() {
  report "$work/a.json" 100 boot-a && report "$work/c.json" 100 boot-b || return 1
  if compare "$work/a.json" "$work/c.json"; then
    echo "a comparison across boots passed" >&2
    return 1
  fi
  grep -q "refused: the runs ran on different boots" "$work/compare.out" \
    || { cat "$work/compare.out" >&2; return 1; }
}

# shellcheck disable=SC2317,SC2329 # run by check
other_boot_is_flagged_when_asked() {
  report "$work/a.json" 100 boot-a && report "$work/c.json" 100 boot-b || return 1
  if compare "$work/a.json" "$work/c.json" --across-boots; then
    echo "a comparison across boots decided criterion 2" >&2
    return 1
  fi
  if ! grep -q "criterion 2: NOT DECIDED: the runs ran on different boots" "$work/compare.out" \
    || ! grep -q "| stored_measurements_per_s |" "$work/compare.out"; then
    cat "$work/compare.out" >&2
    return 1
  fi
}

# shellcheck disable=SC2317,SC2329 # run by check
build_worse_fails_better_is_reported() {
  report "$work/a.json" 100 boot-a && report "$work/b.json" 120 boot-a || return 1
  if python3 -B "$ROOT/bench/baseline.py" compare-build "$work/a.json" "$work/b.json" \
    > "$work/build.out" 2>&1; then
    echo "a build whose latency rose 20 percent passed" >&2
    return 1
  fi
  local out="$work/build.out"
  if ! grep -q "| scenario_latency_p99_ms | 100.0 | 120.0 | +20.0% | WORSE |" "$out" \
    || ! grep -q "| polled_targets_per_s | 100.0 | 120.0 | +20.0% | better |" "$out"; then
    cat "$out" >&2
    return 1
  fi
}

check "the analysis passes its unit tests" unit_tests
check "two quiet reports of one boot within 10 percent meet criterion 2" \
  one_boot_within_tolerance_passes
check "a disturbed run does not decide criterion 2" disturbed_run_does_not_decide
check "two reports of different boots are refused" other_boot_is_refused
check "--across-boots compares them without deciding criterion 2" \
  other_boot_is_flagged_when_asked
check "a build worse beyond 10 percent fails, one that got better is reported" \
  build_worse_fails_better_is_reported
check "the clock module answers the wall clock in milliseconds" clock_answers_milliseconds
check "an unknown option is refused" refuses --fast
check "an option without its value is refused" refuses --steps
check "--runs without its value is refused" refuses --runs
check "a positional argument is refused" refuses report.json
# shellcheck disable=SC2317,SC2329 # run by check
refuses_valued() {
  local out rc
  out="$("$SCRIPT" "$1" 2>&1)"; rc=$?
  if ((rc != 2)) || [[ "$out" != "bench-baseline.sh: '$1' needs a value"* ]]; then
    echo "bench-baseline.sh $1 exited $rc: $out" >&2
    return 1
  fi
}
check "--hub-store without its value is refused as an option that takes one" refuses_valued --hub-store

# handed <arguments...> — the wrapper hands these arguments to bench/baseline.py run: a stand-in
# python3 first on PATH writes what it was given.
# shellcheck disable=SC2317,SC2329 # run by check
handed() {
  mkdir -p "$work/bin"
  printf '#!/usr/bin/env bash\nprintf "%%s\\n" "$@" > "%s/handed"\n' "$work" > "$work/bin/python3"
  chmod +x "$work/bin/python3"
  PATH="$work/bin:$PATH" bash "$ROOT/scripts/bench-baseline.sh" "$@" || return 1
  [[ "$(sed 1d "$work/handed" | tr '\n' ' ')" == "run $* " ]] \
    || { cat "$work/handed" >&2; return 1; }
}
check "the wrapper hands --hub-store and --hub-log-bin to the harness" \
  handed --node hub --hub-store mysql --hub-log-bin

# every_option_handed — each option of bench/baseline.py run, as its help lists it, passes the
# wrapper to the harness: an option that takes a value with one, a flag alone. --tolerance is the
# one left out, as criterion 2 fixes the share at 10 percent; the case below refuses it.
# shellcheck disable=SC2317,SC2329 # run by check
every_option_handed() {
  local help opt value args=()
  help="$(python3 -I "$ROOT/bench/baseline.py" run --help)" || return 1
  while read -r opt value; do
    [[ "$opt" != --tolerance ]] || continue
    args+=("$opt")
    [[ -z "$value" ]] || args+=(x)
  done < <(grep -oE '^  --[a-z0-9_-]+( [^ ]+)?' <<< "$help")
  ((${#args[@]} > 20)) || { echo "read only ${#args[@]} words from the harness's help" >&2; return 1; }
  handed "${args[@]}"
}
check "the wrapper hands every option of bench/baseline.py run to it" every_option_handed
check "--tolerance, which would move the share of criterion 2, is refused" refuses --tolerance

# passes_exit <code> — the wrapper exits with the code of bench/baseline.py run, so a missed
# criterion fails the run: a stand-in python3 first on PATH exits with the code.
# shellcheck disable=SC2317,SC2329 # run by check
passes_exit() {
  local rc
  mkdir -p "$work/bin"
  printf '#!/usr/bin/env bash\nexit %s\n' "$1" > "$work/bin/python3"
  chmod +x "$work/bin/python3"
  PATH="$work/bin:$PATH" bash "$ROOT/scripts/bench-baseline.sh" > /dev/null 2>&1; rc=$?
  ((rc == $1)) || { echo "bench-baseline.sh exited $rc where the harness exited $1" >&2; return 1; }
}
check "the wrapper exits 1 where the harness exits 1" passes_exit 1
check "the wrapper exits 0 where the harness exits 0" passes_exit 0

summary "Benchmark self-test"
