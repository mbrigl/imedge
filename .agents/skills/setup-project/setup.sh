#!/usr/bin/env bash
#
# The two acts of the template setup (TEMPLATE-SETUP.md) that a script does, on the repository
# this script lives in: --open lists what the setup still leaves open, for a session that resumes
# it, and --close closes the setup once the project has done its steps.
#
# --open changes nothing. It lists, one line each:
#
#   - what nuc check names on a copy of the tree without the setup file, of the areas that name
#     what the setup leaves open: docs/ and each area of a '<area>/template-identity' rule of
#     nuc.toml, which is the check of a host's adapter (NUC-host-is-an-adapter §2). A finding
#     that names the setup file is left out: a link to it, or its row in the Project Layout;
#   - each section of the specification with a line that still reads '…';
#   - step 7 while the Building blocks of docs/ARCHITECTURE.md name no golden path.
#
# --close removes the setup file and what exists only for it:
#
#   - TEMPLATE-SETUP.md;
#   - the README's notes that point at it: the NOTE block whose first line says the project still
#     carries its template setup, and the paragraph 'Setting the project up …'. Another NOTE block
#     of the project's own stays;
#   - the row of the setup file in the Project Layout block of CONTRIBUTING.md;
#   - the checks of this skill in nuc.toml: each [[check]] table whose label starts with 'Setup ';
#   - this skill, .agents/skills/setup-project/, this script and its self-test included, and its
#     pointer under .claude/skills/;
#   - the template's own plan and backlog: the files under docs/plan/ and docs/backlog/ that the
#     commit which added the setup file added. A file the project wrote there stays, and a
#     directory left empty goes. Each file removed there and each kept is printed;
#   - the self-test of the setup of releases before this script, and its 'run' line in the check
#     runner, where the tree still holds them.
#
# The close refuses while the README carries the template's title, so the template's own tree
# stays, and while no commit holds the setup file, since only that commit tells the template's
# plan and backlog from the project's. Then it removes nothing. Its self-test, test-setup.sh
# beside it, runs both modes on copies of this repository.
#
# What the setup reads and removes of the host's own files, step 6 and the issue template for
# findings about the template, the host adapter's setup script does with the same option, run
# after this one (NUC-host-is-an-adapter §2). This script does not call it, since the core names
# no file of the host (NUC-host-is-an-adapter §5), and leaves it in place.
#
# Pure bash + coreutils/sed/awk/grep/find/tar, plus git to copy the tree and find the commit of
# the setup file, and nuc for --open. Usage:
#     .agents/skills/setup-project/setup.sh --open|--close
# Exit code 0 once the listing is printed or the setup is closed, and with --open also once the
# setup file is gone; 2 on no argument or any other, on --open without nuc, and on a close
# refused for the template's title or for a copy no commit holds.
set -uo pipefail

# shellcheck source-path=SCRIPTDIR source=../../lib/bash.sh
source "$(dirname "${BASH_SOURCE[0]}")/../../lib/bash.sh"

usage=".agents/skills/setup-project/setup.sh --open|--close"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"

# edit <dir> <file> <sed script> — apply one edit of the close, where the file exists. The file is
# written in place, so it keeps its mode, a script its executable bit.
edit() {
  [[ -f "$1/$2" ]] || return 0
  sed "$3" "$1/$2" > "$1/$2.tmp" && cat "$1/$2.tmp" > "$1/$2" && rm "$1/$2.tmp"
}

# open_steps — what the setup still leaves open, as the header lists it, one line each.
open_steps() {
  local work d areas
  work="$(mktemp -d)" || { echo "setup: no temporary directory" >&2; exit 2; }
  # shellcheck disable=SC2064 # the directory is removed as it is now
  trap "rm -rf '$work'" EXIT
  d="$work/open"
  mkdir -p "$d"
  git -C "$ROOT" ls-files --cached --others --exclude-standard -z \
    | (cd "$ROOT" && tar --null -T - -cf - 2>/dev/null) | tar -xf - -C "$d"
  git -C "$d" init -q -b setup
  rm -f "$d/TEMPLATE-SETUP.md"
  git -C "$d" add -A
  areas="docs"
  [[ -f "$ROOT/nuc.toml" ]] && areas+="$(grep -oE '"[a-z]+/template-identity"' "$ROOT/nuc.toml" \
    | sed -E 's|^"([a-z]+)/.*|\|\1|' | grep -vx '|docs' | tr -d '\n')"
  nuc check --repo "$d" 2>&1 | grep -E "\[($areas)/[a-z-]+:[a-z]+\]\$" \
    | grep -v 'TEMPLATE-SETUP\.md' | sed 's/^/  - /'
  awk -v q="'" '/^## / { section = substr($0, 4); next }
       /(^|[ *])…$/ && !(section in seen) {
         seen[section]
         print "  - docs/SPECIFICATION.md: the section " q section q " still reads " q "…" q
       }' "$ROOT/docs/SPECIFICATION.md"
  open_golden_path "$ROOT"
}

# open_golden_path <dir> — step 7: no entry of the Building blocks of the overview names a golden
# path. An entry is a list item, so the scaffold's sentence that says where it goes never counts.
open_golden_path() {
  local doc="$1/docs/ARCHITECTURE.md"
  [[ -f "$doc" ]] || return 0
  grep -qiE '^- .*golden path' <<< "$(sed -n '/^## Building blocks/,/^## [^B]/p' "$doc")" \
    || echo "  - step 7: docs/ARCHITECTURE.md names no golden path under Building blocks"
}

# close_setup <dir> — the close of the setup in the tree, as the header lists it.
close_setup() {
  local d="$1"
  rm -f "$d/TEMPLATE-SETUP.md"
  # The setup's note only, not another NOTE block of the project: the note and the blank line
  # after it, when its first line says the project still carries its setup.
  if [[ -f "$d/README.md" ]]; then
    awk 'held != "" { if ($0 ~ /still carries its template setup/) { skip = 1 } else { print held }
                      held = "" }
         skip { if ($0 == "") skip = 0; next }
         /^> \[!NOTE\]$/ { held = $0; next }
         { print }
         END { if (held != "") print held }' "$d/README.md" > "$d/README.md.tmp" \
      && cat "$d/README.md.tmp" > "$d/README.md" && rm "$d/README.md.tmp"
  fi
  edit "$d" README.md '/^> Setting the project up/,/^$/d'
  edit "$d" CONTRIBUTING.md '/^TEMPLATE-SETUP\.md /d'
  close_checks "$d"
  # The self-test of the setup of earlier releases and its 'run' line, where they still exist.
  edit "$d" scripts/check-all.sh '/ scripts\/test-template-setup\.sh$/d'
  rm -f "$d/scripts/test-template-setup.sh"
  close_template_work "$d"
  # Last, this skill with this script: bash runs main, the last line, already read.
  rm -rf "$d/.agents/skills/setup-project" "$d/.claude/skills/setup-project"
}

# close_checks <dir> — the checks of this skill in nuc.toml, which the gate would run on files the
# close removes: each '[[check]]' table whose label starts with 'Setup '. The table runs from its
# '[[check]]' line through its 'run' line, an array that may span lines up to the one that closes
# it with ']', and takes the comment lines directly above it and the blank line before those
# with it. Every other line of nuc.toml stays as it is. The file is written in place, so it keeps
# its mode.
close_checks() {
  local f="$1/nuc.toml"
  [[ -f "$f" ]] || return 0
  awk '{ line[NR] = $0 }
       END {
         for (i = 1; i <= NR; i++) {
           if (line[i] != "[[check]]") continue
           setup = 0; end = 0
           for (j = i + 1; j <= NR && line[j] !~ /^[[:space:]]*\[/; j++) {
             if (line[j] ~ /^label[[:space:]]*=[[:space:]]*"Setup /) setup = 1
             if (!end && line[j] ~ /^run[[:space:]]*=/)
               for (end = j; end < NR && line[end] !~ /\][[:space:]]*(#.*)?$/; end++) {}
           }
           if (!setup || !end) continue
           start = i
           while (start > 1 && line[start - 1] ~ /^#/) start--
           if (start > 1 && line[start - 1] == "") start--
           for (k = start; k <= end; k++) drop[k] = 1
         }
         for (i = 1; i <= NR; i++) if (!(i in drop)) print line[i]
       }' "$f" > "$f.tmp" && cat "$f.tmp" > "$f" && rm "$f.tmp"
}

# close_template_work <dir> — the template's own plan and backlog: the files under docs/plan/ and
# docs/backlog/ that the commit which added the setup file added, the copy of the template. A file
# the project wrote there stays, and a directory left empty goes. Each file removed there and each
# kept is printed. Where no commit holds the setup file, nothing there tells the template's files
# from the project's, so none is removed; close refuses such a copy before it gets here.
close_template_work() {
  local d="$1" first f
  local -a brought kept
  first="$(git -C "$d" log --diff-filter=A --format=%H -- TEMPLATE-SETUP.md 2>/dev/null \
    | tail -n 1)"
  [[ -n "$first" ]] || return 0
  mapfile -d '' -t brought < <(git -C "$d" diff-tree --root -r -z --no-commit-id --name-only \
    --diff-filter=A "$first" -- docs/plan docs/backlog)
  echo "The template's plan and backlog, under docs/plan/ and docs/backlog/:"
  for f in "${brought[@]}"; do
    [[ -e "$d/$f" ]] || continue
    rm -f "${d:?}/$f"
    echo "  removed: $f"
  done
  for f in docs/plan docs/backlog; do
    [[ -d "$d/$f" ]] && find "$d/$f" -depth -type d -empty -delete
  done
  mapfile -t kept < <(cd "$d" && find docs/plan docs/backlog -type f 2>/dev/null | sort)
  for f in "${kept[@]}"; do echo "  kept: $f"; done
  return 0
}

# open — list what is open, or say that the setup is done once its file is gone.
open() {
  if [[ ! -f "$ROOT/TEMPLATE-SETUP.md" ]]; then
    echo "Template setup: TEMPLATE-SETUP.md is gone, the setup is done — nothing to list."
    exit 0
  fi
  command -v nuc >/dev/null 2>&1 \
    || { echo "setup: --open needs nuc, which is not installed" >&2; exit 2; }
  open_steps
  exit 0
}

# close — close the setup in this repository, once step 1 has given it its own name and a commit
# holds the copy of the template: the template's own tree is never closed, and only that commit
# tells the template's plan and backlog from the project's.
close() {
  if grep -q '^# NUC — an Agentic' "$ROOT/README.md" 2>/dev/null; then
    echo "setup: the README still carries the template's title —" \
      "close the setup after step 1." >&2
    exit 2
  fi
  if [[ -z "$(git -C "$ROOT" log -n 1 --diff-filter=A --format=%H -- TEMPLATE-SETUP.md \
    2>/dev/null)" ]]; then
    echo "setup: no commit holds the copy of the template — commit it first," \
      "so the close can tell the template's plan and backlog from the project's." >&2
    exit 2
  fi
  close_setup "$ROOT"
  echo "Template setup closed. Run the host adapter's setup script with --close, then the checks:" \
    "the rule docs/template-identity names what the setup left open."
  exit 0
}

# main <mode> — one mode, and nothing beside it.
main() {
  if (($# != 1)); then
    echo "setup: one of --open and --close, not '$*' — usage: $usage" >&2
    exit 2
  fi
  case "$1" in
    --open) open ;;
    --close) close ;;
    *) echo "setup: unknown argument '$1' — usage: $usage" >&2; exit 2 ;;
  esac
}

main "$@"
