# shellcheck shell=bash disable=SC2034 # the variables are the sourcing script's
# The header of an ADR, read one way: a header field is the list item '- **<Name>:** …' that
# docs/adr/template.md writes (NUC-adrs-are-named-by-category). nuc's rule docs/adr-header fails on
# a field written in any other form, so a reader may take the list item for granted.
# The identifier of an ADR is read one way too: '<CAT>-<slug>' in the file '<CAT>-<slug>.md'
# (NUC-adrs-are-named-by-category §1).
# Sourced by scripts/check-adr-applies-paths.sh, the one script of the project that reads an ADR's
# file name and header; the rest of the template's library of v0.14.5 went with the checks that
# read it.

# The start of a header field's item.
ADR_ITEM_RE='^- [*][*]'

# adr_field_line <file, or - for stdin> <name> — the first line of the header field, or nothing.
adr_field_line() { grep -m1 -E "$ADR_ITEM_RE$2:[*][*]" "$1"; }
# adr_field_value <line> <name> — sets ADR_VALUE to what follows the field's name on the line.
adr_field_value() { ADR_VALUE="${1##*\*\*"$2":\*\*}"; }

# The names of ADR files: any name of letters before its first hyphen, so that a misnamed ADR,
# such as 'Sec-x.md', is read too.
ADR_FILE_RE="[A-Za-z]+-[^/]*\\.md"

# adr_is_file <name> — true when it names an ADR file.
adr_is_file() { [[ "${1##*/}" =~ ^$ADR_FILE_RE$ ]]; }

# adr_key_of <file> — sets ADR_ID to the identifier of the ADR file, its name without '.md'.
adr_key_of() { ADR_ID="${1##*/}" ADR_ID="${ADR_ID%.md}"; }
