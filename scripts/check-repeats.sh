#!/usr/bin/env bash
#
# Repeats check: no commit of a branch repeats the message of another commit of it.
#
# A commit whose subject and body equal those of an earlier commit of its range carries a message
# that is not its own, as when a retry commits with the message file of the commit before it. A
# reader of the history, a review or a design revision, then reads one change under the words of
# another. The check fails on each such commit, naming it and the earlier commit whose message it
# repeats.
#
# It reads the commits that are no merge, and leaves out each fixup, a commit whose subject starts
# with 'fixup!', 'squash!', or 'amend!': a fixup's subject repeats that of the commit it fixes
# after its prefix, and two fixups of one commit may carry the same message. Their rework folds
# them before the pull request into main merges (the rule hook/push-fixups of nuc).
#
# Its range is <base>..<head>, given as arguments. Without them, as nuc gate runs it locally and
# in CI, it reads the branch checked out above its merge base with origin/main, else with main;
# where neither exists, it names nothing to compare and passes. In CI the checkout is the merge
# of the pull request into its target, so that range holds the commits of the pull request.
#
# Pure bash + git/coreutils. Usage:
#     scripts/check-repeats.sh [--root <dir>] [<base> [<head>]]
# The root defaults to this repository; scripts/test-check-repeats.sh passes fixtures.
# Exit code 0 when the check passes, 1 otherwise, and 2 on an argument it does not read, a root
# that is no directory, or a base or head that names no commit.

set -uo pipefail

# shellcheck source-path=SCRIPTDIR source=lib/bash.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/bash.sh"

# shellcheck source-path=SCRIPTDIR source=lib/check.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/check.sh"

# shellcheck source-path=SCRIPTDIR source=lib/git.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/git.sh"

# shellcheck source-path=SCRIPTDIR source=lib/root.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/root.sh"
usage="scripts/check-repeats.sh [--root <dir>] [<base> [<head>]]"
enter_root "${BASH_SOURCE[0]}" "$usage" "$@"
rest_args "${BASH_SOURCE[0]}" "$usage" 2 "${ARGS[@]}"

if ! resolve_change "check-repeats.sh" "${ARGS[0]:-}" "${ARGS[1]:-HEAD}" > /dev/null; then
  echo "Repeats check passed: no base given and no main to compare with, so nothing to judge. [history/check:none]"
  exit 0
fi

# The first commit of the range with each message, by the message; a prefix keeps a key of an
# empty message from being empty.
declare -A first=()
n=0
while IFS= read -r -d '' entry; do
  hash="${entry%%$'\x1f'*}" message="${entry#*$'\x1f'}"
  subject="${message%%$'\n'*}"
  [[ "$subject" =~ ^(fixup|squash|amend)!\  ]] && continue
  n=$((n + 1))
  if [[ -n "${first["m$message"]+set}" ]]; then
    add_error "$hash '$subject': repeats the subject and body of ${first["m$message"]} — give it the message of its own change [history/repeats:repeated]"
  else
    first["m$message"]="$hash"
  fi
done < <(git log --reverse --no-merges -z --format='%h%x1f%B' "$CHANGE_BASE..$CHANGE_HEAD")

if ((${#errors[@]})); then
  echo "Repeats check FAILED:" >&2
  printf '  - %s\n' "${errors[@]}" >&2
  exit 1
fi

s=s; ((n == 1)) && s=
echo "Repeats check passed ($n commit$s above the base, none repeats another's message). [history/check:passed]"
exit 0
