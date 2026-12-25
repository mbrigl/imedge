#!/usr/bin/env bash
#
# Self-test of the GitHub adapter's part of the template setup, .github/scripts/setup.sh.
# Verifies: NUC-host-is-an-adapter NUC-template-learns-from-projects NUC-checks-are-bash
#
# Each case copies this repository's files, or a small scaffold with the script, into a throwaway
# git repository and runs the copy's own script there.
#
#   1. The argument: none, two, or another than --open and --close exits 2 and changes nothing.
#   2. --open: step 6 is open on a scaffold, and on the template's workflow, and closes by a step
#      of the one job that sets a toolchain up and by commands that are all "none", also where
#      what it reads is longer than a pipe holds. A job of the project's own beside the one job
#      sets nothing up (NUC-host-is-an-adapter §4). The gate step is nuc's, or the check runner's
#      of releases before it. Once the setup file is gone it lists nothing.
#   3. --close refuses on a copy that carries the template's title and removes nothing. After
#      step 1 it removes the issue template for findings about the template
#      (NUC-template-learns-from-projects §6), this script, and its self-test, and keeps the rest
#      of .github/, also when it runs after the core's close, which removed the setup file.
#   4. The fields of the issue template for findings about the template are the fields of the
#      code block of .agents/skills/design-revision/template-findings.md, which the skill's section
#      on cost names (NUC-template-learns-from-projects).
#   5. TEMPLATE-SETUP.md names each path the adapter tracks, .github/scripts/ included, so its
#      section on another host lists everything that goes (NUC-host-is-an-adapter §6).
#
# Inputs: .github/ .agents/lib/ .agents/skills/design-revision/ README.md TEMPLATE-SETUP.md
#
# Usage:
#     .github/scripts/test-setup.sh
# Exit code 0 when every case passes, 1 otherwise.

set -uo pipefail

# shellcheck source-path=SCRIPTDIR source=../../.agents/lib/selftest.sh
source "$(dirname "${BASH_SOURCE[0]}")/../../.agents/lib/selftest.sh"
SETUP=.github/scripts/setup.sh
CORE=.agents/skills/setup-project/setup.sh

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

# mini <name> — a scaffold of the files step 6 reads, with the setup file, the script, and its
# library, in a fresh git repository, printed as its path. A case writes the files it reads.
mini() {
  local dir="$work/$1"
  mkdir -p "$dir/.github/workflows" "$dir/.github/scripts" "$dir/.agents"
  cp -R "$ROOT/.agents/lib" "$dir/.agents/"
  cp "$ROOT/$SETUP" "$dir/$SETUP"
  printf '# Template setup\n' > "$dir/TEMPLATE-SETUP.md"
  git -C "${dir:?}" init -q -b setup
  echo "$dir"
}

# edit <dir> <file> <sed script> — apply one edit to the copy, where the file exists. The file is
# written in place, so it keeps its mode.
edit() {
  [[ -f "$1/$2" ]] || return 0
  sed "$3" "$1/$2" > "$1/$2.tmp" && cat "$1/$2.tmp" > "$1/$2" && rm "$1/$2.tmp"
}

# commit_copy <dir> <message> — commit everything in the copy, as 'Use this template' does.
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

# --- case 1: the argument ---------------------------------------------------------------------

d="$(copy arguments)"
edit "$d" README.md 's/^# NUC — .*/# Fixture/'
for args in "" "--open --close" "--close --close" --root --unknown; do
  # shellcheck disable=SC2086 # each word is one argument
  out="$(run_copy "$d" $args)"
  rc=$?
  if ((rc == 2)) && [[ -f "$d/.github/ISSUE_TEMPLATE/template-finding.md" && -f "$d/$SETUP" \
    && "$out" == *"usage: $SETUP --open|--close"* ]]; then pass
  else fail "the arguments '$args' exit $rc or remove a file: $out"; fi
done

# --- case 2: --open, step 6 -------------------------------------------------------------------

STEP6="step 6: the job of .github/workflows/checks.yml sets no toolchain up"
for gate in 'nuc gate --verbose' 'bash scripts/check-all.sh --verbose'; do
  d="$(mini "scaffold-${gate%% *}")"
  printf -- '- **%s:** TODO: the command the toolchain ADR chose.\n' Build Test Lint Run \
    > "$d/README.md"
  job='jobs:\n  checks:\n    runs-on: ubuntu-latest\n    steps:\n'
  job+='      - uses: actions/checkout@v7\n        with:\n          fetch-depth: 0\n'
  job+='      - name: Install nuc\n        uses: hivevm/nuc-tools@v0\n'
  job+="      - name: Run the checks, the sensors, and the self-tests\n        run: $gate\n"
  # shellcheck disable=SC2059 # the job is the format, its escapes the line breaks
  printf "$job" > "$d/.github/workflows/checks.yml"
  if [[ "$(run_copy "$d" --open)" == *"$STEP6"* ]]; then pass
  else fail "--open on the scaffold ($gate) does not list: $STEP6"; fi
  printf '  build:\n    runs-on: ubuntu-latest\n    steps:\n' >> "$d/.github/workflows/checks.yml"
  printf '      - uses: actions/setup-something@v1\n      - run: make\n' \
    >> "$d/.github/workflows/checks.yml"
  if [[ "$(run_copy "$d" --open)" == *"$STEP6"* ]]; then pass
  else fail "--open takes a job of the project's own for step 6 ($gate)"; fi
  awk '/^      - name: Run the checks, the sensors, and the self-tests$/ {
         print "      - uses: actions/setup-something@v1" } { print }' \
    "$d/.github/workflows/checks.yml" > "$d/checks.tmp" \
    && mv "$d/checks.tmp" "$d/.github/workflows/checks.yml"
  if [[ "$(run_copy "$d" --open)" != *"$STEP6"* ]]; then pass
  else fail "--open lists step 6 beside a toolchain set up in the one job ($gate)"; fi
done
d="$(copy step-6)"
# This project's workflow sets its toolchain up, so the copy gets the scaffold's one job.
printf '%s\n' 'jobs:' '  checks:' '    runs-on: ubuntu-latest' '    steps:' \
  '      - uses: actions/checkout@v7' '      - name: Install nuc' \
  '        uses: hivevm/nuc-tools@v0' \
  '      - name: Run the checks, the sensors, and the self-tests' \
  '        run: nuc gate --verbose' > "$d/.github/workflows/checks.yml"
if [[ "$(run_copy "$d" --open)" == *"$STEP6"* ]]; then pass
else fail "--open does not list step 6 on the template's workflow"; fi
# This project's README names its commands, not TODO, so every value of the four fields goes.
for field in Build Test Lint Run; do
  edit "$d" README.md "s/^- \*\*$field:\*\* .*/- **$field:** none/"
done
if [[ "$(run_copy "$d" --open)" != *"$STEP6"* ]]; then pass
else fail "--open lists step 6 where the README runs nothing"; fi
# Where what the listing reads is longer than a pipe holds and the entry that closes the step
# comes first: a grep that exits at that entry before the rest is written cuts the writer off,
# and the step reads as open.
d="$(mini step-6-long)"
pad="$(printf '%*s' 200000 '' | tr ' ' z)"
printf '%s\n' '- **Build:** make' > "$d/README.md"
printf 'jobs:\n  checks:\n    steps:\n      - run: make deps\n      - name: z%s\n' "$pad" \
  > "$d/.github/workflows/checks.yml"
printf '        run: nuc gate --verbose\n' >> "$d/.github/workflows/checks.yml"
if [[ "$(run_copy "$d" --open)" != *"$STEP6"* ]]; then pass
else fail "--open lists step 6 beside a toolchain set up in the one job, before a long step"; fi
# Once the setup file is gone there is nothing to list.
d="$(mini step-6-done)"
printf -- '- **Build:** TODO\n' > "$d/README.md"
printf 'jobs:\n  checks:\n    steps:\n      - run: nuc gate --verbose\n' \
  > "$d/.github/workflows/checks.yml"
rm "$d/TEMPLATE-SETUP.md"
out="$(run_copy "$d" --open)"
rc=$?
if ((rc == 0)) && [[ -z "$out" ]]; then pass
else fail "--open without the setup file exits $rc or lists: $out"; fi

# --- case 3: --close --------------------------------------------------------------------------

# On the template's tree it refuses and removes nothing. A derived project has replaced the title
# at step 1, so its copy is given the title back; this project's README still carries the
# template's badges, so the copy is read by its title.
d="$(copy close-refused)"
grep -q '^# NUC — an Agentic' "$d/README.md" \
  || edit "$d" README.md '1i\
# NUC — an Agentic, Specification-Oriented Starter Template'
run_copy "$d" --close >/dev/null
rc=$?
if ((rc == 2)) && [[ -f "$d/.github/ISSUE_TEMPLATE/template-finding.md" && -f "$d/$SETUP" ]]
then pass
else fail "the close on the template's own tree exits $rc or removes a file"; fi

# After step 1, alone and after the core's close, which removed the setup file: the issue
# template, this script, and its self-test go; the rest of .github/ stays.
for order in alone after-core; do
  d="$(copy "close-$order")"
  edit "$d" README.md 's/^# NUC — .*/# Fixture/'
  commit_copy "$d" template
  (cd "$d" && find .github -type f | sort) \
    | grep -vxF -e .github/ISSUE_TEMPLATE/template-finding.md -e "$SETUP" \
      -e .github/scripts/test-setup.sh > "$work/kept-$order"
  if [[ "$order" == after-core && -f "$d/$CORE" ]]; then
    bash "$d/$CORE" --close >/dev/null 2>&1
    if [[ ! -e "$d/TEMPLATE-SETUP.md" ]]; then pass
    else fail "the core's close leaves the setup file before the adapter's close"; fi
  fi
  if run_copy "$d" --close >/dev/null; then pass
  else fail "the close after step 1 ($order) does not exit 0"; fi
  for f in .github/ISSUE_TEMPLATE/template-finding.md "$SETUP" .github/scripts/test-setup.sh; do
    if [[ ! -e "$d/$f" ]]; then pass; else fail "the close ($order) leaves $f"; fi
  done
  if [[ "$(cd "$d" && find .github -type f | sort)" == "$(cat "$work/kept-$order")" ]]; then pass
  else fail "the close ($order) removes another file of .github/"; fi
done

# --- case 4: the form of a finding stands in the skill too -------------------------------------

# Each field is a '## ' heading of the issue template. The first code block of the skill's
# reference file template-findings.md, which its section on cost names, carries the same headings,
# no more and no fewer. The issue template is the adapter's: a project on another host has
# removed it, and the skill alone carries the form (NUC-host-is-an-adapter §6).
skill="$ROOT/.agents/skills/design-revision/SKILL.md"
findings="$ROOT/.agents/skills/design-revision/template-findings.md"
if grep -qE '^## [0-9]+\. What the work cost and what slowed it$' "$skill"; then pass
else fail "the design-revision skill has no section on what the work cost and what slowed it"; fi
if awk '/^## [0-9]+\. What the work cost and what slowed it$/ { s = 1; next }
         s && /^## [0-9]+\. / { exit }
         s && /\(template-findings\.md\)/ { f = 1 } END { exit !f }' "$skill"; then pass
else fail "the design-revision skill's section on cost does not name template-findings.md"; fi
form="$ROOT/.github/ISSUE_TEMPLATE/template-finding.md"
if [[ -f "$form" ]] && grep -q '^## ' "$form"; then pass
else
  fail "the issue template .github/ISSUE_TEMPLATE/template-finding.md is missing or has no field"
fi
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

# --- case 5: the setup file names every path of the adapter -----------------------------------

# A project on another host deletes the adapter by the setup file's word (NUC-host-is-an-adapter
# §6), so the file names each path the adapter tracks, whole and in backticks: a file added to the
# adapter fails here until the setup file says what it is. The paths are those of .github/, new
# ones git does not ignore included, and of scripts/host/github/ where a tree still has
# it. Once the core's close has removed the setup file there is nothing to name.
if [[ -f "$ROOT/TEMPLATE-SETUP.md" ]]; then
  while IFS= read -r -d '' f; do
    if grep -qF -- "\`$f\`" "$ROOT/TEMPLATE-SETUP.md"; then pass
    else fail "TEMPLATE-SETUP.md does not name the adapter's path $f"; fi
  done < <(git -C "$ROOT" ls-files -z --cached --others --exclude-standard -- .github \
    scripts/host/github)
fi
summary "GitHub adapter's setup self-test"
