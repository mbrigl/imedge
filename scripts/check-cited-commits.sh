#!/usr/bin/env bash
#
# Check that every commit a document under docs/ cites, but a NUC- ADR of the template, is an
# ancestor of HEAD.
#
# A rebase of a branch rewrites the commits it moves, and a fixup folded into an earlier commit
# rewrites every commit after it. A document that cites one of them by its SHA then cites an
# object that no branch holds once the branch is merged, and git drops it at its next collection.
# An accepted ADR cannot be corrected after its merge (NUC-decisions-are-proposed-then-accepted
# §6): in the takeover hardening, SEC-tokens-name-node-until-switch cited ticket 05 so, and the
# review of the whole branch found it; a backlog entry on main cited the hub's run by the SHA of a
# rewritten commit (ticket 03 of the revision of 2026-12-10). The rule stands here alone, as this
# check decides it (NUC-documents-are-fixed §6): a document cites a commit of its own branch by
# what survives a rebase, such as its subject, and a commit of main by its SHA. Each finding names
# the file and ends in its key:
#
#   commits/cited:unreachable  a word of the document names a commit that is no ancestor of
#                              HEAD; the finding names the line and the word
#   commits/files:git          git cannot list the files
#   commits/objects:git        git cannot read the objects the words name
#   commits/ancestry:git       git cannot tell whether a commit is an ancestor of HEAD
#
# A commit of main newer than the point the branch left it is no ancestor of HEAD either: the
# branch cites it once it is rebased onto main.
#
# A word is a run of letters, digits, and '_'; any other character ends it, so 'imedge-hub-'
# before a SHA leaves the SHA a word. The check reads each word of 7 to 40 lower-case hex digits
# and asks git which object it names (git cat-file --batch-check). A word that names no object,
# or more than one, passes, since the check cannot tell it from a SHA: the SHA of another
# repository, part of a UUID, or a number. A word that names a blob, a tree, or a tag passes too.
# A word of decimal digits only is read as well, since about one abbreviated SHA in 27 has no
# letter; a number, such as a date or a position, fails only where it is the prefix of a commit
# that HEAD does not hold, at most about once in 10^5 numbers of 7 digits among 3,000 commits.
# Upper-case hex is no SHA as git writes it and is not read.
#
# The check binds where the repository holds the commit cited. A clone holds no commit that a
# rebase left behind on another machine, and git drops a local one once no reflog keeps it: the
# local hooks catch a citation of a rewritten commit while its branch is worked on. The job of
# checks.yml fetches every branch of the remote, so CI catches a citation of a commit that another
# branch holds.
#
# In a shallow repository, whose history ends at its shallow commits, git cannot tell an ancestor
# beyond them from a commit no branch holds. There a cited commit that is not found to be an
# ancestor passes, and the check names it on a line of its own ending in
# '[commits/ancestry:shallow]', which says it skipped the test.
#
# It reads the Markdown files git tracks under docs/, index included, as they stand in the working
# tree. It leaves out docs/adr/NUC-*.md: a NUC- ADR is the template's, which the project does not
# edit (NUC-base-is-fixed §1), so a commit of the template it cites is not the project's to hold.
#
# Pure bash + coreutils/git/awk. Usage:
#     scripts/check-cited-commits.sh [--root <dir>]
# The root defaults to this repository. Exit code 0 when the check passes, 1 otherwise, and 2 on
# an argument it does not read or a root that is no directory.

set -uo pipefail

# shellcheck source-path=SCRIPTDIR source=lib/bash.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/bash.sh"
# shellcheck source-path=SCRIPTDIR source=lib/check.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/check.sh"
# shellcheck source-path=SCRIPTDIR source=lib/root.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/root.sh"
usage="scripts/check-cited-commits.sh [--root <dir>]"
enter_root "${BASH_SOURCE[0]}" "$usage" "$@"
set -- "${ARGS[@]}"
rest_args "${BASH_SOURCE[0]}" "$usage" 0 "$@"

files=()
if ! listing="$(git -C "$ROOT" ls-files -z --cached -- ':(glob)docs/**/*.md' \
    ':(exclude,glob)docs/adr/NUC-*.md' | tr '\0' '\n')"; then
  add_error "$ROOT: git cannot list the files — the check reads none [commits/files:git]"
fi
while IFS= read -r rel; do
  [[ -n "$rel" && -f "$ROOT/$rel" ]] && files+=("$rel")
done <<< "${listing:-}"

# The words of 7 to 40 hex digits, one per line as '<file>^_<line>^_<word>', the fields separated
# by the unit separator (\x1f).
cites=()
if ((${#files[@]})); then
  mapfile -t cites < <(cd "$ROOT" && LC_ALL=C awk '
    {
      n = split($0, words, /[^0-9A-Za-z_]+/)
      for (i = 1; i <= n; i++)
        if (words[i] ~ /^[0-9a-f]+$/ && length(words[i]) >= 7 && length(words[i]) <= 40)
          printf "%s\037%d\037%s\n", FILENAME, FNR, words[i]
    }
  ' "${files[@]}")
fi

# The type of the object each word names, asked of git once for all of them: 'commit', 'blob',
# 'tree', 'tag', or 'missing' and 'ambiguous'.
declare -A kind=() held=()
words=()
for cite in "${cites[@]}"; do
  word="${cite##*$'\x1f'}"
  [[ -n "${kind[$word]+set}" ]] || { kind[$word]=""; words+=("$word"); }
done
if ((${#words[@]})); then
  if ! answers="$(printf '%s\n' "${words[@]}" \
      | git -C "$ROOT" cat-file --batch-check='%(objectname) %(objecttype)')"; then
    add_error "$ROOT: git cannot read the objects the documents cite [commits/objects:git]"
  fi
  mapfile -t answers <<< "${answers:-}"
  for i in "${!words[@]}"; do
    read -r name type <<< "${answers[i]:-}"
    [[ "$type" == commit ]] && kind[${words[i]}]="$name"
  done
fi

notes=()
shallow="$(git -C "$ROOT" rev-parse --is-shallow-repository 2>/dev/null)"
for cite in "${cites[@]}"; do
  IFS=$'\x1f' read -r rel ln word <<< "$cite"
  commit="${kind[$word]}"
  [[ -n "$commit" ]] || continue
  if [[ -z "${held[$commit]+set}" ]]; then
    git -C "$ROOT" merge-base --is-ancestor "$commit" HEAD 2>/dev/null
    held[$commit]=$?
  fi
  case "${held[$commit]}" in
    0) ;;
    1)
      if [[ "$shallow" == true ]]; then
        notes+=("$rel:$ln: '$word' is not found to be an ancestor of HEAD, and the repository is shallow — the test skipped, it passes (scripts/check-cited-commits.sh) [commits/ancestry:shallow]")
      else
        add_error "$rel:$ln: '$word' names a commit that is no ancestor of HEAD — cite it by its subject or by the commit of main it became, or rebase the branch onto main where main holds it (scripts/check-cited-commits.sh) [commits/cited:unreachable]"
      fi ;;
    *) add_error "$rel:$ln: git cannot tell whether '$word' is an ancestor of HEAD (scripts/check-cited-commits.sh) [commits/ancestry:git]" ;;
  esac
done

if ((${#errors[@]})); then
  echo "Cited commits check FAILED:" >&2
  printf '  - %s\n' "${errors[@]}" >&2
  exit 1
fi
((${#notes[@]})) && printf '%s\n' "${notes[@]}"
echo "Cited commits check passed: ${#files[@]} documents read, ${#cites[@]} words of hex digits, each commit they name an ancestor of HEAD${notes:+ but the ${#notes[@]} above, which a shallow history leaves undecided}. [commits/check:passed]"
exit 0
