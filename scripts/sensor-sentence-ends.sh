#!/usr/bin/env bash
#
# Sensor: the paragraphs and list items of Markdown that stop mid-sentence (ticket 06 of the
# revision of 2026-12-30). Ticket 03 of the spec async-snmp-from-its-release cut a bullet of the
# README short in an edit, and no check read it.
#
# It names each paragraph and each list item of a Markdown file git tracks whose last line ends no
# sentence. A line ends one where, its trailing blanks and a trailing '\' of a hard break dropped,
# it ends in '.', '?', '!', ':', or ';', or in one of them followed by closing marks only: ')',
# '*', '`', '"', or ']'. A paragraph or a list item runs over its lines to a blank line, to the
# start of the next list item, or to a line of a block below; its last line is the one read. A
# line that starts with a number other than 1 and '.' or ')' goes on with a paragraph open, and
# with a list item open where it stands deeper than the item's marker, as a wrapped year does.
#
# It skips, and but for a comment ends a paragraph or list item at,
#
#   - fenced code, by backticks or tildes, at any indent, to its closing fence;
#   - a table row, a line that starts with '|';
#   - a heading, a line that starts with '#', and the paragraph above a setext underline;
#   - an HTML comment, over lines too, which ends nothing, and a line that starts with an HTML
#     tag;
#   - a link definition, '[name]: <target>';
#   - a block quote, a line that starts with '>', where a hand-off or an issue quotes a draft;
#   - the front matter of a skill, from a '---' on the first line to the next.
#
# It does not name a paragraph or a list item that ends no sentence by design, the noise its first
# run counted on the tree:
#
#   - a field of an ADR's header, a list item that opens with '**<field>:**', above the file's
#     first heading of level 2;
#   - a paragraph or a list item wholly in bold, which heads a part of a section;
#   - a list item under a heading that names 'Sources', 'References', 'Prior art', or 'Quellen';
#   - a placeholder of a form, a last line that holds '<' a lowercase word '>', not an address, or
#     an ellipsis;
#   - a list item of a name and a commit hash alone, as a list of the analysed commits holds;
#   - a paragraph or a list item of nothing but links, addresses in '<>', code spans, and paths,
#     each with a caption that ends in ':' at most, separated by ',', '|', or a middle dot, as a
#     list of sources, an empty item of a form, or a line of navigation is.
#
# It cannot tell a sentence cut short from a line that ends none by design, such as a list of
# names or a caption: the reviewer judges each named line. It reports and never fails
# (NUC-checks-run-by-nuc §4). It reads the files '*.md' git tracks, as they stand in the working
# tree, line by line, not parsed.
#
# Each finding ends in its key:
#
#     <file>:<line>: ends no sentence: "<end of the line>" [prose/sentence-end:missing]
#     ... [prose/sensor:counted]                       the count, on its first line
#
# Pure bash + git + awk. Usage:
#     scripts/sensor-sentence-ends.sh [--root <dir>]
# The root defaults to this repository; scripts/test-sensor-sentence-ends.sh passes fixtures. Exit
# code 0 always, except 2 on an argument it does not read, a root that is no directory, or one
# where git lists no files.

set -uo pipefail

# shellcheck source-path=SCRIPTDIR source=lib/bash.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/bash.sh"
# shellcheck source-path=SCRIPTDIR source=lib/root.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/root.sh"
NAME="Sentence ends sensor"
usage="scripts/sensor-sentence-ends.sh [--root <dir>]"
enter_root "${BASH_SOURCE[0]}" "$usage" "$@"
set -- "${ARGS[@]}"
rest_args "${BASH_SOURCE[0]}" "$usage" 0 "$@"

if ! listing="$(git -C "$ROOT" ls-files -z --cached -- '*.md' | tr '\0' '\n')"; then
  echo "$NAME: git cannot list the files of $ROOT." >&2
  exit 2
fi
files=()
while IFS= read -r rel; do
  [[ -n "$rel" && -f "$ROOT/$rel" ]] && files+=("$rel")
done <<< "$listing"
if ((${#files[@]} == 0)); then
  echo "$NAME: 0 lines of 0 Markdown files end no sentence — nothing to read. [prose/sensor:counted]"
  exit 0
fi

cd "$ROOT" && LC_ALL=C awk '
  # skipped(s) — whether the block open, of the last line s, ends no sentence by design, by a
  # skip of the header.
  function skipped(s,    t, u) {
    if (item && header && first ~ /^[ \t]*[-*+][ \t]+\*\*[^*]+:\*\*/) return 1
    t = text; if (item) sub(/^[ \t]*([-*+]|[0-9]+[.)])([ \t]+\[[ xX]\])?([ \t]|$)/, "", t); gsub(/[ \t]+/, " ", t)
    sub(/^ /, "", t); sub(/ $/, "", t)
    if (t ~ /^\*\*[^*]+\*\*$/) return 1
    if (item && refs) return 1
    if (item && t ~ /^[A-Za-z0-9_.-]+ [0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f]+$/ \
        && t ~ / [0-9a-f]*[a-f][0-9a-f]*$/) return 1
    # A placeholder outside a code span: `<file>` in code is a command, not a form.
    u = s; gsub(/`[^`]*`/, "", u)
    if (index(u, "\342\200\246") || u ~ /<[a-z][^>:@]*>/) return 1
    gsub(/\[!\[[^]]*\]\([^)]*\)\]\([^)]*\)/, "", t)
    gsub(/\[[^]]*\]\([^)]*\)/, "", t)
    gsub(/<[a-z]+:[^>]*>|<[^ >]+@[^ >]+>|`[^`]*`|https?:\/\/[^ ]+/, "", t)
    gsub(/(^| )[A-Za-z0-9_.-]*\/[A-Za-z0-9_.\/-]*/, " ", t)
    gsub(/[^:,|\302\267]*:/, "", t)
    return t ~ /^([ ,|*]|\302\267)*$/
  }
  # close() — the paragraph or list item open ends; its last line is read.
  function close_block(    s) {
    if (open) {
      s = last
      sub(/[ \t]+$/, "", s); sub(/\\$/, "", s); sub(/[ \t]+$/, "", s)
      if (s !~ /[.?!:;][)*`"\]]*$/ && !skipped(s)) {
        # The end of the line, cut where no byte of a character in UTF-8 follows.
        tail = s
        if (length(tail) > 50) { tail = substr(tail, length(tail) - 46); sub(/^[\200-\277]+/, "", tail); tail = "..." tail }
        found[++nfound] = lastat ": ends no sentence: \"" tail "\" [prose/sentence-end:missing]"
      }
    }
    open = 0
  }
  # start(item) — a paragraph or a list item opens at this line.
  function start(is_item) { open = 1; item = is_item; first = $0; text = "" }
  # add() — this line goes on with the block open.
  function add() { text = text " " $0; last = $0; lastat = FILENAME ":" FNR }
  FNR == 1 {
    close_block(); fence = ""; comment = 0; header = 1; refs = 0
    front = ($0 == "---"); nfiles++; if (front) next
  }
  front { if ($0 == "---") front = 0; next }
  fence != "" {
    s = $0; sub(/^[ \t]+/, "", s); sub(/[ \t]+$/, "", s)
    if (index(s, fence) == 1 && s ~ /^(`+|~+)$/) fence = ""
    next
  }
  comment { if (index($0, "-->")) comment = 0; next }
  /^[ \t]*(```|~~~)/ {
    close_block(); s = $0; sub(/^[ \t]+/, "", s); match(s, /^(`+|~+)/); fence = substr(s, 1, RLENGTH); next
  }
  /^[ \t]*<!--/ { if (!index($0, "-->")) comment = 1; next }
  /^[ \t]*$/ { close_block(); next }
  /^[ \t]*(=+|-+)[ \t]*$/ && open && !item { open = 0; next }
  /^[ \t]*#/ {
    close_block()
    if ($0 ~ /^[ \t]*##[ \t]/) header = 0
    refs = ($0 ~ /^[ \t]*#+[ \t]+(Sources|References|Prior art|Quellen)/)
    next
  }
  /^[ \t]*(\||>|<\/?[A-Za-z][A-Za-z0-9-]*([ \t>\/]|$)|\[[^]]+\]:)/ { close_block(); next }
  /^[ \t]*([-*_][ \t]*){3,}$/ { close_block(); next }
  /^[ \t]*([-*+]|[0-9]+[.)])([ \t]|$)/ {
    match($0, /^[ \t]*/); indent = RLENGTH
    # A number other than 1 that opens a line inside a paragraph, or deeper than the list item
    # open, goes on with it, as a year or a port that wraps to the start of a line does.
    if (!open || $0 ~ /^[ \t]*([-*+]|0*1[.)])/ || (item && indent <= itemindent)) {
      close_block(); start(1); itemindent = indent; add(); next
    }
  }
  { if (!open) start(0); add() }
  END {
    close_block()
    printf "Sentence ends sensor: %d lines of %d Markdown files end no sentence. [prose/sensor:counted]\n", nfound, nfiles
    for (i = 1; i <= nfound; i++) print found[i]
  }
' "${files[@]}"
