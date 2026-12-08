#!/usr/bin/env bash
#
# Self-test of scripts/check-hooks.sh.
#
# Each case copies the repository's own hooks, their blob list, and its nuc.toml into a throwaway
# git repository, changes one thing, runs the check against it, and asserts the exit code and the
# key and the data of the line that names the break. The cases stand in
# scripts/fixtures/check-hooks.txt, which says its format, so that a port of the check is held to
# them: the copy passes; a hook edited by hand, one the list does not pin, one the list pins and
# the tree lacks, a file of the project's own or a path outside the hooks pinned, a list without a
# release or with a line it cannot read, and no list at all fail on the pin (clause 2). No
# nuc.toml, a minimum older than the release, none at all, and a rules list that lacks a hook/
# rule, or holds it only in a comment, fail on nuc.toml (clause 3); a minimum newer than the
# release, a rules list on one line, further rules, and a '#' inside a string pass. A hook checked
# out with CRLF line endings under core.autocrlf passes as git stores it. The table is read twice,
# the second time against a copy of the check that rewords its messages.
#
# Verifies: NUC-hooks-run-nuc
# Inputs: scripts/check-hooks.sh scripts/lib/ scripts/fixtures/check-hooks.txt .githooks/ nuc.toml
#
# Usage:
#     scripts/test-check-hooks.sh
# Exit code 0 when every case passes, 1 otherwise.

set -uo pipefail

# shellcheck source-path=SCRIPTDIR source=lib/selftest.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/selftest.sh"
CHECK="$ROOT/scripts/check-hooks.sh"
TABLE="$ROOT/scripts/fixtures/check-hooks.txt"

# repo <name> — a fixture repository with the repository's hooks, blob list, and nuc.toml, printed
# as its path.
repo() {
  local dir="$work/$1"
  mkdir -p "$dir"
  git -C "${dir:?}" init -q -b main
  cp -R "$ROOT/.githooks" "$dir/"
  cp "$ROOT/nuc.toml" "$dir/"
  echo "$dir"
}

# rules_of <dir> [rule] — the hook/ rules the fixture's blob list names, but the one given, quoted
# and comma-separated.
rules_of() {
  awk -v but="${2:-}" '$1 == "rule" && $2 != but { printf "%s\"%s\"", (n++ ? ", " : ""), $2 }' \
    "$1/.githooks/nuc.blobs"
}

# placeholders <dir> <text> — sets TEXT to the text with each placeholder of the table replaced by
# what the fixture's blob list names.
placeholders() {
  local dir="$1" major minor patch re
  TEXT="$2"
  IFS=. read -r major minor patch \
    <<< "$(awk '$1 == "release" { sub(/^v/, "", $2); print $2 }' "$dir/.githooks/nuc.blobs")"
  TEXT="${TEXT//<release>/$major.$minor.$patch}"
  TEXT="${TEXT//<next patch>/$major.$minor.$((patch + 1))}"
  TEXT="${TEXT//<next minor>/$major.$((minor + 1)).0}"
  TEXT="${TEXT//<next major>/$((major + 1)).0.0}"
  re='<rules but ([^>]+)>'
  while [[ "$TEXT" =~ $re ]]; do
    TEXT="${TEXT//"${BASH_REMATCH[0]}"/"$(rules_of "$dir" "${BASH_REMATCH[1]}")"}"
  done
  TEXT="${TEXT//<rules>/"$(rules_of "$dir")"}"
  re='<blob ([^>]+)>'
  while [[ "$TEXT" =~ $re ]]; do
    TEXT="${TEXT//"${BASH_REMATCH[0]}"/"$(git -C "$dir" hash-object "${BASH_REMATCH[1]}")"}"
  done
}

# table_cases <prefix> — run each case of the table against $CHECK.
table_cases() {
  local n=0 line want needle name tree s op path arg d own out rc
  while IFS= read -r line; do
    [[ "$line" =~ ^(pass|fail)\  ]] || continue
    n=$((n + 1))
    IFS=$'\x1f' read -r want needle name tree <<< "${line// | /$'\x1f'}"
    d="$(repo "$1-$n")"
    own=0
    [[ "$tree" != - ]] || tree=""
    # The placeholders stand for what the list names before the first step.
    placeholders "$d" "$tree" && tree="$TEXT"
    while IFS= read -r s; do
      [[ -n "$s" ]] || continue
      read -r op path _ <<< "$s"
      arg="${s#"$op $path"}" arg="${arg# }"
      case "$op" in
        append) printf '%s\n' "$arg" >> "$d/$path" ;;
        drop) awk -v w="$arg" '{ for (i = 1; i <= NF; i++) if ($i == w) next; print }' "$d/$path" \
                > "$d/drop.tmp" && mv "$d/drop.tmp" "$d/$path" ;;
        rm) rm "${d:?}/$path" ;;
        cp) cp "$d/$path" "$d/$arg" ;;
        write) printf '%s' "${arg//\\n/$'\n'}" > "$d/$path" ;;
        autocrlf)
          git -C "${d:?}" config core.autocrlf true
          awk '{ printf "%s\r\n", $0 }' "$d/$path" > "$d/crlf.tmp" && cat "$d/crlf.tmp" > "$d/$path"
          rm "$d/crlf.tmp"
          own=1 ;;
        *) echo "fixture table: unknown step '$op'" >&2; exit 1 ;;
      esac
    done <<< "${tree//; /$'\n'}"
    if ((own)); then
      out="$(GIT_CONFIG_COUNT=0 bash "$CHECK" --root "$d" 2>&1)"; rc=$?
    else
      out="$(bash "$CHECK" --root "$d" 2>&1)"; rc=$?
    fi
    table_case "$name" "$want" "$needle" "$rc" "$out"
  done < "$TABLE"
  ((n > 0)) || { echo "FAIL: no case read from $TABLE" >&2; failed=$((failed + 1)); }
}
table_cases table

# --- the key decides, not the wording ------------------------------------------------------

# Every message the table expects, reworded in a copy of the check, its keys and its data kept: the
# table still passes.
copy="$work/reworded/scripts"
mkdir -p "$copy"
cp -R "$ROOT/scripts/lib" "$copy/"
sed -E '/\[hooks\//s/ (a|is|no|not|the|of|cannot) / reworded /g' "$CHECK" > "$copy/check-hooks.sh"
keyed="$(grep -c '\[hooks/' "$CHECK")"
check "a copy of the check rewords each message with a key" \
  test "$keyed" -gt 0 -a "$keyed" -eq "$(grep -c ' reworded .*\[hooks/' "$copy/check-hooks.sh")"
CHECK="$copy/check-hooks.sh"
table_cases reworded

# --- summary -------------------------------------------------------------------------------

summary "Hooks pin check self-test"
