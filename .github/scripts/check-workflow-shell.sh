#!/usr/bin/env bash
#
# Check that every 'run:' step of the workflows runs with pipefail.
#
# A 'run:' step without a 'shell:' runs as 'bash -e {0}' on a Linux runner, and a pipe then
# passes when a command before its last one fails. GitHub runs 'shell: bash' as
# 'bash --noprofile --norc -eo pipefail {0}' instead (the documentation of
# jobs.<job_id>.steps[*].shell and of defaults.run, read on 2026-12-09:
# https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-syntax). A step of
# mutants.yml passed so when its sensor failed (ticket 03 of the revision of 2026-12-09). The rule
# stands here alone, as this check decides it (NUC-documents-are-fixed §6), by the maintainer's
# decision of 2026-12-09: every workflow, the template's checks.yml among
# them, sets 'defaults.run.shell: bash', and no job or step sets a shell without pipefail. Each
# finding names the file and ends in its key:
#
#   pipefail/defaults:absent  a workflow without the top-level block 'defaults:', 'run:', whose
#                             'shell:' gives the shell of every step; a workflow with no 'run:'
#                             step too, so that the step a change adds is covered
#   pipefail/shell:without    a 'shell:' of the workflow's defaults, of a job's 'defaults.run', or
#                             of a step, whose value is not 'bash', nor a command line that starts
#                             with 'bash' and sets '-o pipefail', such as 'bash -euo pipefail {0}';
#                             and a top-level 'defaults.run' that sets no 'shell:'. The finding
#                             names the line.
#   pipefail/files:git        git cannot list the files
#
# A shell given by an expression '${{ }}' fails, as the check cannot read it. The check reads the
# block style of YAML by its indent, as the workflows are written: a key in flow style, such as
# 'defaults: { run: { shell: bash } }', is not read, and such a workflow fails as absent. The lines
# of a block scalar '|' or '>' are no keys; a key inside a quoted string over several lines would
# be read as one. A 'shell:' under any other key, such as a job named 'shell' or an input of an
# action under 'with:', is no shell of a step.
#
# It reads the workflows git tracks, .github/workflows/*.yml and *.yaml, and the new ones it does
# not ignore, so that a workflow is read before it is added.
#
# Pure bash + coreutils/git/awk. Usage:
#     .github/scripts/check-workflow-shell.sh [--root <dir>]
# The root defaults to this repository. Exit code 0 when the check passes, 1 otherwise, and 2 on
# an argument it does not read or a root that is no directory.

set -uo pipefail

# shellcheck source-path=SCRIPTDIR source=../../scripts/lib/bash.sh
source "$(dirname "${BASH_SOURCE[0]}")/../../scripts/lib/bash.sh"
# shellcheck source-path=SCRIPTDIR source=../../scripts/lib/check.sh
source "$(dirname "${BASH_SOURCE[0]}")/../../scripts/lib/check.sh"
# shellcheck source-path=SCRIPTDIR source=../../scripts/lib/root.sh
source "$(dirname "${BASH_SOURCE[0]}")/../../scripts/lib/root.sh"
usage=".github/scripts/check-workflow-shell.sh [--root <dir>]"
enter_root "${BASH_SOURCE[0]}" "$usage" "$@"
set -- "${ARGS[@]}"
rest_args "${BASH_SOURCE[0]}" "$usage" 0 "$@"

files=()
if ! listing="$(git -C "$ROOT" ls-files -z --cached --others --exclude-standard -- \
    ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' | tr '\0' '\n')"; then
  add_error "$ROOT: git cannot list the files — the check reads none [pipefail/files:git]"
fi
while IFS= read -r rel; do
  [[ -n "$rel" && -f "$ROOT/$rel" ]] && files+=("$rel")
done <<< "${listing:-}"

# read_shells <file> — the shells the workflow sets, one per line as '<line>^_<path>^_<value>',
# the fields separated by the unit separator (\x1f): the top-level 'defaults.run' as 'run' with its
# line and an empty value, so that a block without a shell is seen, and each key 'shell' as the
# path of its keys, the items of a list left out, such as 'jobs.a.steps.shell'.
read_shells() {
  LC_ALL=C awk '
    function indent_of(s) { match(s, /^ */); return RLENGTH }
    BEGIN { depth = 0; block = -1 }
    {
      ind = indent_of($0)
      # The lines of a block scalar: blank, or indented past the key that opened it.
      if (block >= 0) {
        if ($0 ~ /^[ \t]*$/ || ind > block) next
        block = -1
      }
      if ($0 ~ /^[ \t]*(#|$)/) next
      line = $0
      # A list item: its first key stands after the dash and its blanks.
      if (match(line, /^ *- +/)) { ind = RLENGTH; line = substr(line, RLENGTH + 1) }
      if (!match(line, /^ *[A-Za-z0-9_.-]+:([ \t]|$)/)) next
      key = line; sub(/^ */, "", key); sub(/:.*/, "", key)
      value = line; sub(/^ *[A-Za-z0-9_.-]+:[ \t]*/, "", value)
      sub(/[ \t]+#.*$/, "", value); sub(/[ \t]+$/, "", value)
      while (depth > 0 && indents[depth] >= ind) depth--
      depth++; keys[depth] = key; indents[depth] = ind
      path = keys[1]; for (i = 2; i <= depth; i++) path = path "." keys[i]
      if (value ~ /^[|>][-+0-9]*$/) block = ind
      if (path == "defaults.run") printf "%d\037run\037\n", FNR
      else if (key == "shell") printf "%d\037%s\037%s\n", FNR, path, value
    }
  ' "$1"
}

for rel in "${files[@]}"; do
  top=""
  while IFS=$'\x1f' read -r ln path value; do
    value="${value#\"}" value="${value%\"}" value="${value#\'}" value="${value%\'}"
    case "$path" in
      run) top="run:$ln" ;;
      defaults.run.shell) top="shell" ;&
      jobs.*.defaults.run.shell | jobs.*.steps.shell)
        [[ "$value" == bash || "$value" =~ ^bash[[:blank:]].*-[A-Za-z]*o[[:blank:]]+pipefail ]] \
          || add_error "$rel:$ln: 'shell: $value' runs without pipefail — use 'bash' (.github/scripts/check-workflow-shell.sh) [pipefail/shell:without]" ;;
    esac
  done < <(read_shells "$ROOT/$rel")
  case "$top" in
    "") add_error "$rel: no 'defaults.run.shell: bash' — its steps run without pipefail (.github/scripts/check-workflow-shell.sh) [pipefail/defaults:absent]" ;;
    run:*) add_error "$rel:${top#run:}: 'defaults.run' sets no shell — its steps run without pipefail (.github/scripts/check-workflow-shell.sh) [pipefail/shell:without]" ;;
  esac
done

if ((${#errors[@]})); then
  echo "Workflow shell check FAILED:" >&2
  printf '  - %s\n' "${errors[@]}" >&2
  exit 1
fi
echo "Workflow shell check passed: ${#files[@]} workflows read, each runs its steps with pipefail. [pipefail/check:passed]"
exit 0
