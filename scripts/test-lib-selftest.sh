#!/usr/bin/env bash
#
# Self-test of the project's copy of scripts/lib/selftest.sh.
#
# The template's own copy of the library moved to .agents/lib/ with template release v0.15.0, and
# its table_case knows pass and fail only. The project's self-tests source the copy under
# scripts/lib/, whose table_case also takes usage, exit code 2, for an argument a script refuses,
# as the table scripts/fixtures/check-install.txt writes it. These cases hold that outcome and the
# refusals of the reader: a failing case that names no key, and an outcome it does not know.
#
# Inputs: scripts/lib/selftest.sh
#
# Usage:
#     scripts/test-lib-selftest.sh
# Exit code 0 when every case passes, 1 otherwise.

set -uo pipefail

# shellcheck source-path=SCRIPTDIR source=lib/selftest.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/selftest.sh"

# counted <outcome> <exit code> — whether table_case counts the case as passed.
# shellcheck disable=SC2317,SC2329 # run by check
counted() { (failed=0; table_case "a case" "$1" - "$2" "" 2>/dev/null; ((failed == 0))); }

check "a passing case holds on exit 0" counted pass 0
check "a usage case holds on exit 2" counted usage 2
check "a usage case does not hold on exit 1" eval '! counted usage 1'
check "a passing case does not hold on exit 2" eval '! counted pass 2'
(table_case "no key" fail - 1 "") 2>/dev/null
check "a failing case that names no key is refused" test "$?" -eq 2
(table_case "no outcome" skip - 0 "") 2>/dev/null
check "an outcome other than pass, fail, or usage is refused" test "$?" -eq 2

summary "Library self-test"
