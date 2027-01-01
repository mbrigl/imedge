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
# .githooks/. Up to release v0.18.0 the template's scripts of the host's adapter counted too, by
# sourcing .agents/lib/ and not scripts/lib/; the template ships none since v0.19.0, and the
# project's own scripts of the adapter source scripts/lib/bash.sh, so every other script is the
# project's.
template_script() {
  [[ "$1" == .agents/* || "$1" == .githooks/* ]]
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
