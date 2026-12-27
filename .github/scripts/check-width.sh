#!/usr/bin/env bash
#
# Check that the comments of Python and proto and the lines of the workflows end by column 100,
# where nuc's rule comments/width does not read them.
#
# The rule stands here, as this check and nuc's rule comments/width decide it
# (NUC-documents-are-fixed §6): comments and workflows end by column 100, so that a diff shows the
# sentence that changed (the maintainer, 2026-12-07). nuc's rule comments/width holds the comments
# of Rust, shell, TOML, YAML, and the other kinds it names; rustfmt holds the code of Rust to its
# width, and the rule docs/prose-width of nuc holds Markdown prose. This check holds what none of
# them reads. Each finding names the file and the line and ends in its key:
#
#   width/python    a line of a .py file whose first character but blanks is '#', outside a
#                   triple-quoted string, and a line of a docstring: a triple-quoted string that
#                   stands first on its line at the start of the module, after its comments, or
#                   after a line that ends in ':', as a 'def' or a 'class' does
#   width/workflow  a line of a workflow, .github/workflows/*.yml or *.yaml, whose first character
#                   but blanks is no '#': its comments are the rule's
#   width/proto     a line of a .proto file whose first characters but blanks are '//'
#
# The check reads no other kind of file, and of these no other line: the fields of proto, and YAML
# outside the workflows, whose comments the rule reads. The table leaves out the paths that are not
# the project's own.
#
# A line passes up to 100 columns, counted in characters, not bytes, so an em dash is one. A longer
# line passes only where it cannot break: after its indent and its comment marker, or a list dash
# and a key of YAML, it holds no space or tab outside the links of Markdown, which count as one
# word, as docs/prose-width reads them. Such a line is a URL alone, or a string a test compares
# that has no space.
#
# A comment after code on the same line is not read: it is the code's line, which the review holds.
# A block comment '/* */' of proto is not read. The Python scanner follows triple quotes alone: a
# triple quote inside another string, as in X = '"""', leaves it in a string, and it misses the
# comments after it. The check reads the whole tree, not the lines a change adds, so that no line
# past column 100 stays to be copied.
# It reads the files git tracks and the new ones it does not ignore, so that a file is read before
# it is added. The table .github/scripts/fixtures/check-width.txt names the paths it
# leaves out, as they are not the project's own, each with its reason; a line of the table that is
# no exclusion and no case fails [width/table:form], and a missing table [width/table:absent].
#
# Pure bash + coreutils/git/awk. Usage:
#     .github/scripts/check-width.sh [--root <dir>]
# The root defaults to this repository. Exit code 0 when the check passes, 1 otherwise, and 2 on
# an argument it does not read or a root that is no directory.

set -uo pipefail

# shellcheck source-path=SCRIPTDIR source=../../scripts/lib/bash.sh
source "$(dirname "${BASH_SOURCE[0]}")/../../scripts/lib/bash.sh"
# shellcheck source-path=SCRIPTDIR source=../../scripts/lib/check.sh
source "$(dirname "${BASH_SOURCE[0]}")/../../scripts/lib/check.sh"
# shellcheck source-path=SCRIPTDIR source=../../scripts/lib/root.sh
source "$(dirname "${BASH_SOURCE[0]}")/../../scripts/lib/root.sh"
usage=".github/scripts/check-width.sh [--root <dir>]"
enter_root "${BASH_SOURCE[0]}" "$usage" "$@"
set -- "${ARGS[@]}"
rest_args "${BASH_SOURCE[0]}" "$usage" 0 "$@"

TABLE=".github/scripts/fixtures/check-width.txt"

if [[ ! -f "$ROOT/$TABLE" ]]; then
  echo "Width check FAILED:" >&2
  echo "  - $TABLE: not found — nothing says which paths are not the project's own [width/table:absent]" >&2
  exit 1
fi

# The table: each exclusion, as a pathspec git leaves out.
excludes=()
n=0
while IFS= read -r line; do
  n=$((n + 1))
  [[ -n "$line" && "$line" != '#'* ]] || continue
  IFS=$'\x1f' read -r -a f <<< "${line// | /$'\x1f'}"
  case "${f[0]}:${#f[@]}" in
    exclude:3)
      if [[ -n "${f[1]}" && -n "${f[2]}" ]]; then excludes+=(":(exclude,glob)${f[1]}"); continue; fi
      add_error "$TABLE:$n: '$line' names no path and its reason [width/table:form]" ;;
    pass:*|fail:*) ;;
    *) add_error "$TABLE:$n: '$line' is no line 'exclude' of the table, nor a case [width/table:form]" ;;
  esac
done < "$ROOT/$TABLE"

files=()
if ! listing="$(git -C "$ROOT" ls-files -z --cached --others --exclude-standard -- \
    '*.py' '*.proto' \
    ':(glob).github/workflows/*.yml' ':(glob).github/workflows/*.yaml' \
    "${excludes[@]}" | tr '\0' '\n')"; then
  add_error "$ROOT: git cannot list the files — the check reads none [width/files:git]"
fi
while IFS= read -r rel; do
  [[ -n "$rel" && -f "$ROOT/$rel" ]] && files+=("$rel")
done <<< "${listing:-}"

# The lines the rule reads and that are longer than 100 bytes, as '<file>^_<line>^_<key>^_<text>',
# the fields separated by the unit separator (\x1f): a tab would be whitespace to read, which
# strips it from the ends of the text, the tab of an indent included. A line of at most 100 bytes
# has at most 100 characters. awk reads bytes, the same on every awk.
read_lines() {
  LC_ALL=C awk '
    FNR == 1 {
      kind = FILENAME ~ /\.py$/ ? "python" : FILENAME ~ /\.proto$/ ? "proto" : "workflow"
      open = ""; doc = 0; code = 0; colon = 0
    }
    function emit() { if (length($0) > 100) printf "%s\037%d\037%s\037%s\n", FILENAME, FNR, kind, $0 }
    # scan(text) — the triple quotes of a line of Python code: sets open to the delimiter of a
    # string the line leaves open, or to "" where it closes each it opens.
    function scan(text,   d, a, b, j) {
      open = ""
      while (1) {
        a = index(text, "\"\"\""); b = index(text, "'\'''\'''\''")
        if (a == 0 && b == 0) return
        if (a == 0 || (b && b < a)) { d = "'\'''\'''\''"; a = b } else d = "\"\"\""
        text = substr(text, a + 3)
        j = index(text, d)
        if (j == 0) { open = d; return }
        text = substr(text, j + 3)
      }
    }
    kind == "workflow" { if ($0 !~ /^[ \t]*#/) emit(); next }
    kind == "proto" { if ($0 ~ /^[ \t]*\/\//) emit(); next }
    # Python: the lines of a string left open, a docstring'\''s read and any other'\''s not.
    open != "" {
      if (doc) emit()
      j = index($0, open)
      if (j) { scan(substr($0, j + 3)); doc = 0; code = 1; colon = $0 ~ /:[ \t]*$/ && open == "" }
      next
    }
    /^[ \t]*#/ { emit(); next }
    /^[ \t]*$/ { next }
    {
      t = $0; sub(/^[ \t]+/, "", t)
      if ((!code || colon) && match(t, /^[rRuU]?("""|'\'''\'''\'')/)) {
        emit()
        scan(t)
        doc = open != ""
      } else {
        scan($0)
        doc = 0
      }
      code = 1
      colon = open == "" && $0 ~ /:[ \t]*$/
    }
  ' "$@"
}

# LINK_SPACE_RE and columns are those of the rule docs/prose-width of nuc, the port of the
# template's scripts/check-docs.sh: a change to how that rule reads a link or counts a column
# changes both.
# LINK_SPACE_RE — a space inside the text of a link of Markdown, which counts as one word.
LINK_SPACE_RE='(\[[^] ]*) ([^]]*\]\()'

# columns <text> — sets COLUMNS_OF to the characters of the text: its bytes less the UTF-8
# continuation bytes, as the rule docs/prose-width of nuc counts them.
columns() {
  local LC_ALL=C cont
  cont="${1//[!$'\x80'-$'\xbf']/}"
  COLUMNS_OF=$((${#1} - ${#cont}))
}

# body <key> <text> — sets BODY to what the line says after its indent and its marker: the comment
# marker and the blanks after it, or a list dash and a key of YAML. The quotes of a docstring hold
# no space, and stay.
body() {
  local b="$2"
  b="${b#"${b%%[! $'\t']*}"}"
  case "$1" in
    proto) [[ "$b" =~ ^//[[:blank:]]*(.*)$ ]] && b="${BASH_REMATCH[1]}" ;;
    python) [[ "$b" =~ ^#+[[:blank:]]*(.*)$ ]] && b="${BASH_REMATCH[1]}" ;;
    workflow)
      [[ "$b" =~ ^-[[:blank:]]+(.*)$ ]] && b="${BASH_REMATCH[1]}"
      [[ "$b" =~ ^[A-Za-z0-9_.-]+:[[:blank:]]+(.*)$ ]] && b="${BASH_REMATCH[1]}" ;;
  esac
  while [[ "$b" =~ $LINK_SPACE_RE ]]; do
    b="${b/"${BASH_REMATCH[0]}"/"${BASH_REMATCH[1]}_${BASH_REMATCH[2]}"}"
  done
  BODY="$b"
}

if ((${#files[@]})); then
  while IFS=$'\x1f' read -r rel ln key text; do
    columns "$text"
    ((COLUMNS_OF > 100)) || continue
    [[ "$ln" == 1 && "$text" == '#!'* ]] && continue
    body "$key" "$text"
    [[ "$BODY" == *[[:blank:]]* ]] || continue
    add_error "$rel:$ln: $COLUMNS_OF columns — wrap it at 100 (.github/scripts/check-width.sh); only a line that cannot break may pass [width/$key:wide]"
  done < <(cd "$ROOT" && read_lines "${files[@]}")
fi

if ((${#errors[@]})); then
  echo "Width check FAILED:" >&2
  printf '  - %s\n' "${errors[@]}" >&2
  exit 1
fi
echo "Width check passed: ${#files[@]} files of Python, proto, and workflows read, ${#excludes[@]} paths left out by $TABLE. [width/check:passed]"
exit 0
