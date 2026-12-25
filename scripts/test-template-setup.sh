#!/usr/bin/env bash
#
# Self-test of the template setup (TEMPLATE-SETUP.md) against this repository's own files.
#
# The setup promises two things the fixture tests of the single checks cannot see, because they
# hold only on the real scaffold: that the rule docs/template-identity of scripts/check-docs.sh,
# with the rule of the same name in the check of each host's adapter (DOC_CHECKS), names every
# placeholder the setup leaves behind once its file is gone, and that a project which has done
# every step is green. Each case copies the repository's files into a throwaway git repository
# and runs the checks against the copy:
#
#   1. Setup file deleted, nothing else done: the DOC_CHECKS name each placeholder of steps 1,
#      2, 3, and 5 that is still in the tree, and the README's notes that point at the setup
#      file while they are there, and the setup skill left behind. Every file that carries a
#      token of a placeholder (TOKENS) is named in its output, so a placeholder added to a file
#      no row knows of fails here.
#   2. The remaining steps done, as an agent would do them from the steps' wording: no token is
#      left, and the DOC_CHECKS, check-traceability.sh, and check-devcontainer.sh pass.
#   3. The same, on the path 'No Dev Container?' of 'A small project': .devcontainer/ deleted and
#      the rest of what the container brings removed as the path lists it, nothing superseded.
#      The DOC_CHECKS, check-traceability.sh, and check-devcontainer.sh pass. It runs while the
#      path is open, before a project has begun it.
#   4. --close, run by a copy's own script: it refuses on a copy that carries the template's title
#      (the template's own README, or that title put back where step 1 removed it), and after step
#      1, also once the setup file was deleted by hand, removes what close_setup lists and keeps a
#      NOTE block of the project's own. Of the files under docs/plan/ and docs/backlog/ it removes
#      the template's and keeps a ticket the project wrote, after a 'Use this template' commit
#      and in an adoption, and names each file it removed and kept. It refuses a copy no commit
#      holds and removes nothing. The setup file's opening paragraph names the two directories.
#   5. The form of a finding about the template: the close deletes the issue template
#      .github/ISSUE_TEMPLATE/template-finding.md, so the design-revision skill carries its fields
#      in the code block of template-findings.md, which its section on what the work cost and what
#      slowed it names: each field of the form, and no field the form lacks.
#   6. Another host (NUC-host-is-an-adapter §6): the GitHub adapter deleted, one CI file written,
#      and every step done as in case 2. On a PATH without gh, the copy's own check runner is
#      green, and its hooks pass a commit off main and refuse one on main.
#   7. The setup file names each path the GitHub adapter tracks, so its section on another host
#      lists everything that goes.
#
# A project partway through the setup has replaced some placeholders already. Case 1 asks only
# for those still present, and an edit of case 2 that finds nothing to change does nothing, so
# the test holds at every point of the setup. A placeholder the scaffold rewords so that an edit
# no longer applies stays in the copy, and case 2 fails on it.
#
# The setup file goes together with this script and its 'run' line in scripts/check-all.sh,
# which --close removes; the one job of CI runs it through that line, so the workflow keeps no
# step of its own to remove. Should the script outlive the file, it says there
# is nothing left to test and passes.
#
# With --open it tests nothing and lists what the setup still leaves open, for a session that
# resumes it: what check-docs.sh names on the copy of case 1, its findings about the setup file
# aside, each section of the specification still reading '…', step 6 while the job of checks.yml
# sets no toolchain up and the README names a command, and step 7 while the Building
# blocks of docs/ARCHITECTURE.md name no golden path. Case 1 holds the listing to what
# check-docs.sh names, to the sections that carry a '…', and to the two steps, which close also
# where what they read is longer than a pipe holds.
#
# Case 1 expects each finding of check-docs.sh by its key and subjects, never by its wording. --open
# reads more of the output's form: it lists the lines of check-docs.sh that start with '  - ', one
# finding each. A port of the check must keep that form for --open to list its findings.
#
# With --close it tests nothing and closes the setup in this repository: it removes the setup
# file and what exists only for it, as close_setup lists, this script included. Case 2 makes the
# same edits on its copy, and case 4 runs --close on a copy. It refuses while the README carries
# the template's title, so the template's own tree stays, and while no commit holds the setup
# file, since only that commit tells the template's plan and backlog from the project's.
#
# No '# Inputs:' line: it reads the whole tree, so scripts/check-all.sh runs it in its
# --changed mode too.
#
# Pure bash + coreutils/sed/awk/grep/tar, plus git to enumerate the files and build the copy. Usage:
#     scripts/test-template-setup.sh [--open|--close]
# Exit code 0 when every case passes, with --open, or once --close has closed the setup; 1 when
# a case fails; 2 on an unknown argument, or on a --close refused for the template's title or for
# a copy no commit holds.

set -uo pipefail

# shellcheck source-path=SCRIPTDIR source=lib/selftest.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/selftest.sh"

# Once the setup file is gone there is nothing to test or list. --close still runs: a setup file
# deleted by hand leaves the rest of what the close removes behind.
if [[ ! -f "$ROOT/TEMPLATE-SETUP.md" ]]; then
  case "${1:-}" in
    "" | --open)
      echo "Template setup self-test: TEMPLATE-SETUP.md is gone, the setup is done — nothing to test."
      exit 0 ;;
    --close) ;;
    *) echo "test-template-setup: unknown argument '$1' — usage: scripts/test-template-setup.sh [--open|--close]" >&2; exit 2 ;;
  esac
fi

# copy <name> — the repository's files (tracked, and new ones git does not ignore) in a fresh git
# repository, printed as its path. Symlinks stay symlinks.
copy() {
  local dir="$work/$1"
  mkdir -p "$dir"
  git -C "$ROOT" ls-files --cached --others --exclude-standard -z \
    | (cd "$ROOT" && tar --null -T - -cf - 2>/dev/null) | tar -xf - -C "$dir"
  git -C "${dir:?}" init -q -b setup
  echo "$dir"
}

# stage <dir> — let the checks see the copy's files the way they see a working tree.
stage() { fixture "$1"; git -C "${1:?}" add -A; }

# edit <dir> <file> <sed script> — apply one edit of the setup to the copy, where the file exists.
# The file is written in place, so it keeps its mode, a script its executable bit.
edit() {
  [[ ! -f "$1/$2" ]] || { sed "$3" "$1/$2" > "$1/$2.tmp" && cat "$1/$2.tmp" > "$1/$2" && rm "$1/$2.tmp"; }
}

# run_check <dir> <script> — run one check against the copy; prints its output and exit code.
run_check() { fixture "$1"; bash "$ROOT/scripts/$2" --root "$1" 2>&1; }

# DOC_CHECKS — the checks that name what the setup leaves open, relative to scripts/:
# check-docs.sh, and the check of each host's adapter, which holds the placeholders in the
# adapter's files (NUC-host-is-an-adapter §2). run_checks <dir> runs each against the copy.
DOC_CHECKS=(check-docs.sh)
for f in "$ROOT"/scripts/host/*/check-*.sh; do [[ -f "$f" ]] && DOC_CHECKS+=("${f#"$ROOT"/scripts/}"); done
run_checks() { local s; for s in "${DOC_CHECKS[@]}"; do run_check "$1" "$s"; done; }

# expect_pass <name> <dir> <script> — the check must pass on the copy.
expect_pass() {
  local name="$1" dir="$2" script="$3" out rc
  out="$(run_check "$dir" "$script")"; rc=$?
  if ((rc == 0)); then
    passed=$((passed + 1))
    return
  fi
  failed=$((failed + 1))
  echo "FAIL: $name ($script exited $rc)" >&2
  while IFS= read -r l; do printf '    %s\n' "$l"; done <<< "$out" >&2
}

# open_steps — what the setup still leaves open, for a session that resumes it: what
# check-docs.sh names on a copy without the setup file, its findings about that file aside, and
# each section of the specification still reading '…'. One line each.
open_steps() {
  local d
  d="$(copy open)"
  rm "$d/TEMPLATE-SETUP.md"
  stage "$d"
  run_checks "$d" | grep '^  - ' | grep -v 'TEMPLATE-SETUP\.md'
  awk -v q="'" '/^## / { section = substr($0, 4); next }
       /(^|[ *])…$/ && !(section in seen) {
         seen[section]; print "  - docs/SPECIFICATION.md: the section " q section q " still reads " q "…" q
       }' "$ROOT/docs/SPECIFICATION.md"
  open_toolchain "$ROOT"
  open_golden_path "$ROOT"
}

# open_toolchain <dir> — step 6: no job of checks.yml that runs the list of scripts/check-all.sh
# has a step beside the checkout, the install of nuc, and its gate step, while the README names a
# command to run. A step is a list item under a job's 'steps:', and a job of the project's own
# that runs no gate step sets nothing up for it (NUC-host-is-an-adapter §4).
open_toolchain() {
  local wf="$1/.github/workflows/checks.yml" none
  [[ -f "$wf" ]] || return 0
  none="$(grep -cE '^- \*\*(Build|Test|Lint|Run):\*\* none$' "$1/README.md" 2>/dev/null)"
  ((none == 4)) && return 0
  awk 'function step_done() {
         if (step != "") {
           if (step ~ /run:[[:space:]]+(bash[[:space:]]+scripts\/check-all\.sh|nuc[[:space:]]+gate[[:space:]])/) runner = 1
           else if (step !~ /uses:[[:space:]]+(actions\/checkout|hivevm\/nuc-tools)@/) other = 1
         }
         step = ""
       }
       function job_done() { step_done(); if (runner && other) found = 1; runner = other = in_steps = 0 }
       /^[[:space:]]*(#|$)/ { next }
       /^jobs:/ { j = 1; next }
       !j { next }
       /^  [a-z][a-z0-9_-]*:[[:space:]]*$/ { job_done(); next }
       /^    steps:[[:space:]]*$/ { in_steps = 1; next }
       /^    [a-z]/ { step_done(); in_steps = 0; next }
       in_steps && /^(    |      )- / { step_done(); step = $0; next }
       in_steps { step = step "\n" $0 }
       END { job_done(); exit !found }' "$wf" \
    || echo "  - step 6: the job of .github/workflows/checks.yml sets no toolchain up before its gate step"
}

# open_golden_path <dir> — step 7: no entry of the Building blocks of the overview names a golden
# path. An entry is a list item, so the scaffold's sentence that says where it goes never counts.
open_golden_path() {
  local doc="$1/docs/ARCHITECTURE.md"
  [[ -f "$doc" ]] || return 0
  grep -qiE '^- .*golden path' <<< "$(sed -n '/^## Building blocks/,/^## [^B]/p' "$doc")" \
    || echo "  - step 7: docs/ARCHITECTURE.md names no golden path under Building blocks"
}

# close_setup <dir> — the close of the setup in the tree: the setup file, the README's notes
# that point at it and its row in the Project Layout block, the setup skill and its pointer,
# this script with its 'run' line, the issue template for findings
# about the template, and the template's own plan and backlog. The same edits make case 2.
close_setup() {
  local d="$1"
  rm -f "$d/TEMPLATE-SETUP.md"
  rm -rf "$d/.agents/skills/setup-project" "$d/.claude/skills/setup-project"
  # A finding goes to the template's repository, not to the project's
  # (NUC-template-learns-from-projects §6).
  rm -f "$d/.github/ISSUE_TEMPLATE/template-finding.md"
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
  edit "$d" scripts/check-all.sh '/ scripts\/test-template-setup\.sh$/d'
  rm -f "$d/scripts/test-template-setup.sh"
  close_template_work "$d"
}

# close_template_work <dir> — the template's own plan and backlog: the files under docs/plan/ and
# docs/backlog/ that the commit which added the setup file added, the copy of the template. A file
# the project wrote there stays, and a directory left empty goes. Each file removed there and each
# kept is printed. Where no commit holds the setup file, nothing there tells the template's files
# from the project's, so none is removed; close refuses such a copy before it gets here.
close_template_work() {
  local d="$1" first f
  local -a brought kept
  first="$(git -C "$d" log --diff-filter=A --format=%H -- TEMPLATE-SETUP.md 2>/dev/null | tail -n 1)"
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

# close — close the setup in this repository, once step 1 has given it its own name and a commit
# holds the copy of the template: the template's own tree is never closed, and only that commit
# tells the template's plan and backlog from the project's.
close() {
  if grep -q '^# NUC — an Agentic' "$ROOT/README.md" 2>/dev/null; then
    echo "test-template-setup: the README still carries the template's title — close the setup after step 1." >&2
    exit 2
  fi
  if [[ -z "$(git -C "$ROOT" log -n 1 --diff-filter=A --format=%H -- TEMPLATE-SETUP.md 2>/dev/null)" ]]; then
    echo "test-template-setup: no commit holds the copy of the template — commit it first, so the close can tell the template's plan and backlog from the project's." >&2
    exit 2
  fi
  close_setup "$ROOT"
  echo "Template setup closed. Run scripts/check-all.sh: check-docs.sh names what the setup left open."
  exit 0
}

case "${1:-}" in
  "") ;;
  --open) open_steps; exit 0 ;;
  --close) close ;;
  *) echo "test-template-setup: unknown argument '$1' — usage: scripts/test-template-setup.sh [--open|--close]" >&2; exit 2 ;;
esac

# pass; fail <message> — count a case as passed, or as failed with the message.
pass() { passed=$((passed + 1)); }
fail() { failed=$((failed + 1)); echo "FAIL: $1" >&2; }

# setup_steps <dir> — the steps of the setup, done in the copy as an agent would do them.
setup_steps() {
  local d="$1" doc
  close_setup "$d" >/dev/null
  # Step 1: the project's identity.
  edit "$d" README.md 's/^# NUC — .*/# Fixture/'
  edit "$d" README.md 's/^\*\*NUC\*\* is named after.*/**Fixture** answers questions./'
  edit "$d" README.md '/^## Why NUC$/,/^## Overview$/{/^## Overview$/!d;}'
  edit "$d" .devcontainer/devcontainer.json 's/"name": "NUC DevContainer"/"name": "Fixture"/'
  edit "$d" README.md '/^\[!\[.*hivevm\/nuc/d'
  edit "$d" LICENSE 's/^\(Copyright .*\) Maintainer$/\1 Fixture Owner/'
  edit "$d" .github/CODEOWNERS 's|^# \(/docs/[^ ]*\) @owner$|\1 @fixture|'
  edit "$d" .github/CODEOWNERS '/^# TODO: add a code owner/,/^# would enforce nothing/d'
  edit "$d" SECURITY.md 's/<!-- TODO: add a security contact address -->/security@example.invalid/'
  edit "$d" CODE_OF_CONDUCT.md 's/<!-- TODO: add a contact address[^>]*-->/conduct@example.invalid/'
  # Step 4: an accepted ADR for each required role, with its row in the index. A role an accepted
  # ADR of the copy fills already, as a project's own once it has done the step, gets none: a
  # second would fail as several.
  local role cat=OPS roles f filled
  read -r -a roles <<< "$(bash -c 'source "$1" && echo "${ADR_ROLES[*]}"' _ "$ROOT/scripts/lib/adr.sh")"
  for role in "${roles[@]}"; do
    filled=0
    # The header fields above the first section, the Role trimmed, as check-docs.sh reads them.
    for f in "$d"/docs/adr/*.md; do
      awk -v r="$role" '/^## / { exit }
        /^- \*\*Role:\*\*/ { v = $0; sub(/^- \*\*Role:\*\*[[:space:]]*/, "", v); sub(/[[:space:]]+$/, "", v); if (v == r) role = 1 }
        /^- \*\*Status:\*\*[[:space:]]*🟢/ { accepted = 1 }
        END { exit !(role && accepted) }' "$f" && filled=1
    done
    ((filled)) && continue
    printf '# %s: The %s\n\n- **Status:** 🟢 accepted\n- **Role:** %s\n- **Applies to:** the %s\n\n## Enforcement\n\n**Not mechanically decidable:** the fixture.\n' \
      "$cat-fixture-$role" "$role" "$role" "$role" > "$d/docs/adr/$cat-fixture-$role.md"
    awk -v row="| [$cat-fixture-$role]($cat-fixture-$role.md) | The $role | the $role | 🟢 accepted |" '
      /^### Binding/ { binding = 1 }
      binding && !done && $0 == "None yet." {
        print "| ADR | Title | Applies to | Status |"; print "|-----|-------|------------|--------|"
        print row; done = 1; next }
      { print } /^\|-----/ && !done { print row; done = 1 }' "$d/docs/adr/README.md" > "$d/adr.tmp" \
      && mv "$d/adr.tmp" "$d/docs/adr/README.md"
  done
  # Step 3: the project idea, and the documents of docs/ named and without scaffold entries.
  for doc in SPECIFICATION ARCHITECTURE GLOSSARY CONVENTIONS; do
    edit "$d" "docs/$doc.md" '1s/<Project Name>/Fixture/'
  done
  edit "$d" docs/SPECIFICATION.md \
    's/\*\*\(G-[0-9]*\)\*\* — …$/**\1** — When asked, the system shall answer./'
  edit "$d" docs/SPECIFICATION.md 's/<Quality, e\.g\. [^>]*>/Simplicity/'
  edit "$d" docs/ARCHITECTURE.md '/^- \*\*<Part>\*\*/,/^$/d'
  # shellcheck disable=SC2016  # "$" is sed's last line, not a shell expansion
  edit "$d" docs/GLOSSARY.md '/^- \*\*<Term>\*\*/,$d'
  edit "$d" docs/CONVENTIONS.md '/^- \*\*<Convention>\*\*/d'
  # Step 5: the README's Overview and Usage, and its commands; "none" where there is nothing to
  # run.
  edit "$d" README.md 's/^Describe what this project does.*/Fixture answers questions./'
  edit "$d" README.md 's/^TODO — show a minimal example.*/Run fixture ask./'
  for field in Build Test Lint Run; do
    edit "$d" README.md "s/^- \*\*$field:\*\* TODO.*/- **$field:** none/"
  done
  # The project's first part at the top level, named in the Project Layout as the setup says.
  mkdir -p "$d/src" && printf '#!/usr/bin/env bash\necho fixture\n' > "$d/src/fixture.sh"
  awk '{ print } /^README\.md / && !done { print "src/                  # the fixture'"'"'s code"; done = 1 }' \
    "$d/CONTRIBUTING.md" > "$d/CONTRIBUTING.md.tmp" && mv "$d/CONTRIBUTING.md.tmp" "$d/CONTRIBUTING.md"
}

# commit_copy <dir> <message> — commit everything in the copy, as 'Use this template' or an
# adoption's copy commit does before the close.
commit_copy() {
  fixture "$1"
  git -C "$1" add -A && git -C "$1" -c user.name=t -c user.email=t@t commit -qm "$2"
}

# --- case 6: another host, without the adapter and without gh ---------------------------------

# Verifies: NUC-host-is-an-adapter
# A project on another host walks the setup file's section on it (clause 6): it deletes the
# GitHub adapter, writes one CI file that installs nuc and calls the check runner, names that file
# in the Project Layout in place of the adapter's rows, and drops the links to the adapter's
# files. Then every step is done and the setup closed. On a PATH without gh, the copy's own check
# runner is green, and its hooks pass a commit off main and refuse one on main, as with the
# adapter. The runner runs with --changed against a main at that commit: every check and sensor
# runs, and of the self-tests, which this run tests on the same core, only those without inputs:
# the runner's own self-test stays out, as does each whose inputs the copy keeps. The copy's
# boundary check fails on a core script that reads the adapter's directory.
# It runs only while the adapter is there to remove: once a project has removed it, its own check
# runner is this proof. In this project it runs no more since step 6 is done: the runner would
# build the whole workspace in the copy, and the project's own documents, workflows, and ADRs name
# the adapter, so a move to another host is work of its own that this walk does not cover.
# It copies the tree and runs the copy's own check runner, the costliest case of this test, so it
# runs in the background beside cases 1 to 5 and 7, with counts of its own that it writes for the
# summary.
another_host() {
  local d nogh out rc passed=0 failed=0
  d="$(copy another-host)"
  commit_copy "$d" template
  rm -rf "${d:?}/.github" "${d:?}/scripts/host/github"
  rmdir "$d/scripts/host" 2>/dev/null
  awk '/^(\.github\/|\.github\/workflows\/|scripts\/host\/github\/) / { skip = 1; next }
       skip && /^ +#/ { next }
       { skip = 0; print }
       /^nuc\.toml / { print ".ci.yml               # the CI: one job that installs nuc and calls scripts/check-all.sh" }' \
    "$d/CONTRIBUTING.md" > "$d/CONTRIBUTING.md.tmp" && mv "$d/CONTRIBUTING.md.tmp" "$d/CONTRIBUTING.md"
  for f in CONTRIBUTING.md SECURITY.md; do
    edit "$d" "$f" 's#\[\([^]]*\)\](\(\.github/\|scripts/host/github/\)[^)]*)#\1#g'
  done
  printf 'checks:\n  script:\n    - install nuc from its release\n    - bash scripts/check-all.sh\n' > "$d/.ci.yml"
  setup_steps "$d"
  commit_copy "$d" setup
  nogh="$(path_without gh)"
  if ! PATH="$nogh" command -v gh >/dev/null; then pass; else fail "the PATH of case 6 still finds gh"; fi
  git -C "$d" branch main
  out="$(cd "$d" && PATH="$nogh" bash "$d/scripts/check-all.sh" --changed 2>&1)"; rc=$?
  if ((rc == 0)); then pass
  else
    fail "the check runner on another host, without the adapter and gh, exits $rc"
    grep -v -e '^ok: ' -e '^sensor: ' <<< "$out" | sed 's/^/    /' >&2
  fi
  if grep -q "^ok: Check runner self-test — skipped" <<< "$out"; then pass
  else fail "the check runner on another host runs its own self-test with --changed"; fi
  git -C "$d" config core.hooksPath .githooks
  echo 'echo more' >> "$d/src/fixture.sh"
  git -C "$d" add -A
  if out="$(PATH="$nogh" git -C "$d" -c user.name=t -c user.email=t@t commit -qm more 2>&1)"; then pass
  else fail "the pre-commit hook on another host refuses a commit off main: $out"; fi
  git -C "$d" switch -q main
  out="$(PATH="$nogh" git -C "$d" -c user.name=t -c user.email=t@t commit -q --allow-empty -m x 2>&1)"; rc=$?
  if ((rc != 0)) && [[ $'\n'"$out"$'\n' == *"[hook/commit-on-main:main]"$'\n'* ]]; then pass
  else fail "the pre-commit hook on another host does not refuse a commit on main: $out"; fi
  # The copy's boundary check still holds the core to no reading of the adapter's directory.
  printf '#!/usr/bin/env bash\ncat .github/x\n' > "$d/scripts/reads-adapter.sh"
  out="$(PATH="$nogh" bash "$d/scripts/check-boundary.sh" 2>&1)"; rc=$?
  if ((rc == 1)) && grep -q "scripts/reads-adapter.sh:2: .*\[boundary/core:adapter\]$" <<< "$out"; then pass
  else fail "the boundary check on another host passes a core script that reads .github/: $out"; fi
  echo "$passed $failed" > "$work/another-host.counts"
}
another_host_job=""
if [[ -d "$ROOT/scripts/host/github" && -n "$(open_toolchain "$ROOT")" ]]; then
  # In a process group of its own, so that a stop of this test stops the copy's runner with it.
  set -m
  another_host &
  another_host_job=$!
  set +m
  trap 'kill -TERM -- "-$another_host_job" 2>/dev/null; rm -rf "$work"' EXIT
  trap 'exit 143' TERM INT
fi

# --- case 1: the setup file deleted, nothing else done ----------------------------------------

# TOKENS — what marks a placeholder of the scaffold; SCAFFOLD — the files that may carry one.
# Both are the template's own: a project's files, and a TODO or an owner of its own, are not
# read, so the scan holds while a project is partway through the setup.
TOKENS='<Project Name>|TODO: add a |^- \*\*<[A-Z][a-z]+>\*\*|@owner$|\*\*NUC\*\*|NUC DevContainer|^## Why NUC$|^Describe what this project|^TODO — show'
SCAFFOLD='^(README|CONTRIBUTING|SECURITY|CODE_OF_CONDUCT|AGENTS)\.md$|^LICENSE$|^docs/[A-Z]+\.md$|^\.github/CODEOWNERS$|^\.devcontainer/devcontainer\.json$'

# scaffold_tokens <dir> — every file of the tree that still carries a token, one per line.
scaffold_tokens() {
  local f
  while IFS= read -r f; do
    [[ -f "$1/$f" ]] && grep -qE "$TOKENS" "$1/$f" && echo "$f"
  done < <(git -C "${1:?}" ls-files --cached --others --exclude-standard | grep -E "$SCAFFOLD")
}

# Each row: the file, a pattern that finds the placeholder in it, and the finding check-docs.sh
# reports while the placeholder is there, as a field of a fixture table: its key and its subjects
# (table_holds of scripts/lib/selftest.sh), never its wording. The pattern may hold a '|'; the
# field holds none.
PLACEHOLDERS=(
  "README.md|^# NUC — |docs/template-identity:title @ README.md"
  "README.md|^\*\*NUC\*\* is named after|docs/template-identity:intro @ README.md"
  "README.md|^## Why NUC$|docs/template-identity:why @ README.md"
  "README.md|^Describe what this project does|docs/template-identity:overview @ README.md"
  "README.md|^TODO — show a minimal example|docs/template-identity:usage @ README.md"
  "README.md|^\[!\[[^]]*\]\([^)]*hivevm/nuc([/)?#&]|\.svg|$)|docs/template-identity:badge @ README.md"
  ".devcontainer/devcontainer.json|\"name\": \"NUC DevContainer\"|docs/template-identity:container @ .devcontainer/devcontainer.json"
  "LICENSE|^Copyright .* Maintainer$|docs/template-identity:copyright @ LICENSE"
  "SECURITY.md|TODO: add a security contact|docs/template-identity:security @ SECURITY.md"
  "CODE_OF_CONDUCT.md|TODO: add a contact address|docs/template-identity:conduct @ CODE_OF_CONDUCT.md"
  ".github/CODEOWNERS|^# /docs/|github/template-identity:codeowners @ .github/CODEOWNERS"
  ".github/CODEOWNERS|^# TODO: add a code owner|github/template-identity:instruction @ .github/CODEOWNERS"
  "docs/SPECIFICATION.md|^# .*<Project Name>|docs/template-identity:projectname @ docs/SPECIFICATION.md"
  "docs/ARCHITECTURE.md|^# .*<Project Name>|docs/template-identity:projectname @ docs/ARCHITECTURE.md"
  "docs/GLOSSARY.md|^# .*<Project Name>|docs/template-identity:projectname @ docs/GLOSSARY.md"
  "docs/CONVENTIONS.md|^# .*<Project Name>|docs/template-identity:projectname @ docs/CONVENTIONS.md"
  "docs/SPECIFICATION.md|\*\*[GQ]-[0-9]+\*\* — (…|<Quality)|docs/template-identity:criterion @ docs/SPECIFICATION.md"
  "docs/ARCHITECTURE.md|^- \*\*<Part>\*\*|docs/template-identity:part @ docs/ARCHITECTURE.md"
  "docs/GLOSSARY.md|^- \*\*<Term>\*\*|docs/template-identity:term @ docs/GLOSSARY.md"
  "docs/CONVENTIONS.md|^- \*\*<Convention>\*\*|docs/template-identity:convention @ docs/CONVENTIONS.md"
  "README.md|^- \*\*(Build|Test|Lint|Run):\*\* TODO|docs/template-identity:command @ README.md"
  ".github/ISSUE_TEMPLATE/template-finding.md|^name: Template finding$|github/template-identity:finding @ .github/ISSUE_TEMPLATE/template-finding.md"
  "README.md|\(TEMPLATE-SETUP\.md\)|docs/links:broken @ README.md @ TEMPLATE-SETUP.md"
  "CONTRIBUTING.md|^TEMPLATE-SETUP\.md |docs/project-layout:missing @ CONTRIBUTING.md @ TEMPLATE-SETUP.md"
  ".agents/skills/setup-project/SKILL.md|\(\.\./\.\./\.\./TEMPLATE-SETUP\.md\)|docs/links:broken @ .agents/skills/setup-project/SKILL.md @ ../../../TEMPLATE-SETUP.md"
)

d="$(copy pending)"
rm "$d/TEMPLATE-SETUP.md"
stage "$d"
out="$(run_checks "$d")"
for row in "${PLACEHOLDERS[@]}"; do
  file="${row%%|*}"
  rest="${row#*|}"
  field="${rest##*|}"
  pattern="${rest%|*}"
  if [[ ! -f "$ROOT/$file" ]] || ! grep -qE "$pattern" "$ROOT/$file"; then continue; fi
  if table_holds "$out" "$field"; then
    passed=$((passed + 1))
  else
    failed=$((failed + 1))
    echo "FAIL: once the setup file is gone, check-docs.sh does not report: $field" >&2
  fi
done
# Every file that carries a token must be named by the rule docs/template-identity: a placeholder
# in a file no row above knows of is one the rule docs/template-identity does not hold either. A
# finding of the rule docs/template-identity names it as a datum before its key.
identity_names() {
  local l
  while IFS= read -r l; do
    [[ "$l" =~ ^(.*)\[[a-z]+/template-identity:[a-z]+\]$ ]] && table_datum "${BASH_REMATCH[1]}" "$1" && return 0
  done <<< "$out"
  return 1
}
while IFS= read -r file; do
  if identity_names "$file"; then
    passed=$((passed + 1))
  else
    failed=$((failed + 1))
    echo "FAIL: $file carries a placeholder of the scaffold, and check-docs.sh names no placeholder in it" >&2
  fi
done < <(scaffold_tokens "$ROOT")

# --- case 1, read by --open: what is open, without the findings about the setup file -----------

open="$(open_steps)"
# What check-docs.sh names on the copy: each finding about the setup file is a link to it
# (docs/links:broken) or its row in the Project Layout (docs/project-layout:missing), left out;
# every other one is listed.
while IFS= read -r l; do
  [[ "$l" == "  - "* ]] || continue
  if [[ "$l" != *"TEMPLATE-SETUP.md"* ]]; then
    if [[ "$open" == *"$l"* ]]; then pass; else fail "--open does not list what check-docs.sh names:$l"; fi
    continue
  fi
  if table_holds "$l" "docs/links:broken @ TEMPLATE-SETUP.md" \
    || table_holds "$l" "docs/project-layout:missing @ CONTRIBUTING.md @ TEMPLATE-SETUP.md"; then pass
  else fail "a finding about the setup file that is neither a link nor its layout row:$l"; fi
  if [[ "$open" != *"$l"* ]]; then pass; else fail "--open lists a finding about the setup file:$l"; fi
done <<< "$out"
# The sections of the specification with a line still ending in '…', read here line by line:
# each is listed once, and no other.
declare -A unwritten=()
section=""
while IFS= read -r l; do
  if [[ "$l" == "## "* ]]; then section="${l#\#\# }"; continue; fi
  if [[ -n "$section" && ( "$l" == "…" || "$l" == *" …" || "$l" == *"*…" ) ]]; then
    unwritten["$section"]=1
  fi
done < "$ROOT/docs/SPECIFICATION.md"
for section in "${!unwritten[@]}"; do
  if [[ "$open" == *"  - docs/SPECIFICATION.md: the section '$section' still reads '…'"* ]]; then pass
  else fail "--open does not list the section '$section', which still reads '…'"; fi
done
listed="$(grep -c "still reads '…'" <<< "$open")"
if ((listed == ${#unwritten[@]})); then pass
else fail "--open lists $listed sections of the specification, and ${#unwritten[@]} still read '…'"; fi
# Steps 6 and 7: open on the scaffold, closed by a step of the one job that sets a toolchain up,
# by commands that are all "none", and by a golden path named under Building blocks. A job of
# the project's own beside the one job sets nothing up there and leaves step 6 open. The scaffold
# is built here, never read from the tree this self-test runs in: a project does steps 6 and 7
# while the setup file still exists, and its tree then lists neither.
# Verifies: NUC-host-is-an-adapter
d="$work/scaffold"
mkdir -p "$d/.github/workflows" "$d/docs"
printf -- '- **%s:** TODO: the command the toolchain ADR chose.\n' Build Test Lint Run > "$d/README.md"
one_job='jobs:\n  checks:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: actions/checkout@v7\n        with:\n          fetch-depth: 0\n      - name: Install nuc\n        uses: hivevm/nuc-tools@v0\n      - name: Run the checks, the sensors, and the self-tests\n        run: bash scripts/check-all.sh --verbose\n'
# shellcheck disable=SC2059 # the job is the format, its escapes the line breaks
printf "$one_job" > "$d/.github/workflows/checks.yml"
printf '## Building blocks\n\n- **<Part>** — what it does.\n\n## Decisions\n' > "$d/docs/ARCHITECTURE.md"
scaffold="$(open_toolchain "$d"; open_golden_path "$d")"
for l in "step 6: the job of .github/workflows/checks.yml sets no toolchain up" "step 7: docs/ARCHITECTURE.md names no golden path"; do
  if [[ "$scaffold" == *"$l"* ]]; then pass; else fail "--open on the scaffold does not list: $l"; fi
done
printf '  build:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: actions/setup-something@v1\n      - run: make\n' \
  >> "$d/.github/workflows/checks.yml"
if [[ -n "$(open_toolchain "$d")" ]]; then pass; else fail "--open takes a job of the project's own for step 6"; fi
# --open lists what steps 6 and 7 read in this tree, whatever the tree's state.
steps="$(open_toolchain "$ROOT"; open_golden_path "$ROOT")"
if [[ "$open" == *"$steps"* ]]; then pass; else fail "--open does not list what steps 6 and 7 read here:$steps"; fi
d="$(copy steps-6-7)"
# This project's workflow sets its toolchain up, so the copy gets the scaffold's.
# shellcheck disable=SC2059 # the job is the format, its escapes the line breaks
printf "$one_job" > "$d/.github/workflows/checks.yml"
if [[ -n "$(open_toolchain "$d")" ]]; then pass; else fail "--open does not list step 6 on the template's workflow"; fi
awk '/^      - name: Run the checks, the sensors, and the self-tests$/ { print "      - uses: actions/setup-something@v1" } { print }' \
  "$d/.github/workflows/checks.yml" > "$d/checks.tmp" && mv "$d/checks.tmp" "$d/.github/workflows/checks.yml"
if [[ -z "$(open_toolchain "$d")" ]]; then pass; else fail "--open lists step 6 beside a toolchain set up in the one job"; fi
d="$(copy steps-6-none)"
for field in Build Test Lint Run; do edit "$d" README.md "s/^- \*\*$field:\*\* TODO.*/- **$field:** none/"; done
if [[ -z "$(open_toolchain "$d")" ]]; then pass; else fail "--open lists step 6 where the README runs nothing"; fi
edit "$d" docs/ARCHITECTURE.md 's/^- \*\*<Part>\*\*.*/- **Greeter** — the golden path: one request answered end to end./'
if [[ -z "$(open_golden_path "$d")" ]]; then pass; else fail "--open lists step 7 beside a golden path named under Building blocks"; fi
# Steps 6 and 7 again, where what the listing reads is longer than a pipe holds and the entry
# that closes the step comes first: a grep that exits at that entry before the rest is written
# cuts the writer off, and the step reads as open.
d="$work/steps-6-7-long"
mkdir -p "$d/.github/workflows" "$d/docs"
pad="$(printf '%*s' 200000 '' | tr ' ' z)"
printf '%s\n' '- **Build:** make' > "$d/README.md"
printf 'jobs:\n  checks:\n    steps:\n      - run: make deps\n      - name: z%s\n        run: bash scripts/check-all.sh\n' "$pad" \
  > "$d/.github/workflows/checks.yml"
printf '## Building blocks\n\n- **Greeter** — the golden path.\n- **Padding** — %s\n' "$pad" \
  > "$d/docs/ARCHITECTURE.md"
if [[ -z "$(open_toolchain "$d")" ]]; then pass
else fail "--open lists step 6 beside a toolchain set up in the one job, before a long step"; fi
if [[ -z "$(open_golden_path "$d")" ]]; then pass
else fail "--open lists step 7 beside a golden path, before a long section"; fi
# The argument: --open prints the listing and exits 0, an unknown one exits 2.
if by_arg="$(bash "$ROOT/scripts/test-template-setup.sh" --open)"; then pass; else fail "--open does not exit 0"; fi
if [[ "$by_arg" == "$open" ]]; then pass; else fail "--open prints something else than the listing"; fi
bash "$ROOT/scripts/test-template-setup.sh" --unknown >/dev/null 2>&1
rc=$?
if ((rc == 2)); then pass; else fail "an unknown argument exits $rc, not 2"; fi

# --- case 2: every step done ------------------------------------------------------------------

d="$(copy complete)"
setup_steps "$d"
stage "$d"
# A token left after every step is a placeholder no step names.
left="$(scaffold_tokens "$d")"
if [[ -z "$left" ]]; then
  passed=$((passed + 1))
else
  failed=$((failed + 1))
  echo "FAIL: placeholders no step of the setup replaces, in: $(tr '\n' ' ' <<< "$left")" >&2
fi
for s in "${DOC_CHECKS[@]}"; do expect_pass "every step done passes the documentation checks, $s" "$d" "$s"; done
expect_pass "every step done passes the traceability check" "$d" check-traceability.sh
if [[ -f "$ROOT/scripts/check-devcontainer.sh" ]]; then
  expect_pass "every step done passes the Dev Container check" "$d" check-devcontainer.sh
fi

# --- case 3: every step done, on the small-project path without a Dev Container ----------------

# Only while the path is still open: a project that has walked it, or begun to, has no container
# left to remove, and case 2 covers what it has.
if [[ -d "$ROOT/.devcontainer" && -f "$ROOT/scripts/check-devcontainer.sh" ]]; then
  d="$(copy no-container)"
  setup_steps "$d"
  # What the container brings, removed as the small-project path lists it. The Dev Container
  # check and its self-test stay: without .devcontainer/ the check passes.
  rm -r "$d/.devcontainer"
  edit "$d" .vscode/settings.json '/^  \/\/ Manage the \*host/,/^  }$/d'
  edit "$d" .gitignore '/^# Dev Container:/,/(NUC-container-hides-host-daemon §3)\.$/d'
  edit "$d" CONTRIBUTING.md '/^## Dev Container$/,/^## Coding Agents$/{/^## Coding Agents$/!d;}'
  edit "$d" CONTRIBUTING.md '/^\.devcontainer\/ /d'
  edit "$d" CONTRIBUTING.md '/^This Dev Container preinstalls/,/^$/d'
  edit "$d" SECURITY.md '/^- \*\*The Dev Container has no access/,/^- \*\*Nothing leaves/{/^- \*\*Nothing leaves/!d;}'
  stage "$d"
  if ! grep -q '^# Dev Container:' "$d/.gitignore"; then pass
  else fail "the small-project path leaves the lock comment of .gitignore"; fi
  for s in "${DOC_CHECKS[@]}"; do expect_pass "the small-project path passes the documentation checks, $s" "$d" "$s"; done
  expect_pass "the small-project path passes the traceability check" "$d" check-traceability.sh
  expect_pass "the small-project path passes the Dev Container check" "$d" check-devcontainer.sh
fi

# --- case 4: --close, run by the copy's own script ---------------------------------------------

# On the template's tree it refuses and removes nothing. On the template the copy keeps its own
# README, so the refusal is tested against the title it ships. A derived project has replaced the
# title at step 1, which also removed the template's badges, so its copy is given the title back.
d="$(copy close-refused)"
grep -q '^\[!\[.*hivevm/nuc/' "$d/README.md" \
  || edit "$d" README.md '1i\
# NUC — an Agentic, Specification-Oriented Starter Template'
bash "$d/scripts/test-template-setup.sh" --close >/dev/null 2>&1
rc=$?
if ((rc == 2)) && [[ -f "$d/TEMPLATE-SETUP.md" ]]; then pass
else fail "--close on the template's own tree exits $rc or removes the setup file"; fi
# Once step 1 has named the project it removes what close_setup lists, and nothing names the
# setup file or this script any more.
d="$(copy close)"
edit "$d" README.md 's/^# NUC — .*/# Fixture/'
printf '\n> [!NOTE]\n> **Fixture keeps this note.**\n' >> "$d/README.md"
commit_copy "$d" template
if bash "$d/scripts/test-template-setup.sh" --close >/dev/null 2>&1; then pass
else fail "--close after step 1 does not exit 0"; fi
for f in TEMPLATE-SETUP.md scripts/test-template-setup.sh .agents/skills/setup-project/SKILL.md \
  .github/ISSUE_TEMPLATE/template-finding.md; do
  if [[ ! -e "$d/$f" ]]; then pass; else fail "--close leaves $f"; fi
done
if [[ ! -L "$d/.claude/skills/setup-project" ]]; then pass; else fail "--close leaves the skill's pointer"; fi
left="$(grep -l -e 'TEMPLATE-SETUP\.md' -e 'test-template-setup\.sh' \
  "$d/README.md" "$d/scripts/check-all.sh" "$d/.github/workflows/checks.yml")"
if [[ -z "$left" ]]; then pass; else fail "--close leaves a mention of the setup in: $left"; fi
if grep -q 'Fixture keeps this note' "$d/README.md"; then pass
else fail "--close removes a NOTE block of the project's own"; fi
if [[ -x "$d/scripts/check-all.sh" ]]; then pass
else fail "--close drops the executable bit of scripts/check-all.sh"; fi
# A setup file deleted by hand: --close still removes the rest.
d="$(copy close-after-hand)"
edit "$d" README.md 's/^# NUC — .*/# Fixture/'
commit_copy "$d" template
rm "$d/TEMPLATE-SETUP.md"
bash "$d/scripts/test-template-setup.sh" --close >/dev/null 2>&1
if [[ ! -e "$d/scripts/test-template-setup.sh" && ! -e "$d/.agents/skills/setup-project" ]]; then pass
else fail "--close after the setup file was deleted by hand leaves the script or the skill"; fi
# The template's plan and backlog go, the project's own stay. A repository created with 'Use this
# template' starts with one commit of the template's tree; the copy is given a ticket and a
# backlog entry of the template's, so the case holds while the template's own plan is empty.
d="$(copy close-plan)"
edit "$d" README.md 's/^# NUC — .*/# Fixture/'
mkdir -p "$d/docs/plan/template-work" "$d/docs/backlog"
printf '# Ticket: the template'"'"'s\n' > "$d/docs/plan/template-work/01-the-templates.md"
printf '# The template'"'"'s entry\n' > "$d/docs/backlog/the-templates-entry.md"
commit_copy "$d" template
mkdir -p "$d/docs/plan/own"
printf '# Ticket: the project'"'"'s\n' > "$d/docs/plan/own/01-the-projects.md"
out="$(bash "$d/scripts/test-template-setup.sh" --close 2>&1)"
left="$(cd "$d" && find docs/plan docs/backlog -type f 2>/dev/null | grep -vxF docs/plan/own/01-the-projects.md)"
if [[ -z "$left" ]]; then pass; else fail "--close leaves the template's plan or backlog: $left"; fi
if [[ -f "$d/docs/plan/own/01-the-projects.md" ]]; then pass
else fail "--close removes a ticket the project added after the template's commit"; fi
# It names each file it removed there and each it kept, for the human to see before committing.
if grep -qxF -- "  removed: docs/plan/template-work/01-the-templates.md" <<< "$out" \
  && grep -qxF -- "  removed: docs/backlog/the-templates-entry.md" <<< "$out" \
  && grep -qxF -- "  kept: docs/plan/own/01-the-projects.md" <<< "$out"; then pass
else fail "--close does not name each plan and backlog file it removed and kept: $out"; fi
# An adoption commits the copy of the template into a project with a plan of its own: the
# project's ticket is in an earlier commit, the template's arrives with the setup file.
d="$(copy close-adoption)"
edit "$d" README.md 's/^# NUC — .*/# Fixture/'
mkdir -p "$d/docs/plan/template-work" "$d/docs/plan/own"
printf '# Ticket: the template'"'"'s\n' > "$d/docs/plan/template-work/01-the-templates.md"
printf '# Ticket: the project'"'"'s\n' > "$d/docs/plan/own/01-the-projects.md"
git -C "$d" add docs/plan/own && git -C "$d" -c user.name=t -c user.email=t@t commit -qm project
commit_copy "$d" template
bash "$d/scripts/test-template-setup.sh" --close >/dev/null 2>&1
if [[ ! -e "$d/docs/plan/template-work" && -f "$d/docs/plan/own/01-the-projects.md" ]]; then pass
else fail "--close in an adoption does not remove the template's ticket alone"; fi
# A copy no commit holds: nothing under docs/plan/ or docs/backlog/ tells the template's files from
# the project's, and once the close ran, no later commit holds the setup file. So --close refuses
# and removes nothing.
d="$(copy close-uncommitted)"
edit "$d" README.md 's/^# NUC — .*/# Fixture/'
mkdir -p "$d/docs/plan/template-work"
printf '# Ticket: the template'"'"'s\n' > "$d/docs/plan/template-work/01-the-templates.md"
out="$(bash "$d/scripts/test-template-setup.sh" --close 2>&1)"
rc=$?
if ((rc == 2)) && [[ -f "$d/TEMPLATE-SETUP.md" && -f "$d/scripts/test-template-setup.sh" \
  && -f "$d/docs/plan/template-work/01-the-templates.md" ]]; then pass
else fail "--close on an uncommitted copy exits $rc or removes a file"; fi
if [[ "$out" == "test-template-setup: no commit holds the copy of the template — commit it first, so the close can tell the template's plan and backlog from the project's." ]]; then pass
else fail "--close on an uncommitted copy does not ask to commit it first: $out"; fi
# The setup file says so where it lists what the close removes: its opening paragraph.
opening="$(awk 'NR > 2 && /^$/ { exit } NR > 2' "$ROOT/TEMPLATE-SETUP.md")"
if [[ "$opening" == *docs/plan/* && "$opening" == *docs/backlog/* ]]; then pass
else fail "TEMPLATE-SETUP.md's opening paragraph does not name the template's plan and backlog"; fi

# --- case 5: the form of a finding stands in the skill too -------------------------------------

# Verifies: NUC-template-learns-from-projects
# Each field is a '## ' heading of the issue template. The first code block of the skill's
# reference file template-findings.md, which its section on cost names, carries the same headings,
# no more and no fewer.
# The issue template is the GitHub adapter's: a project on another host has removed it, and the
# skill alone carries the form (NUC-host-is-an-adapter §6). The skill has the section on any host.
skill="$ROOT/.agents/skills/design-revision/SKILL.md"
findings="$ROOT/.agents/skills/design-revision/template-findings.md"
if grep -qE '^## [0-9]+\. What the work cost and what slowed it$' "$skill"; then pass
else fail "the design-revision skill has no section on what the work cost and what slowed it"; fi
if awk '/^## [0-9]+\. What the work cost and what slowed it$/ { s = 1; next }
         s && /^## [0-9]+\. / { exit }
         s && /\(template-findings\.md\)/ { f = 1 } END { exit !f }' "$skill"; then pass
else fail "the design-revision skill's section on cost does not name template-findings.md"; fi
if [[ -d "$ROOT/.github" ]]; then
  form="$ROOT/.github/ISSUE_TEMPLATE/template-finding.md"
  if [[ -f "$form" ]] && grep -q '^## ' "$form"; then pass
  else fail "the issue template .github/ISSUE_TEMPLATE/template-finding.md is missing or has no field"; fi
  form_fields="$(grep '^## ' "$form" 2>/dev/null)"
  skill_fields="$(awk '/^```/ { if (b) exit; b = 1; next }
                       b && /^## / { print }' "$findings")"
  while IFS= read -r field; do
    [[ -n "$field" ]] || continue
    if grep -qxF -- "$field" <<< "$skill_fields"; then pass
    else fail "the design-revision skill does not carry the field of the issue template: $field"; fi
  done <<< "$form_fields"
  while IFS= read -r field; do
    [[ -n "$field" ]] || continue
    if grep -qxF -- "$field" <<< "$form_fields"; then pass
    else fail "the design-revision skill carries a field the issue template lacks: $field"; fi
  done <<< "$skill_fields"
fi

# --- case 7: the setup file names every path of the GitHub adapter ----------------------------

# Verifies: NUC-host-is-an-adapter
# A project on another host deletes the adapter by the setup file's word (clause 6), so the file
# names each path the adapter tracks, whole and in backticks: a file added to the adapter fails
# here until the setup file says what it is.
while IFS= read -r f; do
  if grep -qF -- "\`$f\`" "$ROOT/TEMPLATE-SETUP.md"; then pass
  else fail "TEMPLATE-SETUP.md does not name the adapter's path $f"; fi
done < <(git -C "$ROOT" ls-files -- .github scripts/host/github)

# --- case 6 joins: its counts, or a failure where it stopped without them ----------------------

if [[ -n "$another_host_job" ]]; then
  wait "$another_host_job"
  if read -r more_passed more_failed 2>/dev/null < "$work/another-host.counts"; then
    passed=$((passed + more_passed)) failed=$((failed + more_failed))
  else
    fail "case 6, another host, stopped before it counted its cases"
  fi
fi

# --- summary ---------------------------------------------------------------------------------

summary "Template setup self-test"
