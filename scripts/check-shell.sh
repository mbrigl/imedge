#!/usr/bin/env bash
#
# The shell check of the project's own scripts: ShellCheck, and the two rules of v0.14.5 that nuc
# does not port, shell/bash-floor and shell/root.
#
# Up to template release v0.14.5 the template's shell lint ran ShellCheck on every script of the
# tree, and its scripts/check-shell.sh held every script under scripts/ to its shell rules. nuc,
# which runs the checks from v0.15.0 on, ports the rules shell/mode, shell/sed-in-place, and
# shell/grep-q-pipefail, which nuc.toml names. From v0.15.0 to v0.18.0 the template's table
# ShellCheck of nuc.toml linted the template's scripts by name; since v0.19.0 the template ships
# none. This check holds the rest for the project's own scripts.
#
# It reads the project's own scripts, as scripts/lib/own.sh selects them: every '*.sh' file git
# does not ignore, but not one under .agents/ or .githooks/, the bash floor scripts/lib/bash.sh
# among them. It reads them from git, so a new script of the project is held from its first run,
# and no list of names drifts from the tree. A template release thus fails no rule on a file the
# project does not edit.
#
# ShellCheck. The check runs 'shellcheck -x' from the root on every script it reads, so a
# 'source' with a 'source-path' directive is followed as written. It prints each finding on a line
# of its own, in ShellCheck's gcc format, with the key '[shell/shellcheck:finding]'. Its cases are
# the table scripts/fixtures/check-shellcheck.txt.
#
# The rules. Two rules carry rule keys; their cases are the table
# scripts/fixtures/check-shell-rules.txt. They hold the project's own scripts: each scripts/*.sh,
# and with --adapter <dir>, the directory of the host's adapter below the root, each <dir>/*.sh of
# the project's own. The core names no adapter (NUC-host-is-an-adapter §5); nuc.toml passes it. The
# rules shell/bash-floor and shell/root start the scripts they hold, from an empty directory of
# their own and, for a script the root rule holds, with --root on it. A script is held only by a
# line of its own that asks for it, so a script without one is never started. One whose floor does
# not stop it, and that the root rule does not hold, such as a self-test, runs in full.
#
#   shell/bash-floor
#      A held script with a line that sources lib/bash.sh or lib/selftest.sh stops below bash 4.4
#      with exit 2, its file name, and both versions (NUC-checks-run-by-nuc §6), as
#      BASH_GUARD_VERSION=3.2 makes the floor believe.
#   shell/root
#      A held script but the self-tests calls enter_root of scripts/lib/root.sh on a line of its
#      own, and exits 2 with its file name on --verbose and on a --root that is no directory
#      (NUC-checks-run-by-nuc §6). Without --root it reads the repository two levels above
#      scripts/lib/. A finding names the call and the Project Layout of CONTRIBUTING.md, where a
#      project reads the rule. A script that declares a positional argument and changes into it
#      passes: the rule runs the script, and reads no cd in its text.
#      An option whose branch in the script reads a value after it, '$2', stands in the usage
#      string as '--<name> <value>', the one place enter_root reads which options take a value,
#      '[shell/root:valued]'. The branch is a case label '--<name>)', quoted or with alternatives
#      after it, or a test '== "--<name>"', and the value is read on its line or the four after it,
#      before ';;', a shift alone, 'set -- "${@:2}"', or a 'fi', 'done', or 'esac'; an option
#      shifted alone is a flag. One read as 'shift; x="$1"' is not seen. The usage is read from the
#      script's first line 'usage="', with usage_valued of scripts/lib/root.sh, as enter_root
#      reads it.
#
# The mode 100755 of each script is nuc's rule shell/mode, which holds those of the adapter, too.
#
# Usage:
#     scripts/check-shell.sh [--root <dir>] [--adapter <dir>] [--only <part>]
# The root defaults to this repository; scripts/test-check-shell.sh passes fixtures. --only runs
# one part, 'shellcheck' or 'rules', for the self-test's cases of that part; without it both run.
# The rules shell/bash-floor and shell/root start the scripts of the root they read.
# Exit code 0 when all scripts pass, 1 on a finding, on a root git cannot list, or when ShellCheck
# is not on PATH, and 2 on an argument it does not read or a root that is no directory.

set -uo pipefail

# shellcheck source-path=SCRIPTDIR source=lib/bash.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/bash.sh"
# shellcheck source-path=SCRIPTDIR source=lib/own.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/own.sh"
# shellcheck source-path=SCRIPTDIR source=lib/root.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/root.sh"
usage="scripts/check-shell.sh [--root <dir>] [--adapter <dir>] [--only <part>]"
enter_root "${BASH_SOURCE[0]}" "$usage" "$@"
set -- "${ARGS[@]}"
# The adapter's directory is a relative path below the root, not scripts/ itself.
adapter="" only=""
while (($#)); do
  case "$1" in
    --adapter)
      adapter="${2:-}" && adapter="${adapter%/}"
      if [[ -z "$adapter" || "$adapter" == /* || "/$adapter/" == */../* || "$adapter" == scripts ]]; then
        echo "check-shell.sh: '--adapter' needs a directory below the root, not '${2:-}' — usage: $usage" >&2
        exit 2
      fi
      shift 2
      ;;
    --only)
      only="${2:-}"
      if [[ "$only" != shellcheck && "$only" != rules ]]; then
        echo "check-shell.sh: '--only' needs shellcheck or rules, not '${2:-}' — usage: $usage" >&2
        exit 2
      fi
      shift 2
      ;;
    *) break ;;
  esac
done
rest_args "${BASH_SOURCE[0]}" "$usage" 0 "$@"

# held_script <path> — whether the rules with keys hold the script: one directly under scripts/,
# or one of the project's own directly under the adapter's directory.
held_script() {
  [[ "$1" == scripts/*.sh && "${1#scripts/}" != */* ]] && return 0
  [[ -n "$adapter" && "$1" == "$adapter"/*.sh && "${1#"$adapter"/}" != */* ]] || return 1
  ! template_script "$1"
}

# A list git cannot give is an error, not an empty gate.
if ! own_scripts; then
  echo "Shell check: $ROOT is not a git repository — git lists the scripts it reads. [shell/shellcheck:unlisted]" >&2
  exit 1
fi
if ((${#OWN_SCRIPTS[@]} == 0)); then
  echo "Shell check passed: the project has no shell script of its own. [shell/shellcheck:none]"
  exit 0
fi
count="${#OWN_SCRIPTS[@]}"
failed=0
# The empty directory the rules start the scripts from; removed on every exit, an interrupt too.
away=""
trap 'rm -rf "${away:-}"' EXIT

# part_shellcheck — ShellCheck on the scripts, as the header says; returns 1 on a finding.
part_shellcheck() {
  local out rc line n=0
  if ! command -v shellcheck > /dev/null; then
    echo "ShellCheck: shellcheck is not on PATH — install it (https://www.shellcheck.net); the Dev Container has it. [shell/shellcheck:missing]" >&2
    return 1
  fi
  # One line per finding, '<file>:<line>:<column>: <level>: <message> [SC<code>]', with the key.
  out="$(cd "$ROOT" && shellcheck -x -f gcc -- "${OWN_SCRIPTS[@]}" 2>&1)"; rc=$?
  if ((rc != 0)); then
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
    return 1
  fi
  echo "ShellCheck passed: $count script$( ((count == 1)) || echo s) of the project's own read. [shell/shellcheck:passed]"
}

# part_rules — the rules shell/bash-floor and shell/root, as the header says; returns 1 on a
# finding.
part_rules() {
  local bad=0 f rel name held out rc valued opt
  away="$(mktemp -d)" || { echo "Shell check: no temporary directory." >&2; return 1; }
  # The rules shell/bash-floor and shell/root start the scripts they hold from a directory of their
  # own, and a script the root rule holds with --root on that empty directory: a script that does
  # not stop where it should reads no tree past its enter_root line, not even its own, and
  # check-shell.sh started by itself does not start itself again. What a script runs before its
  # enter_root line runs as it is.
  ROOT_RULE="a script of the project's own reads its own repository, or another one only as --root <dir>,"
  ROOT_RULE+=" through its own line 'enter_root \"\${BASH_SOURCE[0]}\" \"\$usage\" \"\$@\"', then"
  ROOT_RULE+=" rest_args, of scripts/lib/root.sh (CONTRIBUTING.md, Project Layout;"
  ROOT_RULE+=" NUC-checks-run-by-nuc §6)"
  # Each option a script's own code reads with a value, as the header says of the rule shell/root.
  # shellcheck disable=SC2016  # the dollar signs are awk's
  VALUE_READS='
  BEGIN {
    value = "\\$\\{?2([^0-9]|$)"
    alone = "(^|[;{[:space:]])shift[[:space:]]*(;|}|$)|set -- \"?\\$\\{@:2\\}\"?"
    ends = ";;|(^|[;{[:space:]])(fi|done|esac)[[:space:]]*(;|}|$)"
  }
  /^[[:space:]]*#/ { next }
  n > 0 { if ($0 ~ value) { print opt; n = 0 } else if ($0 ~ alone || $0 ~ ends) n = 0; else n-- }
  match($0, /--[a-z][a-z0-9-]*"?[[:space:]]*(\|[^)]*)?\)|== "?--[a-z][a-z0-9-]*"?/) {
    opt = substr($0, RSTART, RLENGTH); sub(/^== "?/, "", opt); sub(/[" ]*(\|[^)]*)?\)?$/, "", opt); sub(/"$/, "", opt)
    if (opt == "--root") next
    rest = substr($0, RSTART + RLENGTH)
    if (rest ~ alone) next
    if (rest ~ value) print opt
    else if (rest !~ ends) n = 4
  }'
  for rel in "${OWN_SCRIPTS[@]}"; do
    f="$ROOT/$rel" name="${rel##*/}"
    held_script "$rel" || continue
    held=""
    [[ "$name" != test-*.sh ]] && held=1
    if grep -qE '^source .*lib/(bash|selftest)\.sh"' "$f"; then
      out="$(cd "$away" && BASH_GUARD_VERSION=3.2 bash "$f" ${held:+--root "$away"} 2>&1)"; rc=$?
      if ((rc != 2)) || [[ "$out" != "$name: "*"bash 4.4 or later"*"this is bash 3.2"* ]]; then
        echo "$rel: sources the bash floor and does not stop below bash 4.4 with its name (exit $rc)" \
          "— scripts/lib/bash.sh, sourced as its first act, stops it (NUC-checks-run-by-nuc §6)" \
          "[shell/bash-floor:silent]"
        bad=1
      fi
    fi
    [[ -n "$held" ]] || continue
    if ! grep -qE '^enter_root "\$\{BASH_SOURCE\[0\]\}" ' "$f"; then
      echo "$rel: calls no enter_root on a line of its own — $ROOT_RULE [shell/root:unrooted]"
      bad=1
      continue
    fi
    # The options its code reads a value after are those its usage writes '--<name> <value>'.
    usage_valued "$(grep -m1 -E '^usage="' "$f")"; valued="$USAGE_VALUED"
    while IFS= read -r opt; do
      [[ "$valued" == *" $opt "* ]] && continue
      echo "$rel: reads a value after '$opt', which its usage does not write as '$opt <value>' —" \
        "enter_root reads the options that take a value from the usage (scripts/lib/root.sh)" \
        "[shell/root:valued]"
      bad=1
    done < <(awk "$VALUE_READS" "$f" | sort -u)
    out="$(cd "$away" && bash "$f" --verbose --root "$away" 2>&1)"; rc=$?
    if ((rc != 2)) || [[ "$out" != "$name: unknown argument '--verbose'"* ]]; then
      echo "$rel: does not refuse --verbose with exit 2 and its name (exit $rc) — $ROOT_RULE" \
        "[shell/root:verbose]"
      bad=1
      continue
    fi
    out="$(cd "$away" && bash "$f" --root "$away/no-such-root" 2>&1)"; rc=$?
    if ((rc != 2)) || [[ "$out" != "$name: '$away/no-such-root' is not a directory"* ]]; then
      echo "$rel: does not refuse a --root that is no directory with exit 2 (exit $rc) — $ROOT_RULE" \
        "[shell/root:missing]"
      bad=1
    fi
  done
  if ((bad)); then
    return 1
  fi
  echo "Shell rules passed ($count scripts)."
}

if [[ "$only" != rules ]]; then
  part_shellcheck || failed=1
fi
if [[ "$only" != shellcheck ]]; then
  part_rules || failed=1
fi
if ((failed)); then
  echo
  echo "Shell check FAILED (see findings above)."
  exit 1
fi
exit 0
