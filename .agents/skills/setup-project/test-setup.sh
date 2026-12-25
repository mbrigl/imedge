#!/usr/bin/env bash
#
# Self-test of the setup script of the setup-project skill, .agents/skills/setup-project/setup.sh.
# Verifies: NUC-host-is-an-adapter NUC-checks-are-bash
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
#
# The script and this self-test go with the skill when the close runs. --open runs nuc, as the
# Dev Container and CI install it; without nuc this self-test fails. The host adapter's part of
# the setup has a self-test of its own.
#
# Inputs: .agents/skills/setup-project/ .agents/lib/ README.md CONTRIBUTING.md TEMPLATE-SETUP.md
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
# file, its old self-test, or this script any more.
d="$(copy close)"
edit "$d" README.md 's/^# NUC — .*/# Fixture/'
printf '\n> [!NOTE]\n> **Fixture keeps this note.**\n' >> "$d/README.md"
commit_copy "$d" template
if run_copy "$d" --close >/dev/null; then pass
else fail "the close after step 1 does not exit 0"; fi
for f in TEMPLATE-SETUP.md scripts/test-template-setup.sh .agents/skills/setup-project; do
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
for f in README.md CONTRIBUTING.md scripts/check-all.sh .github/workflows/checks.yml; do
  [[ -f "$d/$f" ]] && mentions+=("$d/$f")
done
left="$(grep -l -e 'TEMPLATE-SETUP\.md' -e 'test-template-setup\.sh' \
  -e 'setup-project/setup\.sh' \
  "${mentions[@]}")"
if [[ -z "$left" ]]; then pass; else fail "the close leaves a mention of the setup in: $left"; fi
if grep -q 'Fixture keeps this note' "$d/README.md"; then pass
else fail "the close removes a NOTE block of the project's own"; fi
if [[ ! -e "$d/scripts/check-all.sh" || -x "$d/scripts/check-all.sh" ]]; then pass
else fail "the close drops the executable bit of the check runner"; fi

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
if [[ ! -e "$d/scripts/test-template-setup.sh" && ! -e "$d/.agents/skills/setup-project" ]]
then pass
else fail "the close after the setup file was deleted by hand leaves the old self-test or the skill"
fi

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

summary "Setup script self-test"
