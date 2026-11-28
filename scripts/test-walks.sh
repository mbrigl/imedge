#!/usr/bin/env bash
#
# Self-test of tools/walks/, the capture and anonymisation of SNMP walks.
#
# The capture needs an agent and runs on a maintainer's instruction against a device; this
# self-test decides what can be decided without one: the anonymisation by the unit tests of
# tools/walks/test_walks.py (no original left in a value, text, or index; the same replacement for
# the same original; each field of the checklist dropped and named in the report; a leak refused;
# MAC addresses in every column, index, and text; the index part alone rewritten; home paths;
# the curation; private files and a map without secrets; credentials off the command line; the
# output of net-snmp read; the walk around large tables), and the help a maintainer reads.
#
# Inputs: tools/walks/ scenarios/ profiles/
#
# Usage:
#     scripts/test-walks.sh
# Exit code 0 when every case passes, 1 otherwise.

set -uo pipefail

# shellcheck source-path=SCRIPTDIR source=lib/selftest.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/selftest.sh"

# shellcheck disable=SC2317,SC2329 # run by check
unit_tests() {
  python3 -B -m unittest discover -s "$ROOT/tools/walks" -p 'test_*.py' 2> "$work/unit.log" \
    || { cat "$work/unit.log" >&2; return 1; }
}

# shellcheck disable=SC2317,SC2329 # run by check
help_names_the_capture() {
  python3 -B "$ROOT/tools/walks/walks.py" capture --help > "$work/help.out" 2>&1 \
    || { cat "$work/help.out" >&2; return 1; }
  if ! grep -q -- "--profile" "$work/help.out" || ! grep -q -- "--raw" "$work/help.out"; then
    cat "$work/help.out" >&2
    return 1
  fi
}

# shellcheck disable=SC2317,SC2329 # run by check
refuses_a_name() {
  if python3 -B "$ROOT/tools/walks/walks.py" capture --profile generic --name 'Core 01' \
    -- -v 2c -c x 192.0.2.1 > "$work/name.out" 2>&1; then
    echo "a name with capitals and a space was taken" >&2
    return 1
  fi
}

check "the anonymisation passes its unit tests" unit_tests
check "the help of the capture names the profile and the raw directory" help_names_the_capture
check "a walk's name other than lower-case letters, digits, and - is refused" refuses_a_name
summary "Walks self-test"
