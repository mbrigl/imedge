#!/usr/bin/env bash
#
# Self-test of the project's copy of scripts/lib/bash.sh, the bash floor of the checks.
#
# Up to template release v0.14.5, scripts/test-git-hooks.sh of the template held this library
# beside the hooks; the release took that self-test with scripts/, and the project's copy stayed.
# These cases hold both of its acts on a script that sources it:
#
#   - The floor: below bash 4.4 the script stops with exit 2, its file name, the version it needs,
#     and the version found; from 4.4 on it runs. BASH_GUARD_VERSION stands in for the version.
#   - The clearing: a script started with GIT_DIR, GIT_WORK_TREE, and GIT_INDEX_FILE of one
#     repository, as a git hook in a linked worktree hands them on, reads with 'git -C <dir>' the
#     repository of <dir>, not that one. A control case without the library shows that the
#     variables bind git otherwise.
#
# Verifies: NUC-checks-are-bash
# Inputs: scripts/lib/bash.sh
#
# Usage:
#     scripts/test-lib-bash.sh
# Exit code 0 when every case passes, 1 otherwise.

set -uo pipefail

# shellcheck source-path=SCRIPTDIR source=lib/selftest.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/selftest.sh"
LIB="$ROOT/scripts/lib/bash.sh"

# A script that sources the floor and then names the git directory of the repository it is given.
sourcing="$work/sourcing.sh"
# shellcheck disable=SC2016 # the fixture's expansions are its own
printf '#!/usr/bin/env bash\nsource "%s"\ngit -C "$1" rev-parse --absolute-git-dir\n' "$LIB" > "$sourcing"
# The same script without the floor.
bare="$work/bare.sh"
# shellcheck disable=SC2016 # the fixture's expansions are its own
printf '#!/usr/bin/env bash\ngit -C "$1" rev-parse --absolute-git-dir\n' > "$bare"

# floor <version> — run the sourcing script as if under that bash; sets out and rc.
floor() { out="$(BASH_GUARD_VERSION="$1" bash "$sourcing" "$work" 2>&1)"; rc=$?; }

floor 3.2
check "bash 3.2 stops with exit 2" test "$rc" -eq 2
check "the stop names the script, the version it needs, and the version found" \
  test "$([[ "$out" == "sourcing.sh: "*"bash 4.4 or later"*"this is bash 3.2"* ]] && echo named)" = named
floor 4.3
check "bash 4.3 stops with exit 2" test "$rc" -eq 2
floor 4.4
check "bash 4.4 runs on" test "$rc" -ne 2
floor 5.2
check "bash 5.2 runs on" test "$rc" -ne 2

hook="$work/hook" asked="$work/asked"
for d in "$hook" "$asked"; do
  mkdir -p "$d"
  git -C "$d" init -q -b main
  fixture "$d"
done
hook_git="$(git -C "$hook" rev-parse --absolute-git-dir)"
asked_git="$(git -C "$asked" rev-parse --absolute-git-dir)"

# bound <script> — run the script on the asked repository with the variables of the hook's.
bound() {
  GIT_DIR="$hook_git" GIT_WORK_TREE="$hook" GIT_INDEX_FILE="$hook_git/index" bash "$1" "$asked" 2>&1
}

check "without the floor, the hook's variables bind 'git -C' to the hook's repository" \
  test "$(bound "$bare")" = "$hook_git"
check "a script that sources the floor reads the repository 'git -C' names" \
  test "$(bound "$sourcing")" = "$asked_git"

summary "Bash floor self-test"
