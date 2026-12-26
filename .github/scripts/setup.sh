#!/usr/bin/env bash
#
# The GitHub adapter's part of the template setup (TEMPLATE-SETUP.md), on the repository this
# script lives in: what the setup reads and removes of the adapter's own files, which the core's
# setup script of the setup-project skill names nowhere (NUC-host-is-an-adapter §5). A session
# runs the core's script first and then this one, with the same option.
#
# On instruction: --close removes the adapter's template files, so the script changes the
# repository instead of reporting on it (NUC-checks-run-by-nuc §5).
#
# --open changes nothing. It lists, one line each, step 6 while no job of
# .github/workflows/checks.yml that runs the checks sets a toolchain up beside the checkout, the
# install of nuc, and its gate step, and the README names a command to run. Once the setup file
# is gone it lists nothing.
#
# --close removes the issue template for findings about the template,
# .github/ISSUE_TEMPLATE/template-finding.md: a finding goes to the template's repository, not to
# the project's (NUC-template-learns-from-projects §6). Then it removes this script and its
# self-test, test-setup.sh beside it, and nothing else of .github/scripts/. It refuses while the
# README carries the template's title, so the template's own tree stays, and then removes
# nothing. It does not refuse once the setup file is gone, since the core's close removes it
# first.
#
# Pure bash + coreutils/grep/awk. Usage:
#     .github/scripts/setup.sh --open|--close
# Exit code 0 once the listing is printed or the close is done; 2 on no argument or any other,
# and on a close refused for the template's title.
set -uo pipefail

# shellcheck source-path=SCRIPTDIR source=../../.agents/lib/bash.sh
source "$(dirname "${BASH_SOURCE[0]}")/../../.agents/lib/bash.sh"

usage=".github/scripts/setup.sh --open|--close"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

# open_toolchain <dir> — step 6: no job of checks.yml that runs the checks through nuc gate has a
# step beside the checkout, the install of nuc, and its gate step, while the README names a
# command to run. A step is a list item under a job's 'steps:', and a job of the project's own
# that runs no gate step sets nothing up for it (NUC-host-is-an-adapter §4).
open_toolchain() {
  local wf="$1/.github/workflows/checks.yml" none
  [[ -f "$wf" ]] || return 0
  none="$(grep -cE '^- \*\*(Build|Test|Lint|Run):\*\* none$' "$1/README.md" 2>/dev/null)"
  ((none == 4)) && return 0
  awk 'function step_done() {
         if (step != "") {
           if (step ~ /run:[[:space:]]+nuc[[:space:]]+gate[[:space:]]/) gate = 1
           else if (step !~ /uses:[[:space:]]+(actions\/checkout|hivevm\/nuc-tools)@/) other = 1
         }
         step = ""
       }
       function job_done() {
         step_done(); if (gate && other) found = 1; gate = other = in_steps = 0
       }
       /^[[:space:]]*(#|$)/ { next }
       /^jobs:/ { j = 1; next }
       !j { next }
       /^  [a-z][a-z0-9_-]*:[[:space:]]*$/ { job_done(); next }
       /^    steps:[[:space:]]*$/ { in_steps = 1; next }
       /^    [a-z]/ { step_done(); in_steps = 0; next }
       in_steps && /^(    |      )- / { step_done(); step = $0; next }
       in_steps { step = step "\n" $0 }
       END { job_done(); exit !found }' "$wf" \
    || echo "  - step 6: the job of .github/workflows/checks.yml sets no toolchain up" \
      "before its gate step"
}

# open — list what is open of the adapter's part, nothing once the setup file is gone.
open() {
  [[ -f "$ROOT/TEMPLATE-SETUP.md" ]] || exit 0
  open_toolchain "$ROOT"
  exit 0
}

# close — the adapter's part of the close, once step 1 has given the project its own name.
close() {
  if grep -q '^# NUC — an Agentic' "$ROOT/README.md" 2>/dev/null; then
    echo "setup: the README still carries the template's title —" \
      "close the setup after step 1." >&2
    exit 2
  fi
  rm -f "$ROOT/.github/ISSUE_TEMPLATE/template-finding.md"
  # Last, this script and its self-test: bash runs main, the last line, already read.
  rm -f "$ROOT/.github/scripts/test-setup.sh" "$ROOT/.github/scripts/setup.sh"
  echo "The GitHub adapter's part of the setup closed."
  exit 0
}

# main <mode> — one mode, and nothing beside it.
main() {
  if (($# != 1)); then
    echo "setup: one of --open and --close, not '$*' — usage: $usage" >&2
    exit 2
  fi
  case "$1" in
    --open) open ;;
    --close) close ;;
    *) echo "setup: unknown argument '$1' — usage: $usage" >&2; exit 2 ;;
  esac
}

main "$@"
