#!/usr/bin/env bash
#
# Sensor: the public functions that only tests name (docs/CONVENTIONS.md, A hook for tests stays
# out of the public API).
#
# It lists each 'pub fn' under crates/*/src/ that no cfg of the tests guards, and whose name the
# Rust files of crates/ name nowhere else than in the tests, or nowhere at all. A name in a test
# is one
#
#   - in a file under crates/*/tests/,
#   - in a file src/testing.rs of a crate, or
#   - in an item that a cfg of the tests guards: '#[cfg(...)]' or '#![cfg(...)]' whose expression
#     names the predicate 'test' or 'feature = "testing"' and no 'not(', such as cfg(test),
#     cfg(any(test, feature = "testing")), or cfg(all(test, feature = "php-hub")); a feature
#     such as "test-utils" is no cfg of the tests.
#
# The definition itself does not count. A name in another crate's src/, in its own crate's src/
# outside such an item, or under benches/, examples/, or build.rs is a use, and the function is
# not listed. A function under such a cfg, or in a file src/testing.rs, is not listed either: it is
# where the convention puts a hook. 'pub(crate) fn' and the like are no public API and are not
# read.
#
# It cannot decide whether a function is a hook: a public function may serve a crate outside the
# workspace, a trait, or a macro, and it reads names, not paths, so a name that a production path
# uses for another item hides a hook. The reviewer judges each listed function: a hook to move,
# or a false finding. It reports and never fails (NUC-checks-run-by-nuc §4).
#
# The files are read as text, line by line, not parsed: comments and the contents of string and
# character literals are blanked, also across lines, and the braces left count the depth of an
# item. A cfg's item ends where its braces close. Before any brace opens, it ends at a ';' that
# ends a line outside its parentheses and brackets, or at a ',' that ends its first line, as a
# field or a match arm does; a where clause or parameters over several lines do not end it. A
# cfg(any(test, feature = "other")) is read as a guard too. A module file that a guarded
# 'mod x;' declares is read as unguarded, but for src/testing.rs. It reads the files git tracks,
# as they stand in the working tree.
#
# Each finding ends in its key:
#
#     <file>:<line>: pub fn <name> ... [hooks/public:tests]     only tests name it
#     <file>:<line>: pub fn <name> ... [hooks/public:unnamed]   nothing names it, tests neither
#     ... [hooks/sensor:counted]                                 the count, on its first line
#
# Pure bash + git + awk. Usage:
#     scripts/sensor-test-hooks.sh [--root <dir>]
# The root defaults to this repository; scripts/test-sensor-test-hooks.sh passes fixtures. Exit
# code 0 always, except 2 on an argument it does not read, a root that is no directory, or one
# where git lists no files.

set -uo pipefail

# shellcheck source-path=SCRIPTDIR source=lib/bash.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/bash.sh"
# shellcheck source-path=SCRIPTDIR source=lib/root.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/root.sh"
NAME="Test hooks sensor"
usage="scripts/sensor-test-hooks.sh [--root <dir>]"
enter_root "${BASH_SOURCE[0]}" "$usage" "$@"
set -- "${ARGS[@]}"
rest_args "${BASH_SOURCE[0]}" "$usage" 0 "$@"

if ! listing="$(git -C "$ROOT" ls-files -z --cached -- 'crates/*.rs' | tr '\0' '\n')"; then
  echo "$NAME: git cannot list the files of $ROOT." >&2
  exit 2
fi
files=()
while IFS= read -r rel; do
  [[ -n "$rel" && -f "$ROOT/$rel" ]] && files+=("$rel")
done <<< "$listing"
if ((${#files[@]} == 0)); then
  echo "$NAME: no Rust file under crates/ — nothing to read. [hooks/sensor:counted]"
  exit 0
fi

cd "$ROOT" && LC_ALL=C awk '
  # code(line) — the line with comments and the contents of literals blanked; the state of a
  # block comment, a string, or a raw string carries over to the next line.
  function code(s,    out, i, n, c, d, j, k) {
    if (!state && s !~ /["\047\/]/) return s
    out = ""; n = length(s); i = 1
    while (i <= n) {
      c = substr(s, i, 1)
      if (state == "block") {
        if (substr(s, i, 2) == "*/") { state = ""; i += 2; out = out "  " } else { i++; out = out " " }
        continue
      }
      if (state == "str") {
        if (c == "\\") { i += 2; out = out "  "; continue }
        if (c == "\"") { state = ""; out = out c } else out = out " "
        i++; continue
      }
      if (state == "raw") {
        if (substr(s, i, length(rawend)) == rawend) { state = ""; out = out rawend; i += length(rawend) }
        else { out = out " "; i++ }
        continue
      }
      d = substr(s, i, 2)
      if (d == "//") break
      if (d == "/*") { state = "block"; i += 2; out = out "  "; continue }
      if (c == "\"") { state = "str"; out = out c; i++; continue }
      if (c == "r" && substr(s, i) ~ /^r#*"/ && (i == 1 || substr(s, i - 1, 1) !~ /[A-Za-z0-9_]/)) {
        match(substr(s, i), /^r#*"/)
        rawend = "\"" substr(s, i + 1, RLENGTH - 2)
        out = out substr(s, i, RLENGTH); i += RLENGTH; state = "raw"; continue
      }
      if (c == "\047") {
        if (substr(s, i) ~ /^\047\\[^\047]*\047/) {
          match(substr(s, i), /^\047\\[^\047]*\047/); k = RLENGTH
        } else if (substr(s, i + 2, 1) == "\047") k = 3
        else k = 0
        if (k) { out = out "\047"; for (j = 2; j < k; j++) out = out " "; out = out "\047"; i += k; continue }
      }
      out = out c; i++
    }
    return out
  }
  function guard(attr) {
    return attr ~ /^#!?\[cfg\(/ && attr !~ /not\(/ \
      && (attr ~ /[(,][ \t]*test[ \t]*[),]/ || attr ~ /feature *= *"testing"/)
  }
  FNR == 1 {
    state = ""; depth = 0; active = 0; pending = 0; fileguard = 0
    tests = (FILENAME ~ /^crates\/[^\/]+\/tests\// || FILENAME ~ /^crates\/[^\/]+\/src\/(.*\/)?testing\.rs$/)
    defs = (FILENAME ~ /^crates\/[^\/]+\/src\// && FILENAME !~ /\/testing\.rs$/)
  }
  {
    blank = !state
    line = code($0)
    # The attributes that open the line, read on the line as it stands, since a cfg names its
    # feature in a string: a cfg of the tests marks the item after them, or the file.
    text = $0
    match(text, /^[ \t]*/)
    text = substr(text, RLENGTH + 1); rest = substr(line, RLENGTH + 1)
    while (blank && text ~ /^#!?\[[^]]*\]/) {
      match(text, /^#!?\[[^]]*\]/)
      if (guard(substr(text, 1, RLENGTH))) {
        if (substr(text, 1, 2) == "#!") fileguard = 1
        else pending = 1
      }
      text = substr(text, RLENGTH + 1); rest = substr(rest, RLENGTH + 1)
      match(text, /^[ \t]*/)
      text = substr(text, RLENGTH + 1); rest = substr(rest, RLENGTH + 1)
    }
    if (rest ~ /^#\[/) rest = ""
    if (rest != "" && pending) {
      if (!active) { active = 1; start = depth; opened = 0; first = FNR; parens = 0 }
      pending = 0
    }
    guarded = active || fileguard || tests
    name = ""
    if (defs && !active && !fileguard && \
        match(rest, /^pub[ \t]+((const|async|unsafe|default|extern([ \t]+"[^"]*")?)[ \t]+)*fn[ \t]+[A-Za-z_][A-Za-z0-9_]*/)) {
      name = substr(rest, 1, RLENGTH); sub(/.*[ \t]/, "", name)
      def[++ndef] = FILENAME ":" FNR ": pub fn " name
      defname[ndef] = name
    }
    n = split(line, words, /[^A-Za-z0-9_]+/)
    for (i = 1; i <= n; i++) {
      if (words[i] == "") continue
      if (words[i] == name) { name = ""; continue }
      named[words[i]] = 1
      if (!guarded) used[words[i]] = 1
    }
    n = length(line)
    for (i = 1; i <= n; i++) {
      c = substr(line, i, 1)
      if (c == "{") { depth++; if (active && depth > start) opened = 1 }
      else if (c == "}") depth--
      else if (c == "(" || c == "[") parens++
      else if (c == ")" || c == "]") parens--
    }
    if (active) {
      if ((opened && depth <= start) || depth < start) active = 0
      else if (!opened && parens <= 0 && rest ~ /;[ \t]*$/) active = 0
      else if (!opened && FNR == first && rest ~ /,[ \t]*$/) active = 0
    }
  }
  END {
    listed = 0; unnamed = 0
    for (i = 1; i <= ndef; i++)
      if (!(defname[i] in used)) { listed++; if (!(defname[i] in named)) unnamed++ }
    printf "Test hooks sensor: %d of %d public functions under crates/*/src/ are named by no production path, %d of them by nothing at all. [hooks/sensor:counted]\n", listed, ndef, unnamed
    for (i = 1; i <= ndef; i++) {
      if (defname[i] in used) continue
      if (defname[i] in named)
        print def[i] " is named only by tests — a hook to put behind the feature testing, or a false finding (scripts/sensor-test-hooks.sh) [hooks/public:tests]"
      else
        print def[i] " is named by nothing but its definition, tests neither — dead code, or a false finding (scripts/sensor-test-hooks.sh) [hooks/public:unnamed]"
    }
  }
' "${files[@]}"
