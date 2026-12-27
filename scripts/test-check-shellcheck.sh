#!/usr/bin/env bash
#
# Self-test of scripts/check-shellcheck.sh.
#
# The cases of scripts/fixtures/check-shellcheck.txt, which says its format, each build a
# throwaway git repository, run the check against it, and assert the exit code and the line the
# output names. A clean script passes, and a script with a finding fails, named by file, line, and
# code, tracked or not, wherever it stands in the tree, so that no new script of the project escapes
# the lint. A script git ignores is not read, nor a script of the template: one under .agents/ or
# .githooks/, or one outside scripts/ that sources .agents/lib/ and not scripts/lib/. A script under
# scripts/, or one that sources scripts/lib/ too, is the project's and is read. A library that is no
# input, such as the template's, is followed through a source-path directive, as 'shellcheck -x'
# does.
# Inline beside them, a directory git does not know fails rather than passing with nothing read,
# and so does a PATH that lacks the linter.
#
# Verifies: NUC-checks-run-by-nuc
# Inputs: scripts/check-shellcheck.sh scripts/lib/ scripts/fixtures/check-shellcheck.txt
#
# Usage:
#     scripts/test-check-shellcheck.sh
# Exit code 0 when every case passes, 1 otherwise. Without shellcheck on PATH it fails, as the gate
# that runs it needs shellcheck too.

set -uo pipefail

# shellcheck source-path=SCRIPTDIR source=lib/selftest.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/selftest.sh"
CHECK="$ROOT/scripts/check-shellcheck.sh"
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
      mkdir -p "$d/.agents/lib"
      printf '# shellcheck shell=bash\n# shellcheck disable=SC2034\ngreeting=hello\n' \
        > "$d/.agents/lib/greet.sh"
      up="$(dirname "$path")" && up="${up//[^\/]/}" && up="${up//\//../}../"
      {
        printf '# shellcheck source-path=SCRIPTDIR source=%s.agents/lib/greet.sh\n' "$up"
        printf 'source "$(dirname "${BASH_SOURCE[0]}")/%s.agents/lib/greet.sh"\necho "$greeting"\n' "$up"
      } >> "$d/$path" ;;
    sources-project)
      mkdir -p "$d/scripts/lib"
      printf '# shellcheck shell=bash\n# shellcheck disable=SC2034\nfarewell=bye\n' \
        > "$d/scripts/lib/part.sh"
      up="$(dirname "$path")" && up="${up//[^\/]/}" && up="${up//\//../}../"
      {
        printf '# shellcheck source-path=SCRIPTDIR source=%sscripts/lib/part.sh\n' "$up"
        printf 'source "$(dirname "${BASH_SOURCE[0]}")/%sscripts/lib/part.sh"\necho "$farewell"\n' "$up"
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
  out="$(bash "$CHECK" --root "$d" 2>&1)"; rc=$?
  table_case "$name" "$want" "$needle" "$rc" "$out"
done < "$TABLE"
((n > 0)) || { echo "FAIL: no case read from $TABLE" >&2; failed=$((failed + 1)); }

d="$work/no-repository"
mkdir -p "$d"
step "$d" "finding run.sh"
out="$(bash "$CHECK" --root "$d" 2>&1)"; rc=$?
check "a directory git does not know fails rather than passing with nothing read" \
  test "$rc:$(output_holds "$out" "[shell/shellcheck:unlisted]" && echo named)" = "1:named"

d="$work/no-shellcheck"
mkdir -p "$d"
git -C "$d" init -q -b main
fixture "$d"
step "$d" "clean scripts/run.sh"
out="$(PATH="$(path_without shellcheck)" bash "$CHECK" --root "$d" 2>&1)"; rc=$?
check "a PATH without shellcheck fails and says so" \
  test "$rc:$(output_holds "$out" "[shell/shellcheck:missing]" && echo named)" = "1:named"

summary "ShellCheck check self-test"
