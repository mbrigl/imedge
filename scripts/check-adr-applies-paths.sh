#!/usr/bin/env bash
#
# Check that the Applies to of an ADR a change adds or changes names each path in backticks.
#
# scripts/sensor-binding-adrs.sh reads a path of an ADR's '**Applies to:**' line only where it
# stands in backticks; the rest is prose that a session matches by hand, and may miss. In the
# takeover hardening a plan missed a clause of OPS-rust-stable-cargo whose Applies to named
# scripts/check-build.sh bare, and the ADR that superseded it named its paths bare again (ticket
# 05 of the revision of 2026-12-10). The rule stands here alone, as this check decides it
# (NUC-documents-are-fixed §6): an ADR names each path of its Applies to in backticks.
#
# The check reads each ADR file directly under docs/adr/ that the change adds or changes, and of it
# the Applies to line where the change adds it or changes it. It splits the line into items at
# commas and at the word 'and', the code spans dropped first, and reads what is left as words, with
# brackets, quotes, the stars of emphasis, and the marks that end a clause trimmed off their ends.
# A word is a path where it:
#
#   - holds a '/', such as crates/ or /run/imedge/node.sock;
#   - is a file name with an extension, a name, a dot, and a part that starts with a letter, such
#     as deny.toml; a word of single letters between dots, such as 'e.g.', is an abbreviation;
#   - is a file the change's tree tracks, such as Makefile.
#
# Each finding names the ADR file and the word, and ends in its key:
#
#   adrs/applies-path:bare  a word of the Applies to is a path outside backticks
#   adrs/files:git          git cannot list the ADRs the change adds or changes
#
# An ADR the change leaves unchanged passes, and so does one whose Applies to line the change
# leaves as it was, such as one whose status a human flips: an accepted ADR is not rewritten
# outside a normalization (NUC-decisions-are-proposed-then-accepted §6), which the human starts.
# A 'NUC-' ADR passes too: the template ships it, and a project changes it only by a take-up of a
# release (NUC-base-is-fixed §1). Where the template ships the same rule in a release, this check
# goes again.
#
# Pure bash + git + sed + awk. Usage:
#     scripts/check-adr-applies-paths.sh [--root <dir>] [base [head]]
# Without a base, the merge base of head with origin/main (else main) is used; CI passes the pull
# request's base, and a base of zeros counts as none. Without a head, the change is the working
# tree, untracked files included. With nothing to compare it says so and passes. Exit code 0 when
# the check passes, 1 otherwise, and 2 on a base or head that does not resolve, an argument it does
# not read, or a root that is no directory.

set -uo pipefail

# shellcheck source-path=SCRIPTDIR source=lib/bash.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/bash.sh"
# shellcheck source-path=SCRIPTDIR source=lib/adr.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/adr.sh"
# shellcheck source-path=SCRIPTDIR source=lib/check.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/check.sh"
# shellcheck source-path=SCRIPTDIR source=lib/git.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/git.sh"
# shellcheck source-path=SCRIPTDIR source=lib/root.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/root.sh"
usage="scripts/check-adr-applies-paths.sh [--root <dir>] [base [head]]"
enter_root "${BASH_SOURCE[0]}" "$usage" "$@"
set -- "${ARGS[@]}"
rest_args "${BASH_SOURCE[0]}" "$usage" 2 "$@"

resolve_change "ADR Applies to paths check" "${1:-}" "${2:-}" || exit 0
base="$CHANGE_BASE" head="$CHANGE_HEAD"
# at — the head a file is read at, empty for the working tree, as change_file takes it.
at="$( ((CHANGE_WORKTREE)) || echo "$head")"

# The ADR files the change adds or changes, and the files its tree tracks.
if [[ -z "$at" ]]; then
  changed="$( { git diff --name-only --no-renames --diff-filter=d "$base" -- docs/adr/ \
    && git ls-files --others --exclude-standard -- docs/adr/; } 2>/dev/null)" || git_failed=1
  tracked="$(git ls-files --cached --others --exclude-standard 2>/dev/null)" || git_failed=1
else
  changed="$(git diff --name-only --no-renames --diff-filter=d "$base" "$head" -- docs/adr/ \
    2>/dev/null)" || git_failed=1
  tracked="$(git ls-tree -r --name-only "$head" 2>/dev/null)" || git_failed=1
fi
((${git_failed:-0})) \
  && add_error "$ROOT: git cannot list the ADRs the change adds or changes [adrs/files:git]"
declare -A is_tracked=()
while IFS= read -r rel; do [[ -n "$rel" ]] && is_tracked[$rel]=1; done <<< "${tracked:-}"

# bare_paths <value> — each word of the Applies to value that is a path outside backticks, one a
# line as '<word><TAB><item>'. The code spans are dropped before the split, as '`…`', so that a
# span that holds a comma or ' and ' stays whole.
bare_paths() {
  local item rest word
  local -a words
  # shellcheck disable=SC2016  # the backticks are Markdown to match, not a command substitution
  while IFS= read -r item; do
    read -ra words <<< "$item"
    for word in "${words[@]}"; do
      word="$(sed -E 's/^[[("'\''*]+//; s/[]).,;:!?"'\''*]+$//' <<< "$word")"
      [[ -n "$word" ]] || continue
      if [[ "$word" == */* || -n "${is_tracked[$word]:-}" ]] \
        || { [[ "$word" =~ ^[A-Za-z0-9_][A-Za-z0-9_.-]*\.[A-Za-z][A-Za-z0-9]*$ ]] \
          && [[ ! "$word" =~ ^[A-Za-z](\.[A-Za-z])+$ ]]; }; then
        printf '%s\t%s\n' "$word" "$(sed -E 's/^ +//; s/ +$//' <<< "$item")"
      fi
    done
  done < <(sed -E 's/`[^`]*`/`…`/g; s/, and /,/g; s/ and /,/g' <<< "$1" | tr ',' '\n')
}

read_adrs=0
while IFS= read -r rel; do
  [[ -n "$rel" && "$rel" == docs/adr/* && "${rel#docs/adr/}" != */* ]] || continue
  adr_is_file "$rel" || continue
  adr_key_of "$rel"
  [[ "$ADR_ID" != NUC-* ]] || continue
  line="$(change_file "$at" "$rel" 2>/dev/null | adr_field_line - "Applies to")"
  [[ -n "$line" ]] || continue
  was="$(git show "$base:$rel" 2>/dev/null | adr_field_line - "Applies to")"
  [[ "$line" != "$was" ]] || continue
  read_adrs=$((read_adrs + 1))
  adr_field_value "$line" "Applies to"
  while IFS=$'\t' read -r word item; do
    [[ -n "$word" ]] || continue
    add_error "$rel: the Applies to names '$word' outside backticks, in the item \"$item\" — write it as \`$word\`, so that scripts/sensor-binding-adrs.sh reads it (scripts/check-adr-applies-paths.sh) [adrs/applies-path:bare]"
  done < <(bare_paths "$ADR_VALUE")
done < <(LC_ALL=C sort -u <<< "${changed:-}")

if ((${#errors[@]})); then
  echo "ADR Applies to paths check FAILED:" >&2
  printf '  - %s\n' "${errors[@]}" >&2
  exit 1
fi
echo "ADR Applies to paths check passed: $read_adrs Applies to lines the change adds or changes read, each path in backticks. [adrs/check:passed]"
exit 0
