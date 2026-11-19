#!/usr/bin/env bash
#
# Self-test of scripts/bench-baseline.sh and the benchmark under bench/.
#
# The benchmark itself runs for minutes and needs the PHP node, so this self-test decides what can
# be decided without them: the analysis of bench/analysis.py by its unit tests (every figure of
# Q-1 reported, two runs compared against 10 percent, the limiting resource named, a scenario
# without a recorded walk marked as simulated), the clock module of the simulator, and the
# arguments the wrapper refuses.
#
# Verifies: Q-1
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

check "the analysis passes its unit tests" unit_tests
check "the clock module answers the wall clock in milliseconds" clock_answers_milliseconds
check "an unknown option is refused" refuses --fast
check "an option without its value is refused" refuses --steps
check "a positional argument is refused" refuses report.json

summary "Benchmark self-test"
