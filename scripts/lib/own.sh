# shellcheck shell=bash
# The project's own shell scripts, the same way for every check that reads them: each '*.sh' file
# git does not ignore, tracked or not, that the tree holds and that is not the template's. A
# template release thus brings no file a project check reads, and a new script of the project is
# read from its first run, with no list to keep. Sourced by scripts/check-shell-rules.sh and
# scripts/check-shellcheck.sh, after scripts/lib/root.sh has set ROOT.
#
# Usage, from scripts/<name>.sh:
#     # shellcheck source-path=SCRIPTDIR source=lib/own.sh
#     source "$(dirname "${BASH_SOURCE[0]}")/lib/own.sh"
#     own_scripts || exit 1

# template_script <path> — whether the script is the template's: one under .agents/ or
# .githooks/, or one outside scripts/ that sources a file of .agents/lib/ and no file of
# scripts/lib/, as the template's scripts of the host's adapter did up to release v0.18.0. A
# project's own script of the adapter sources the floor .agents/lib/bash.sh first, as
# NUC-checks-run-by-nuc §6 asks, and the project's library after it.
template_script() {
  [[ "$1" == .agents/* || "$1" == .githooks/* ]] && return 0
  [[ "$1" != scripts/* ]] || return 1
  grep -qE '^[[:space:]]*source .*\.agents/lib/' "$ROOT/$1" 2>/dev/null \
    && ! grep -qE '^[[:space:]]*source .*scripts/lib/' "$ROOT/$1"
}

# own_scripts — sets OWN_SCRIPTS to the project's own scripts under $ROOT, as paths relative to
# it, sorted. Returns 1 when git cannot list the files of $ROOT: a list git cannot give is an
# error, not an empty gate.
# shellcheck disable=SC2034 # OWN_SCRIPTS is the caller's
own_scripts() {
  local listed f
  listed="$(git -C "$ROOT" ls-files --cached --others --exclude-standard -- '*.sh')" || return 1
  OWN_SCRIPTS=()
  while IFS= read -r f; do
    [[ -n "$f" && -f "$ROOT/$f" ]] && ! template_script "$f" && OWN_SCRIPTS+=("$f")
  done < <(sort -u <<< "$listed")
  return 0
}
