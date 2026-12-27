#!/usr/bin/env bash
#
# Self-test of the setup script of the setup-project skill, .agents/skills/setup-project/setup.sh.
# Verifies: NUC-host-is-an-adapter NUC-checks-run-by-nuc
#
# Each case copies this repository's files, or a small scaffold with the script, into a throwaway
# git repository and runs the copy's own script there.
#
#   1. The argument: none, two, or another than --open and --close exits 2 and changes nothing.
#   2. --open lists what nuc check names on the copy without the setup file, of docs/ and of each
#      area of a '<area>/template-identity' rule of nuc.toml, the findings about the setup file
#      aside: a link to it and its layout row. It lists each section of the specification still
#      reading '…', once. Step 7 is open on a scaffold and closes by a golden path named under
#      Building blocks, also where the section is longer than a pipe holds. Without nuc it exits 2.
#   3. --close refuses on a copy that carries the template's title (the template's own README, or
#      that title put back where step 1 removed it). After step 1, also once the setup file was
#      deleted by hand, it removes what its header lists and keeps a NOTE block of the project's
#      own. It leaves the host's files to the host adapter's setup script, that script included
#      (NUC-host-is-an-adapter §5). It removes the setup's checks of nuc.toml and nothing else
#      there. Of the files under docs/plan/ and docs/backlog/ it removes the template's and keeps
#      a ticket the project wrote, after a 'Use this template' commit and in an adoption, and
#      names each file it removed and kept. It refuses a copy no commit holds and removes
#      nothing. The setup file's opening paragraph names the two directories.
#   4. The setup file deleted, nothing else done: each file that carries a token of a placeholder
#      of the scaffold is named by a '<area>/template-identity' rule, so a placeholder added to a
#      file no rule reads fails here.
#   5. Every step done by scripted edits that follow the steps' wording, and the setup closed by
#      the copy's own scripts, the host adapter's after the core's: the close exits 0, no token is
#      left, and nuc gate passes in the copy without its [[check]] tables, which the gate that
#      runs this self-test holds. The same on a copy whose own accepted ADR fills the harness
#      role, which gets no second one, and on the path without a Dev Container of 'A small
#      project'.
#
# The script and this self-test go with the skill when the close runs. --open and the cases 4 and
# 5 run nuc from the PATH, as the Dev Container and CI install it; without nuc this self-test
# fails. The cases 2, 4, and 5 read the whole tree. The host adapter's part of the setup has a
# self-test of its own.
#
# Usage:
#     .agents/skills/setup-project/test-setup.sh
# Exit code 0 when every case passes, 1 otherwise.

set -uo pipefail

# shellcheck source-path=SCRIPTDIR source=../../lib/selftest.sh
source "$(dirname "${BASH_SOURCE[0]}")/../../lib/selftest.sh"
SETUP=.agents/skills/setup-project/setup.sh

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

# edit <dir> <file> <sed script> — apply one edit to the copy, where the file exists. The file is
# written in place, so it keeps its mode.
edit() {
  [[ -f "$1/$2" ]] || return 0
  sed "$3" "$1/$2" > "$1/$2.tmp" && cat "$1/$2.tmp" > "$1/$2" && rm "$1/$2.tmp"
}

# commit_copy <dir> <message> — commit everything in the copy, as 'Use this template' or an
# adoption's copy commit does before the close.
commit_copy() {
  fixture "$1"
  git -C "$1" add -A && git -C "$1" -c user.name=t -c user.email=t@t commit -qm "$2"
}

# run_copy <dir> [args...] — run the copy's own script; prints its output.
run_copy() {
  local d="$1"
  shift
  fixture "$d"
  bash "$d/$SETUP" "$@" 2>&1
}

pass() { passed=$((passed + 1)); }
fail() { failed=$((failed + 1)); echo "FAIL: $1" >&2; }

# mini <name> — a scaffold of the files step 7 reads, with the setup file, the script, and
# its libraries, in a fresh git repository, printed as its path. A case writes the files it reads.
mini() {
  local dir="$work/$1"
  mkdir -p "$dir/docs" "$dir/.agents/skills/setup-project"
  cp -R "$ROOT/.agents/lib" "$dir/.agents/"
  cp "$ROOT/$SETUP" "$dir/$SETUP"
  printf '# Template setup\n' > "$dir/TEMPLATE-SETUP.md"
  : > "$dir/docs/SPECIFICATION.md"
  git -C "${dir:?}" init -q -b setup
  echo "$dir"
}

# open_copy <dir> — the listing of the copy's own --open.
open_copy() { run_copy "$1" --open 2>/dev/null; }

# --- case 1: the argument ---------------------------------------------------------------------

d="$(copy arguments)"
edit "$d" README.md 's/^# NUC — .*/# Fixture/'
commit_copy "$d" template
for args in "" "--open --close" "--close --close" --root --unknown; do
  # shellcheck disable=SC2086 # each word is one argument
  out="$(run_copy "$d" $args)"
  rc=$?
  if ((rc == 2)) && [[ -f "$d/TEMPLATE-SETUP.md" && "$out" == *"usage: $SETUP --open|--close"* ]]
  then pass
  else fail "the arguments '$args' exit $rc or remove the setup file: $out"; fi
done

# --- case 2: --open ---------------------------------------------------------------------------

# What nuc check names on the copy without the setup file, of the areas --open reads: each
# finding about the setup file is a link to it (docs/links:broken) or its row in the Project
# Layout (docs/project-layout:missing), left out; every other one is listed.
d="$(copy open)"
open="$(open_copy "$d")"
rm "$d/TEMPLATE-SETUP.md"
git -C "$d" add -A
areas="docs"
areas+="$(grep -oE '"[a-z]+/template-identity"' "$ROOT/nuc.toml" \
  | sed -E 's|^"([a-z]+)/.*|\|\1|' | grep -vx '|docs' | tr -d '\n')"
out="$(nuc check --repo "$d" 2>&1)"
listed=0
while IFS= read -r l; do
  [[ "$l" =~ \[($areas)/[a-z-]+:[a-z]+\]$ ]] || continue
  listed=$((listed + 1))
  if [[ "$l" != *"TEMPLATE-SETUP.md"* ]]; then
    if [[ "$open" == *"  - $l"* ]]; then pass
    else fail "--open does not list what nuc check names: $l"; fi
    continue
  fi
  if table_holds "$l" "docs/links:broken @ TEMPLATE-SETUP.md" \
    || table_holds "$l" "docs/project-layout:missing @ CONTRIBUTING.md @ TEMPLATE-SETUP.md"
  then pass
  else fail "a finding about the setup file that is neither a link nor its layout row: $l"; fi
  if [[ "$open" != *"$l"* ]]; then pass
  else fail "--open lists a finding about the setup file: $l"; fi
done <<< "$out"
if ((listed)); then pass; else fail "nuc check names nothing on the template's copy: $out"; fi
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
  if [[ "$open" == *"  - docs/SPECIFICATION.md: the section '$section' still reads '…'"* ]]
  then pass
  else fail "--open does not list the section '$section', which still reads '…'"; fi
done
count="$(grep -c "still reads '…'" <<< "$open")"
if ((count == ${#unwritten[@]})); then pass
else fail "--open lists $count sections of the specification, and ${#unwritten[@]} still read …"
fi

# Step 7: open on the scaffold, closed by a golden path named under Building blocks, also where
# the section is longer than a pipe holds and the entry that closes the step comes first: a grep
# that exits at that entry before the rest is written cuts the writer off, and the step reads as
# open. Step 6 reads the host's workflow, and the host adapter's setup script lists it.
STEP7="step 7: docs/ARCHITECTURE.md names no golden path"
d="$(mini scaffold)"
printf '## Building blocks\n\n- **<Part>** — what it does.\n\n## Decisions\n' \
  > "$d/docs/ARCHITECTURE.md"
if [[ "$(open_copy "$d")" == *"$STEP7"* ]]; then pass
else fail "--open on the scaffold does not list: $STEP7"; fi
edit "$d" docs/ARCHITECTURE.md \
  's/^- \*\*<Part>\*\*.*/- **Greeter** — the golden path: one request answered end to end./'
if [[ "$(open_copy "$d")" != *"$STEP7"* ]]; then pass
else fail "--open lists step 7 beside a golden path named under Building blocks"; fi
d="$(mini step-7-long)"
pad="$(printf '%*s' 200000 '' | tr ' ' z)"
printf '## Building blocks\n\n- **Greeter** — the golden path.\n- **Padding** — %s\n' "$pad" \
  > "$d/docs/ARCHITECTURE.md"
if [[ "$(open_copy "$d")" != *"$STEP7"* ]]; then pass
else fail "--open lists step 7 beside a golden path, before a long section"; fi
# Without nuc, --open exits 2 and lists nothing; once the setup file is gone it has nothing to
# list and exits 0.
d="$(mini without-nuc)"
out="$(PATH="$(path_without nuc)" bash "$d/$SETUP" --open 2>/dev/null)"
rc=$?
if ((rc == 2)) && [[ -z "$out" ]]; then pass; else fail "--open without nuc exits $rc: $out"; fi
rm "$d/TEMPLATE-SETUP.md"
out="$(run_copy "$d" --open)"
rc=$?
if ((rc == 0)) && [[ "$out" == *"the setup is done"* ]]; then pass
else fail "--open without the setup file exits $rc: $out"; fi

# --- case 3: --close --------------------------------------------------------------------------

# On the template's tree it refuses and removes nothing. On the template the copy keeps its own
# README, so the refusal is tested against the title it ships. A derived project has replaced the
# title at step 1, which also removed the template's badges, so its copy is given the title back.
d="$(copy close-refused)"
grep -q '^\[!\[.*hivevm/nuc/' "$d/README.md" \
  || edit "$d" README.md '1i\
# NUC — an Agentic, Specification-Oriented Starter Template'
run_copy "$d" --close >/dev/null
rc=$?
if ((rc == 2)) && [[ -f "$d/TEMPLATE-SETUP.md" && -f "$d/$SETUP" ]]; then pass
else fail "the close on the template's own tree exits $rc or removes the setup file"; fi

# Once step 1 has named the project it removes what its header lists, and nothing names the setup
# file or this script any more.
d="$(copy close)"
edit "$d" README.md 's/^# NUC — .*/# Fixture/'
printf '\n> [!NOTE]\n> **Fixture keeps this note.**\n' >> "$d/README.md"
commit_copy "$d" template
if run_copy "$d" --close >/dev/null; then pass
else fail "the close after step 1 does not exit 0"; fi
for f in TEMPLATE-SETUP.md .agents/skills/setup-project; do
  if [[ ! -e "$d/$f" ]]; then pass; else fail "the close leaves $f"; fi
done
# What the host adapter's setup script reads and removes stays for it, the script included.
for f in "$ROOT"/.github/ISSUE_TEMPLATE/template-finding.md "$ROOT"/.github/scripts/*setup.sh; do
  [[ -e "$f" ]] || continue
  if [[ -e "$d/${f#"$ROOT"/}" ]]; then pass; else fail "the close removes ${f#"$ROOT"/}"; fi
done
if [[ ! -L "$d/.claude/skills/setup-project" ]]; then pass
else fail "the close leaves the skill's pointer"; fi
mentions=()
for f in README.md CONTRIBUTING.md .github/workflows/checks.yml; do
  [[ -f "$d/$f" ]] && mentions+=("$d/$f")
done
left="$(grep -l -e 'TEMPLATE-SETUP\.md' -e 'setup-project/setup\.sh' "${mentions[@]}")"
if [[ -z "$left" ]]; then pass; else fail "the close leaves a mention of the setup in: $left"; fi
if grep -q 'Fixture keeps this note' "$d/README.md"; then pass
else fail "the close removes a NOTE block of the project's own"; fi

# The checks of this skill in nuc.toml go, each '[[check]]' table whose label starts with 'Setup ',
# with a comment directly above it and the blank line before; a run array may span lines. A table
# of the project's own before, between, and after them stays, and so does every other line, byte
# for byte.
d="$(copy close-checks)"
edit "$d" README.md 's/^# NUC — .*/# Fixture/'
kept='minimum = "0.11.0"
rules = [
  "docs/links",
]

[[check]]
label = "Own lint"
run = ["bash", "lint.sh"]
'
between='
# The project'"'"'s own test, between the setup'"'"'s.
[[check]]
label = "Own test"
run = [
  "bash",
  "test.sh",
]
'
after='
[[check]]
label = "Setup-like but own"
run = ["true"]'
setup_one='
# The self-test of the setup skill.
[[check]]
label = "Setup self-test"
run = ["bash", ".agents/skills/setup-project/test-setup.sh"]
'
setup_two='
[[check]]
label = "Setup ShellCheck"
run = ["shellcheck", "-x", ".agents/skills/setup-project/setup.sh",
       ".agents/skills/setup-project/test-setup.sh"]
'
printf '%s%s%s%s%s\n' "$kept" "$setup_one" "$between" "$setup_two" "$after" > "$d/nuc.toml"
printf '%s%s%s\n' "$kept" "$between" "$after" > "$work/nuc.toml.want"
commit_copy "$d" template
run_copy "$d" --close >/dev/null
if cmp -s "$d/nuc.toml" "$work/nuc.toml.want"; then pass
else
  fail "the close does not remove the setup's checks of nuc.toml alone: $(diff \
    "$work/nuc.toml.want" "$d/nuc.toml")"
fi

# A setup file deleted by hand: the close still removes the rest.
d="$(copy close-after-hand)"
edit "$d" README.md 's/^# NUC — .*/# Fixture/'
commit_copy "$d" template
rm "$d/TEMPLATE-SETUP.md"
run_copy "$d" --close >/dev/null
if [[ ! -e "$d/.agents/skills/setup-project" ]]; then pass
else fail "the close after the setup file was deleted by hand leaves the skill"; fi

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
out="$(run_copy "$d" --close)"
left="$(cd "$d" && find docs/plan docs/backlog -type f 2>/dev/null \
  | grep -vxF docs/plan/own/01-the-projects.md)"
if [[ -z "$left" ]]; then pass
else fail "the close leaves the template's plan or backlog: $left"; fi
if [[ -f "$d/docs/plan/own/01-the-projects.md" ]]; then pass
else fail "the close removes a ticket the project added after the template's commit"; fi
# It names each file it removed there and each it kept, for the human to see before committing.
if grep -qxF -- "  removed: docs/plan/template-work/01-the-templates.md" <<< "$out" \
  && grep -qxF -- "  removed: docs/backlog/the-templates-entry.md" <<< "$out" \
  && grep -qxF -- "  kept: docs/plan/own/01-the-projects.md" <<< "$out"; then pass
else fail "the close does not name each plan and backlog file it removed and kept: $out"; fi

# An adoption commits the copy of the template into a project with a plan of its own: the
# project's ticket is in an earlier commit, the template's arrives with the setup file.
d="$(copy close-adoption)"
edit "$d" README.md 's/^# NUC — .*/# Fixture/'
mkdir -p "$d/docs/plan/template-work" "$d/docs/plan/own"
printf '# Ticket: the template'"'"'s\n' > "$d/docs/plan/template-work/01-the-templates.md"
printf '# Ticket: the project'"'"'s\n' > "$d/docs/plan/own/01-the-projects.md"
git -C "$d" add docs/plan/own && git -C "$d" -c user.name=t -c user.email=t@t commit -qm project
commit_copy "$d" template
run_copy "$d" --close >/dev/null
if [[ ! -e "$d/docs/plan/template-work" && -f "$d/docs/plan/own/01-the-projects.md" ]]; then pass
else fail "the close in an adoption does not remove the template's ticket alone"; fi

# A copy no commit holds: nothing under docs/plan/ or docs/backlog/ tells the template's files from
# the project's, and once the close ran, no later commit holds the setup file. So the close
# refuses and removes nothing.
d="$(copy close-uncommitted)"
edit "$d" README.md 's/^# NUC — .*/# Fixture/'
mkdir -p "$d/docs/plan/template-work"
printf '# Ticket: the template'"'"'s\n' > "$d/docs/plan/template-work/01-the-templates.md"
out="$(run_copy "$d" --close)"
rc=$?
if ((rc == 2)) && [[ -f "$d/TEMPLATE-SETUP.md" && -f "$d/$SETUP" \
  && -f "$d/docs/plan/template-work/01-the-templates.md" ]]; then pass
else fail "the close on an uncommitted copy exits $rc or removes a file"; fi
want="setup: no commit holds the copy of the template — commit it first, so the close can"
want+=" tell the template's plan and backlog from the project's."
if [[ "$out" == "$want" ]]; then pass
else fail "the close on an uncommitted copy does not ask to commit it first: $out"; fi

# The setup file says so where it lists what the close removes: its opening paragraph. A setup
# file deleted by hand has nothing to say.
if [[ -f "$ROOT/TEMPLATE-SETUP.md" ]]; then
  opening="$(awk 'NR > 2 && /^$/ { exit } NR > 2' "$ROOT/TEMPLATE-SETUP.md")"
  if [[ "$opening" == *docs/plan/* && "$opening" == *docs/backlog/* ]]; then pass
  else fail "the opening paragraph of TEMPLATE-SETUP.md does not name the plan and backlog"
  fi
fi

# --- case 4: the setup file deleted, nothing else done ----------------------------------------

# Every file that carries a token of a placeholder of the scaffold is named by a finding of a
# '<area>/template-identity' rule, as a datum before its key: a placeholder added to a file the
# rules do not read is one no rule holds. TOKENS marks a placeholder, SCAFFOLD the files that may
# carry one. Both are the template's own, so a project's own TODO or owner is not read, and the
# case holds at every point of the setup: it asks only for the files still carrying a token.
TOKENS='<Project Name>|TODO: add a |^- \*\*<[A-Z][a-z]+>\*\*|@owner$|\*\*NUC\*\*|NUC DevContainer'
TOKENS+='|^## Why NUC$|^Describe what this project|^TODO — show'
SCAFFOLD='^(README|CONTRIBUTING|SECURITY|CODE_OF_CONDUCT|AGENTS)\.md$|^LICENSE$|^docs/[A-Z]+\.md$'
SCAFFOLD+='|^\.github/CODEOWNERS$|^\.devcontainer/devcontainer\.json$'

# scaffold_tokens <dir> — every file of the tree that still carries a token, one per line.
scaffold_tokens() {
  local f
  while IFS= read -r f; do
    [[ -f "$1/$f" ]] && grep -qE "$TOKENS" "$1/$f" && echo "$f"
  done < <(git -C "${1:?}" ls-files --cached --others --exclude-standard | grep -E "$SCAFFOLD")
}

# identity_names <output> <file> — whether a finding of a template-identity rule names the file.
identity_names() {
  local l
  while IFS= read -r l; do
    [[ "$l" =~ ^(.*)\[[a-z]+/template-identity:[a-z]+\]$ ]] \
      && table_datum "${BASH_REMATCH[1]}" "$2" && return 0
  done <<< "$1"
  return 1
}

if [[ -f "$ROOT/TEMPLATE-SETUP.md" ]]; then
  d="$(copy pending)"
  rm "$d/TEMPLATE-SETUP.md"
  git -C "$d" add -A
  out="$(nuc check --repo "$d" 2>&1)"
  while IFS= read -r f; do
    if identity_names "$out" "$f"; then pass
    else fail "$f carries a placeholder of the scaffold, and no template-identity rule names it"
    fi
  done < <(scaffold_tokens "$ROOT")
fi

# --- case 5: every step done, the gate green --------------------------------------------------

# role_adr <dir> <id> <role> — an accepted ADR of the copy that fills the role, with its row in the
# Binding table of the index, as step 4 asks for the harness and the toolchain.
role_adr() {
  local d="$1" adr="$2" role="$3"
  printf '# %s: The %s\n\n- **Status:** 🟢 accepted\n- **Role:** %s\n- **Applies to:** %s\n' \
    "$adr" "$role" "$role" "the $role" > "$d/docs/adr/$adr.md"
  printf '\n## Enforcement\n\n**Not mechanically decidable:** the fixture.\n' \
    >> "$d/docs/adr/$adr.md"
  awk -v row="| [$adr]($adr.md) | The $role | the $role | 🟢 accepted |" '
    /^### Binding/ { binding = 1 }
    binding && !done && $0 == "None yet." {
      print "| ADR | Title | Applies to | Status |"; print "|-----|-------|------------|--------|"
      print row; done = 1; next }
    { print }
    binding && /^\|-----/ && !done { print row; done = 1 }' "$d/docs/adr/README.md" \
    > "$d/adr.tmp" && cat "$d/adr.tmp" > "$d/docs/adr/README.md" && rm "$d/adr.tmp"
}

# role_filled <dir> <role> — whether an accepted ADR of the copy fills the role: the header fields
# above its first section, the Role trimmed, as the rule docs/template-identity reads them.
role_filled() {
  local f
  for f in "$1"/docs/adr/*.md; do
    awk -v r="$2" '/^## / { exit }
      /^- \*\*Role:\*\*/ { v = $0; sub(/^- \*\*Role:\*\*[[:space:]]*/, "", v)
                           sub(/[[:space:]]+$/, "", v); if (v == r) role = 1 }
      /^- \*\*Status:\*\*[[:space:]]*🟢/ { accepted = 1 }
      END { exit !(role && accepted) }' "$f" && return 0
  done
  return 1
}

# setup_steps <dir> — the steps of the setup, done in the copy as an agent does them from the
# steps' wording, and the setup closed by the copy's own scripts: the core's, then the host
# adapter's where the copy keeps it. An edit that finds nothing to change does nothing.
setup_steps() {
  local d="$1" doc role field
  # Step 1: the project's identity. The title goes first, since the close refuses before it, and
  # the copy is committed, as 'Use this template' does.
  edit "$d" README.md 's/^# NUC — .*/# Fixture/'
  # This project's own backlog stands outside the 'template' commit, as an entry the project
  # wrote after 'Use this template', so that the close keeps it and the links to it hold.
  [[ -d "$d/docs/backlog" ]] && mv "$d/docs/backlog" "$d/backlog.own"
  commit_copy "$d" template
  [[ -d "$d/backlog.own" ]] && mv "$d/backlog.own" "$d/docs/backlog"
  bash "$d/$SETUP" --close >/dev/null 2>&1 \
    || fail "the steps: the close of the setup exits $?"
  [[ ! -f "$d/.github/scripts/setup.sh" ]] \
    || bash "$d/.github/scripts/setup.sh" --close >/dev/null 2>&1
  edit "$d" README.md 's/^\*\*NUC\*\* is named after.*/**Fixture** answers questions./'
  edit "$d" README.md '/^## Why NUC$/,/^## Overview$/{/^## Overview$/!d;}'
  edit "$d" README.md '/^\[!\[.*hivevm\/nuc/d'
  edit "$d" .devcontainer/devcontainer.json 's/"name": "NUC DevContainer"/"name": "Fixture"/'
  edit "$d" LICENSE 's/^\(Copyright .*\) Maintainer$/\1 Fixture Owner/'
  edit "$d" .github/CODEOWNERS 's|^# \(/docs/[^ ]*\) @owner$|\1 @fixture|'
  edit "$d" .github/CODEOWNERS '/^# TODO: add a code owner/,/^# would enforce nothing/d'
  edit "$d" SECURITY.md 's/<!-- TODO: add a security contact address -->/security@example.invalid/'
  edit "$d" CODE_OF_CONDUCT.md \
    's/<!-- TODO: add a contact address[^>]*-->/conduct@example.invalid/'
  # Step 3: the project idea, and the documents of docs/ named and without scaffold entries.
  for doc in SPECIFICATION ARCHITECTURE GLOSSARY CONVENTIONS; do
    edit "$d" "docs/$doc.md" '1s/<Project Name>/Fixture/'
  done
  edit "$d" docs/SPECIFICATION.md \
    's/\*\*\(G-[0-9]*\)\*\* — …$/**\1** — When asked, the system shall answer./'
  edit "$d" docs/SPECIFICATION.md 's/<Quality, e\.g\. [^>]*>/Simplicity/'
  edit "$d" docs/ARCHITECTURE.md '/^- \*\*<Part>\*\*/,/^$/d'
  # shellcheck disable=SC2016 # "$" is sed's last line, not a shell expansion
  edit "$d" docs/GLOSSARY.md '/^- \*\*<Term>\*\*/,$d'
  edit "$d" docs/CONVENTIONS.md '/^- \*\*<Convention>\*\*/d'
  # Step 4: an accepted ADR for each role, harness and toolchain. A role an accepted ADR of the
  # copy fills already, as a project's own once it has done the step, gets none.
  for role in harness toolchain; do
    role_filled "$d" "$role" || role_adr "$d" "OPS-fixture-$role" "$role"
  done
  # Step 5: the README's Overview and Usage, and "none" where there is nothing to run.
  edit "$d" README.md 's/^Describe what this project does.*/Fixture answers questions./'
  edit "$d" README.md 's/^TODO — show a minimal example.*/Run fixture ask./'
  for field in Build Test Lint Run; do
    edit "$d" README.md "s/^- \*\*$field:\*\* TODO.*/- **$field:** none/"
  done
  # Step 7: the project's first part at the top level, named in the Project Layout once.
  mkdir -p "$d/src" && printf '#!/usr/bin/env bash\necho fixture\n' > "$d/src/fixture.sh"
  grep -q '^src/ ' "$d/CONTRIBUTING.md" || awk -v row="src/                  # the fixture's code" '{ print }
       /^README\.md / && !done { print row; done = 1 }' \
    "$d/CONTRIBUTING.md" > "$d/CONTRIBUTING.md.tmp" \
    && cat "$d/CONTRIBUTING.md.tmp" > "$d/CONTRIBUTING.md" && rm "$d/CONTRIBUTING.md.tmp"
  git -C "$d" add -A
}

# gate_copy <dir> — nuc gate in the copy, as it runs from a project's root; prints its output.
# The copy's [[check]] tables go first, from the comment block above the first table to the end
# of nuc.toml: the gate that runs this self-test holds them on the real tree, and a copy whose
# setup still runs this self-test would gate itself again. The rules and sensors of the list all
# run.
gate_copy() {
  fixture "$1"
  awk '{ line[NR] = $0 }
       END {
         for (n = 1; n <= NR && line[n] != "[[check]]"; n++) {}
         while (n > 1 && line[n - 1] ~ /^#/) n--
         if (n > 1 && line[n - 1] == "") n--
         for (i = 1; i < n; i++) print line[i]
       }' "$1/nuc.toml" > "$1/nuc.toml.tmp" && cat "$1/nuc.toml.tmp" > "$1/nuc.toml" \
    && rm "$1/nuc.toml.tmp"
  # This project's workflows under not_gates run self-tests by a step 'run: bash scripts/….sh'
  # that only its [[check]] tables declare, so those steps run nothing in the copy.
  local w
  for w in $(sed -n 's/^not_gates = \[\(.*\)\]$/\1/p' "$1/nuc.toml" | tr -d '",'); do
    [[ -f "$1/$w" ]] || continue
    sed 's/^\( *\)run: bash scripts\/[^ ]*\.sh$/\1run: "true"/' "$1/$w" > "$1/$w.tmp" \
      && cat "$1/$w.tmp" > "$1/$w" && rm "$1/$w.tmp"
  done
  git -C "$1" add -A
  (cd "$1" && nuc gate --verbose 2>&1)
}

# expect_gate <name> <dir> — nuc gate passes in the copy once the setup is closed; else its output
# is shown.
expect_gate() {
  local out rc
  if [[ -f "$2/TEMPLATE-SETUP.md" ]]; then
    fail "$1: the setup is not closed, so nuc gate does not run"
    return
  fi
  out="$(gate_copy "$2")"
  rc=$?
  if ((rc == 0)); then pass; return; fi
  fail "$1: nuc gate exits $rc"
  grep -E -e '\]$' -e 'FAIL' -e '^  - ' <<< "$out" | sed 's/^/    /' >&2
}

if [[ -f "$ROOT/TEMPLATE-SETUP.md" ]]; then
  d="$(copy complete)"
  setup_steps "$d"
  left="$(scaffold_tokens "$d")"
  if [[ -z "$left" ]]; then pass
  else fail "placeholders no step of the setup replaces, in: $(tr '\n' ' ' <<< "$left")"; fi
  expect_gate "every step done" "$d"
fi

# Partway through the setup: a copy whose own accepted ADR fills the harness role already gets no
# second one, since a second fails as several.
if [[ -f "$ROOT/TEMPLATE-SETUP.md" ]]; then
  d="$(copy partway)"
  role=harness
  role_filled "$d" "$role" || role_adr "$d" "OPS-own-$role" "$role"
  setup_steps "$d"
  if [[ ! -e "$d/docs/adr/OPS-fixture-$role.md" ]]; then pass
  else fail "partway: the steps add a second harness ADR beside the copy's own"; fi
  expect_gate "partway, with a harness ADR of the copy's own" "$d"
fi

# The same on the path of 'A small project' without a Dev Container: .devcontainer/ deleted and
# the rest of what the container brings removed as the path lists it, nothing superseded. The
# rules devcontainer/ stay on and pass. It runs while the path is open, before a project has
# begun it: a project that walked it has no container left, and the case above covers it.
if [[ -f "$ROOT/TEMPLATE-SETUP.md" && -d "$ROOT/.devcontainer" ]]; then
  d="$(copy no-container)"
  setup_steps "$d"
  rm -r "$d/.devcontainer"
  edit "$d" .vscode/settings.json '/^  \/\/ Manage the \*host/,/^  }$/d'
  edit "$d" .gitignore '/^# Dev Container:/,/(NUC-container-hides-host-daemon §3)\.$/d'
  edit "$d" CONTRIBUTING.md '/^## Dev Container$/,/^## Coding Agents$/{/^## Coding Agents$/!d;}'
  edit "$d" CONTRIBUTING.md '/^\.devcontainer\/ /d'
  edit "$d" CONTRIBUTING.md '/^This Dev Container preinstalls/,/^$/d'
  edit "$d" SECURITY.md \
    '/^- \*\*The Dev Container has no access/,/^- \*\*Nothing leaves/{/^- \*\*Nothing leaves/!d;}'
  git -C "$d" add -A
  expect_gate "the path without a Dev Container" "$d"
fi

summary "Setup script self-test"
