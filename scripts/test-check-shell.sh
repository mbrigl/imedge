#!/usr/bin/env bash
#
# Self-test of scripts/check-shell.sh, in two parts, each run with --only on its part.
#
# The rules. Each case builds a throwaway git repository, runs the check against it, and asserts the
# exit code. A directory that is no repository fails rather than passing empty, and neither a
# tracked script the tree lacks nor a script of the template is read. The rules shell/root and
# shell/bash-floor run the cases of scripts/fixtures/check-shell-rules.txt, which says its format;
# inline beside them, the root.sh a script reads refuses a --root given twice or standing as the
# value of an option, a script the rules hold is started only when a line asks for it, and the
# adapter's directory is the one --adapter names. The rules for GNU sed's in-place flag and a pipe
# into grep -q are nuc's, shell/sed-in-place and shell/grep-q-pipefail, and nuc tests them.
#
# ShellCheck. The cases of scripts/fixtures/check-shellcheck.txt, which says its format, each build
# a throwaway git repository, run the check against it, and assert the exit code and the line the
# output names. A clean script passes, and a script with a finding fails, named by file, line, and
# code, tracked or not, wherever it stands in the tree, so that no new script of the project escapes
# the lint. A script git ignores is not read, nor a script of the template: one under .agents/ or
# .githooks/. A script elsewhere that sources a library under .agents/ is the project's and is read.
# A library that is no input, such as the template's, is followed through a source-path directive,
# as 'shellcheck -x' does.
# Inline beside them, a directory git does not know fails rather than passing with nothing read, and
# so does a PATH that lacks the linter.
#
# Verifies: NUC-checks-run-by-nuc
# Inputs: scripts/check-shell.sh scripts/lib/ scripts/fixtures/check-shell-rules.txt scripts/check-cited-commits.sh scripts/check-host-values.sh scripts/check-install.sh scripts/fixtures/check-shellcheck.txt
#
# Usage:
#     scripts/test-check-shell.sh
# Exit code 0 when every case passes, 1 otherwise. Without shellcheck on PATH the ShellCheck part
# fails, as the gate that runs it needs shellcheck too.

set -uo pipefail

# shellcheck source-path=SCRIPTDIR source=lib/selftest.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/selftest.sh"
CHECK="$ROOT/scripts/check-shell.sh"

# --- the rules shell/root and shell/bash-floor ------------------------------------------------

# repo <name> — an empty fixture repository with a .gitignore for build/, printed as its path.
repo() {
  local dir="$work/$1"
  mkdir -p "$dir"
  git -C "${dir:?}" init -q -b main
  echo "build/" > "$dir/.gitignore"
  echo "$dir"
}

# expect <exit code> <name> <dir> [pattern] — run the lint against the fixture; the output matches
# the glob pattern, when one is given.
expect() {
  local want="$1" name="$2" dir="$3" out rc
  out="$(bash "$CHECK" --only rules --adapter .github/scripts --root "${dir:?}" 2>&1)"; rc=$?
  if ((rc == want)) && [[ "$out" == *${4:-}* ]]; then
    passed=$((passed + 1))
    return
  fi
  failed=$((failed + 1))
  echo "FAIL: $name (expected exit $want${4:+ and output $4}, got exit $rc)" >&2
  while IFS= read -r l; do printf '    %s\n' "$l"; done <<< "$out" >&2
}

d="$work/no-repository"
mkdir -p "$d"
printf '#!/usr/bin/env bash\ntrue\n' > "$d/run.sh"
expect 1 "a directory git does not know fails rather than passing with nothing to read" "$d"

# A tracked script the working tree lacks is no file to read.
d="$(repo removed)"
printf '#!/usr/bin/env bash\ntrue\n' | tee "$d/kept.sh" > "$d/gone.sh"
git -C "${d:?}" add -A && rm "$d/gone.sh"
expect 0 "a tracked script the working tree lacks is not read" "$d" "passed (1 scripts)"

# The template's scripts are not read: those under .agents/ and .githooks/. A project's own script
# elsewhere is, under tools/ or the adapter's directory, and so is one of the adapter that sources a
# file under .agents/, as the template's scripts of the adapter did up to release v0.18.0. The
# adapter's scripts are held by the root rule, so the two there that call no enter_root fail.
d="$(repo template-not-read)"
mkdir -p "$d/.agents/skills/x" "$d/.githooks" "$d/.github/scripts" "$d/tools"
printf '#!/usr/bin/env bash\ntrue\n' | tee "$d/.agents/skills/x/run.sh" "$d/.githooks/hook.sh" > /dev/null
expect 0 "the template's scripts break no rule of the project" "$d" "[shell/shellcheck:none]"
printf '#!/usr/bin/env bash\ntrue\n' > "$d/tools/own.sh"
expect 0 "a project's own script under tools/ is read" "$d" "passed (1 scripts)"
# shellcheck disable=SC2016  # the fixture's lines are its own
printf '#!/usr/bin/env bash\nsource "$(dirname "${BASH_SOURCE[0]}")/../../.agents/skills/x/lib.sh"\n' \
  > "$d/.github/scripts/setup.sh"
printf '#!/usr/bin/env bash\ntrue\n' > "$d/.github/scripts/own-x.sh"
out="$(bash "$CHECK" --only rules --adapter .github/scripts --root "$d" 2>&1)"
check "a project's own script of the adapter is read" \
  grep -q "^\.github/scripts/own-x\.sh: calls no enter_root" <<< "$out"
check "an adapter's script that sources a file under .agents/ is the project's" \
  grep -q "^\.github/scripts/setup\.sh: calls no enter_root" <<< "$out"

# --- the root a script reads: scripts/lib/root.sh, as the rule shell/root holds it ---------

# --root given twice is refused, not read as the last one, and a directory whose name starts with
# '-' is a root, not an option of cd.
out="$(bash "$ROOT/scripts/check-cited-commits.sh" --root "$work/no-such-root" --root "$ROOT" 2>&1)"; rc=$?
check "--root given twice is refused" \
  test "$rc" = 2 -a "${out%% — *}" = "check-cited-commits.sh: '--root' is given twice"
# A '--root' that stands where an option of the script takes its value is refused with exit 2
# and the option's name, not read as the root: the option would be left without its value and
# the directory as an argument the script may ignore, so that it read its own tree and passed.
out="$(cd "$work" && bash "$ROOT/scripts/check-install.sh" --image --root "$work" 2>&1)"; rc=$?
check "check-install.sh refuses '--image --root <dir>'" \
  test "$rc" = 2 -a "${out%% — *}" = "check-install.sh: '--image' needs a value, not '--root'"
out="$(cd "$work" && bash "$ROOT/scripts/check-host-values.sh" "" --root "$work" 2>&1)"; rc=$?
check "an empty argument before --root is no option that takes a value" \
  test "$rc" = 2 -a "${out%% — *}" = "check-host-values.sh: unknown argument ''"
mkdir -p "$work/dash/-root" && git -C "$work/dash/-root" init -q
out="$(cd "$work/dash" && bash "$CHECK" --only rules --adapter .github/scripts --root -root 2>&1)"; rc=$?
check "a root whose name starts with '-' is read" test "$rc" = 0

# The adapter's directory is the one --adapter names, and none without it: the core names no
# adapter (NUC-host-is-an-adapter §5). A path that leaves the root, or scripts/ itself, is refused.
d="$(repo adapter-given)"
mkdir -p "$d/.github/scripts" "$d/hosts/acme"
printf '#!/usr/bin/env bash\necho build\n' | tee "$d/.github/scripts/sensor-x.sh" > "$d/hosts/acme/sensor-x.sh"
out="$(bash "$CHECK" --only rules --root "$d" 2>&1)"; rc=$?
check "without --adapter, no script of an adapter is held" test "$rc" = 0
out="$(bash "$CHECK" --only rules --root "$d" --adapter hosts/acme/ 2>&1)"; rc=$?
check "--adapter names the directory the rules hold" \
  test "$rc" = 1 -a -n "$(grep -F "hosts/acme/sensor-x.sh: calls no enter_root" <<< "$out")"
for bad in "" /tmp ../x a/../../x scripts; do
  out="$(bash "$CHECK" --only rules --root "$d" --adapter "$bad" 2>&1)"; rc=$?
  check "--adapter '$bad' is refused" \
    test "$rc" = 2 -a "${out%% — *}" = "check-shell.sh: '--adapter' needs a directory below the root, not '$bad'"
done

# A script the rules hold is started only when its own line asks for it: one that sources no
# floor and calls no enter_root, or names them only in a comment, is not run.
d="$(repo not-started)"
mkdir -p "$d/scripts"
printf '#!/usr/bin/env bash\ntouch "%s/ran"\n' "$d" > "$d/scripts/own.sh"
bash "$CHECK" --only rules --adapter .github/scripts --root "$d" > /dev/null 2>&1
check "a project's own script without the floor or enter_root is not started" test ! -e "$d/ran"
# shellcheck disable=SC2016 # the fixture's lines are its own
printf '#!/usr/bin/env bash\n#     source "$(dirname "${BASH_SOURCE[0]}")/lib/bash.sh"\n# enter_root "${BASH_SOURCE[0]}" "$usage" "$@"\ntouch "%s/ran"\n' \
  "$d" > "$d/scripts/own.sh"
bash "$CHECK" --only rules --adapter .github/scripts --root "$d" > /dev/null 2>&1
check "a project's own script that names them in a comment is not started" test ! -e "$d/ran"

# A script the root rule holds reads no tree when started, not even its own: one without
# rest_args, which would take --verbose and run on, marks its root, and so does one whose floor
# does not stop it.
d="$(repo started-away)"
mkdir -p "$d/scripts" && cp -R "$ROOT/scripts/lib" "$d/scripts/"
# shellcheck disable=SC2016 # the fixture's lines are its own
printf '#!/usr/bin/env bash\nsource "$(dirname "${BASH_SOURCE[0]}")/lib/root.sh"\nusage="scripts/own.sh [--root <dir>]"\nenter_root "${BASH_SOURCE[0]}" "$usage" "$@"\ntouch "$ROOT/ran"\n' \
  > "$d/scripts/own.sh"
out="$(bash "$CHECK" --only rules --adapter .github/scripts --root "$d" 2>&1)"
check "a held script without rest_args, started by the rule, marks no file of its own tree" \
  test ! -e "$d/ran" -a -n "$(grep -F "[shell/root:verbose]" <<< "$out")"
: > "$d/scripts/lib/bash.sh"
# shellcheck disable=SC2016 # the fixture's lines are its own
printf '#!/usr/bin/env bash\nsource "$(dirname "${BASH_SOURCE[0]}")/lib/bash.sh"\nsource "$(dirname "${BASH_SOURCE[0]}")/lib/root.sh"\nusage="scripts/own.sh [--root <dir>]"\nenter_root "${BASH_SOURCE[0]}" "$usage" "$@"\ntouch "$ROOT/ran"\n' \
  > "$d/scripts/own.sh"
out="$(bash "$CHECK" --only rules --adapter .github/scripts --root "$d" 2>&1)"
check "a held script whose floor does not stop it, started by the rule, marks no file of its own tree" \
  test ! -e "$d/ran" -a -n "$(grep -F "[shell/bash-floor:silent]" <<< "$out")"

# Without --root, a script reads the repository it lives in, also from the adapter's directory,
# .github/scripts/ (NUC-checks-run-by-nuc §6).
# Verifies: NUC-host-is-an-adapter
d="$(repo host-root)"
mkdir -p "$d/scripts" "$d/.github/scripts" && cp -R "$ROOT/scripts/lib" "$d/scripts/"
for s in scripts/own.sh .github/scripts/own.sh; do
  # shellcheck disable=SC2016 # the fixture's lines are its own
  printf '#!/usr/bin/env bash\nsource "$(dirname "${BASH_SOURCE[0]}")/%slib/root.sh"\nusage="%s [--root <dir>]"\nenter_root "${BASH_SOURCE[0]}" "$usage" "$@"\necho "$ROOT"\n' \
    "$([[ "$s" == .github/* ]] && echo ../../scripts/)" "$s" > "$d/$s"
  check "$s without --root reads the repository it lives in" \
    test "$(cd "$work" && bash "$d/$s")" = "$(cd "$d" && pwd)"
done

# --- the rules shell/root and shell/bash-floor, read from the fixture table

TABLE="$ROOT/scripts/fixtures/check-shell-rules.txt"

# kind <path> <kind> — the text of a script of the kind at the path (see the table's header).
# shellcheck disable=SC2016  # the fixture's lines are its own, expanded when it runs
kind() {
  local up="${1%/*}" lib="" head='#!/usr/bin/env bash\nset -uo pipefail\n'
  while [[ "$up" == */* ]]; do lib+="../"; up="${up%/*}"; done
  local src='source "$(dirname "${BASH_SOURCE[0]}")/'"../${lib}scripts/lib"
  local enter='usage="'"$1"' [--root <dir>]"\nenter_root "${BASH_SOURCE[0]}" "$usage" "$@"\n'
  local rest='rest_args "${BASH_SOURCE[0]}" "$usage" 0 "${ARGS[@]}"\n'
  case "$2" in
    rooted) printf '%b' "$head$src/bash.sh\"\n$src/root.sh\"\n$enter$rest"'echo "$ROOT"\n' ;;
    unrooted) printf '%b' '#!/usr/bin/env bash\necho build\n' ;;
    noargs) printf '%b' "$head$src/bash.sh\"\n$src/root.sh\"\n$enter"'echo "${ARGS[*]}"\n' ;;
    ownroot) printf '%b' "$head$src/bash.sh\"\n$src/root.sh\"\n"'enter_root() { ARGS=("${@:3}"); }\n'"$enter$rest" ;;
    floor) printf '%b' "$head$src/bash.sh\"\necho ok\n" ;;
    floorless) printf '%b' "$head"'source "$(dirname "${BASH_SOURCE[0]}")/lib/bash.sh"\necho ok\n' ;;
    cased | caseless)
      local opts='[--path <path>] [--flag]'
      [[ "$2" == cased ]] || opts='[--path] [--flag]'
      printf '%b' "$head$src/bash.sh\"\n$src/root.sh\"\n"'usage="'"$1"' [--root <dir>] '"$opts"'"\n'
      printf '%b' 'enter_root "${BASH_SOURCE[0]}" "$usage" "$@"\nset -- "${ARGS[@]}"\nwhile (($#)); do\n'
      printf '%b' '  case "$1" in\n    --flag) shift ;;\n    --path)\n      echo "${2:-}"\n      shift 2\n      ;;\n'
      printf '%b' '    *) break ;;\n  esac\ndone\n'"$rest" ;;
    tested | flagged)
      printf '%b' "$head$src/bash.sh\"\n$src/root.sh\"\n"'usage="'"$1"' [--root <dir>] [--require] [base]"\n'
      printf '%b' 'enter_root "${BASH_SOURCE[0]}" "$usage" "$@"\nset -- "${ARGS[@]}"\n'
      if [[ "$2" == tested ]]; then
        printf '%b' 'if [[ "${1:-}" == "--require" ]]; then\n  echo "${2:-}"\n  shift 2\nfi\n'
      else
        printf '%b' '[[ "${1:-}" == "--require" ]] && { echo required; shift; }\n'
      fi
      printf '%b' 'rest_args "${BASH_SOURCE[0]}" "$usage" 1 "$@"\necho "${2:-}"\n' ;;
    flaggedif)
      printf '%b' "$head$src/bash.sh\"\n$src/root.sh\"\n"'usage="'"$1"' [--root <dir>] [--sections] [base [head]]"\n'
      printf '%b' 'enter_root "${BASH_SOURCE[0]}" "$usage" "$@"\nset -- "${ARGS[@]}"\nsections=0\n'
      printf '%b' 'if [[ "${1:-}" == "--sections" ]]; then\n  sections=1\n  shift\nfi\n'
      printf '%b' 'base="${1:-HEAD~1}" head="${2:-HEAD}"\nrest_args "${BASH_SOURCE[0]}" "$usage" 2 "$@"\necho "$sections $base $head"\n' ;;
    setflag | fiflag)
      printf '%b' "$head$src/bash.sh\"\n$src/root.sh\"\n"'usage="'"$1"' [--root <dir>] [--check] [base [head]]"\n'
      printf '%b' 'enter_root "${BASH_SOURCE[0]}" "$usage" "$@"\nset -- "${ARGS[@]}"\ncheck=0\n'
      if [[ "$2" == setflag ]]; then
        printf '%b' 'if [[ "${1:-}" == "--check" ]]; then check=1; set -- "${@:2}"; fi\n'
        printf '%b' 'base="${1:-HEAD~1}" head="${2:-HEAD}"\nrest_args "${BASH_SOURCE[0]}" "$usage" 2 "$@"\necho "$check $base $head"\n'
      else
        printf '%b' 'if [[ "${1:-}" == "--check" ]]; then\n  check=1\nfi\n'
        printf '%b' 'base="${1:-HEAD~1}"; ((check == 0)) || base="${2:-HEAD~1}"\nshift "$check"\n'
        printf '%b' 'rest_args "${BASH_SOURCE[0]}" "$usage" 1 "$@"\necho "$check $base"\n'
      fi ;;
    quoted)
      printf '%b' "$head$src/bash.sh\"\n$src/root.sh\"\n"'usage="'"$1"' [--root <dir>] [--path|-p]"\n'
      printf '%b' 'enter_root "${BASH_SOURCE[0]}" "$usage" "$@"\nset -- "${ARGS[@]}"\nwhile (($#)); do\n'
      printf '%b' '  case "$1" in\n    "--path" | -p)\n      echo "${2:-}"\n      shift 2\n      ;;\n'
      printf '%b' '    *) break ;;\n  esac\ndone\n'"$rest" ;;
    oneline | onelined)
      local valued='[--base <ref>] [--path-2 <path>]'
      [[ "$2" == onelined ]] || valued='[--base <ref>] [--path-2]'
      printf '%b' "$head$src/bash.sh\"\n$src/root.sh\"\n"'usage="'"$1"' [--root <dir>] '"$valued"'"\n'
      printf '%b' 'enter_root "${BASH_SOURCE[0]}" "$usage" "$@"\nset -- "${ARGS[@]}"\nwhile (($#)); do\n'
      printf '%b' '  case "$1" in\n    --base) echo "${2:-}"; shift 2 ;;\n    --path-2) echo "${2:-}"; shift 2 ;;\n'
      printf '%b' '    *) break ;;\n  esac\ndone\n'"$rest" ;;
    commented) printf '%b' "$head$src/bash.sh\"\n$src/root.sh\"\n$enter$rest"'  # --path) echo "$2"\necho "$ROOT"\n' ;;
    nameless)
      printf '%b' "$head$src/bash.sh\"\n$src/root.sh\"\n$enter"'[[ "${ARGS[*]}" != *--verbose* ]] || exit 2\n'"$rest" ;;
    selftest) printf '%b' "$head$src/selftest.sh\"\necho ok\n" ;;
    template) printf '%b' "$head"'source "$(dirname "${BASH_SOURCE[0]}")/'"../${lib}.agents/skills/x/lib.sh\"\necho ok\n" ;;
    *) echo "fixture table: unknown kind '$2'" >&2; exit 2 ;;
  esac
}

n=0
while IFS= read -r line; do
  table_row "$line" "^(pass|fail) \\| " || continue
  n=$((n + 1))
  IFS=$'\x1f' read -r want needle name tree <<< "${line// | /$'\x1f'}"
  d="$(repo "table-$n")"
  cp -R "$ROOT/scripts/lib" "$d/scripts-lib" && mkdir -p "$d/scripts" && mv "$d/scripts-lib" "$d/scripts/lib"
  [[ "$tree" != - ]] || tree=""
  while IFS= read -r s; do
    [[ -n "$s" ]] || continue
    read -r op path rest <<< "$s"
    mkdir -p "$(dirname "$d/$path")"
    case "$op" in
      script) kind "$path" "$rest" > "$d/$path" ;;
      write) printf '%s\n' "$rest" > "$d/$path" ;;
      *) echo "fixture table: unknown step '$op'" >&2; exit 2 ;;
    esac
  done <<< "${tree//; /$'\n'}"
  out="$(bash "$CHECK" --only rules --adapter .github/scripts --root "$d" 2>&1)"
  table_case "$name" "$want" "$needle" "$?" "$out"
done < "$TABLE"
((n > 0)) || { echo "FAIL: no case read from $TABLE" >&2; failed=$((failed + 1)); }


# --- ShellCheck ------------------------------------------------------------------------------

TABLE="$ROOT/scripts/fixtures/check-shellcheck.txt"

# script <dir> <path> <body> — write a bash script at the path below the fixture.
script() {
  mkdir -p "$(dirname "$1/$2")"
  printf '#!/usr/bin/env bash\n%s\n' "$3" > "$1/$2"
}

# step <dir> <step> — apply one step of a case's tree to the fixture.
# shellcheck disable=SC2016 # the fixtures' expansions are their own
step() {
  local d="$1" verb="${2%% *}" path="${2#* }" up
  case "$verb" in
    clean) script "$d" "$path" 'echo "$1"' ;;
    finding) script "$d" "$path" 'echo $1' ;;
    sources-template)
      mkdir -p "$d/.agents/skills/x"
      printf '# shellcheck shell=bash\n# shellcheck disable=SC2034\ngreeting=hello\n' \
        > "$d/.agents/skills/x/greet.sh"
      up="$(dirname "$path")" && up="${up//[^\/]/}" && up="${up//\//../}../"
      {
        printf '# shellcheck source-path=SCRIPTDIR source=%s.agents/skills/x/greet.sh\n' "$up"
        printf 'source "$(dirname "${BASH_SOURCE[0]}")/%s.agents/skills/x/greet.sh"\necho "$greeting"\n' "$up"
      } >> "$d/$path" ;;
    track) git -C "${d:?}" add -A ;;
    *) echo "fixture table ${TABLE#"$ROOT/"}: '$2' is no step" >&2; exit 2 ;;
  esac
}

n=0
while IFS= read -r line; do
  table_row "$line" "^(pass|fail) \\| " || continue
  n=$((n + 1))
  IFS=$'\x1f' read -r want needle name tree <<< "${line// | /$'\x1f'}"
  d="$work/case-$n"
  mkdir -p "$d"
  git -C "$d" init -q -b main
  fixture "$d"
  echo "build/" > "$d/.gitignore"
  if [[ "$tree" != - ]]; then
    while IFS= read -r s; do [[ -z "$s" ]] || step "$d" "$s"; done <<< "${tree//; /$'\n'}"
  fi
  out="$(bash "$CHECK" --only shellcheck --root "$d" 2>&1)"; rc=$?
  table_case "$name" "$want" "$needle" "$rc" "$out"
done < "$TABLE"
((n > 0)) || { echo "FAIL: no case read from $TABLE" >&2; failed=$((failed + 1)); }

d="$work/no-repository"
mkdir -p "$d"
step "$d" "finding run.sh"
out="$(bash "$CHECK" --only shellcheck --root "$d" 2>&1)"; rc=$?
check "a directory git does not know fails rather than passing with nothing read" \
  test "$rc:$(output_holds "$out" "[shell/shellcheck:unlisted]" && echo named)" = "1:named"

d="$work/no-shellcheck"
mkdir -p "$d"
git -C "$d" init -q -b main
fixture "$d"
step "$d" "clean scripts/run.sh"
out="$(PATH="$(path_without shellcheck)" bash "$CHECK" --only shellcheck --root "$d" 2>&1)"; rc=$?
check "a PATH without shellcheck fails and says so" \
  test "$rc:$(output_holds "$out" "[shell/shellcheck:missing]" && echo named)" = "1:named"

# --- both parts, as nuc.toml runs the check -------------------------------------------------

# Without --only both parts run: a ShellCheck finding does not skip the rules, and the run fails
# with both keys and the line of the whole check.
d="$work/both-parts"
mkdir -p "$d"
git -C "$d" init -q -b main
fixture "$d"
step "$d" "finding scripts/run.sh"
out="$(bash "$CHECK" --adapter .github/scripts --root "$d" 2>&1)"; rc=$?
check "without --only a ShellCheck finding and a rule's finding are both named, and the run fails" \
  test "$rc:$(output_holds "$out" "[shell/shellcheck:finding]" && output_holds "$out" \
    "[shell/root:unrooted]" && output_holds "$out" "Shell check FAILED" && echo named)" = "1:named"
out="$(bash "$CHECK" --only lint --root "$d" 2>&1)"; rc=$?
check "--only refuses a part it does not know" \
  test "$rc:${out%% — *}" = "2:check-shell.sh: '--only' needs shellcheck or rules, not 'lint'"

summary "Shell check self-test"
