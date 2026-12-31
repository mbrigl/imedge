#!/usr/bin/env bash
#
# ShellCheck on the project's own shell scripts.
#
# Up to template release v0.14.5 the template's shell lint ran ShellCheck on every script of the
# tree. From v0.15.0 to v0.18.0 the template's table ShellCheck of nuc.toml linted the template's
# scripts by name. Since v0.19.0 the template ships none, the table ShellCheck of the bash floor
# lints the floor .agents/lib/bash.sh the project kept, and this check lints the project's own:
# the scripts scripts/lib/own.sh selects, every '*.sh' file git does not ignore but the
# template's. It reads them from git, so a new script of the project is linted from its first
# run, and no list of names drifts from the tree. It runs
# 'shellcheck -x' from the root, so a 'source' with a 'source-path' directive is followed as
# written, and prints each finding on a line of its own, in ShellCheck's gcc format, with the key
# '[shell/shellcheck:finding]'. Its cases are the table scripts/fixtures/check-shellcheck.txt.
#
# Usage:
#     scripts/check-shellcheck.sh [--root <dir>]
# The root defaults to this repository; scripts/test-check-shellcheck.sh passes fixtures.
# Exit code 0 when ShellCheck passes every script, 1 on a finding, on a root git cannot list, or
# without shellcheck on PATH, and 2 on an argument it does not read or a root that is no directory.

set -uo pipefail

# shellcheck source-path=SCRIPTDIR source=lib/bash.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/bash.sh"
# shellcheck source-path=SCRIPTDIR source=lib/own.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/own.sh"
# shellcheck source-path=SCRIPTDIR source=lib/root.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/root.sh"
usage="scripts/check-shellcheck.sh [--root <dir>]"
enter_root "${BASH_SOURCE[0]}" "$usage" "$@"
rest_args "${BASH_SOURCE[0]}" "$usage" 0 "${ARGS[@]}"

if ! own_scripts; then
  echo "ShellCheck: $ROOT is not a git repository — git lists the scripts it reads. [shell/shellcheck:unlisted]" >&2
  exit 1
fi
if ((${#OWN_SCRIPTS[@]} == 0)); then
  echo "ShellCheck passed: the project has no shell script of its own. [shell/shellcheck:none]"
  exit 0
fi
if ! command -v shellcheck > /dev/null; then
  echo "ShellCheck: shellcheck is not on PATH — install it (https://www.shellcheck.net); the Dev Container has it. [shell/shellcheck:missing]" >&2
  exit 1
fi

# One line per finding, '<file>:<line>:<column>: <level>: <message> [SC<code>]', with the key.
out="$(cd "$ROOT" && shellcheck -x -f gcc -- "${OWN_SCRIPTS[@]}" 2>&1)"; rc=$?
if ((rc != 0)); then
  n=0
  while IFS= read -r line; do
    [[ -n "$line" ]] || continue
    echo "$line [shell/shellcheck:finding]"
    n=$((n + 1))
  done <<< "$out"
  if ((n == 0)); then
    echo "ShellCheck failed with exit $rc and printed nothing; run it by hand on the project's own scripts. [shell/shellcheck:failed]" >&2
  else
    echo "ShellCheck failed on $n finding(s) of the project's own scripts, exit $rc; fix each, or disable it on its line with its reason. [shell/shellcheck:failed]" >&2
  fi
  exit 1
fi
n="${#OWN_SCRIPTS[@]}"
echo "ShellCheck passed: $n script$( ((n == 1)) || echo s) of the project's own read. [shell/shellcheck:passed]"
