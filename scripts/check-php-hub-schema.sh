#!/usr/bin/env bash
#
# Check of the description of the PHP hub's central schema, schema/php-hub/central-schema.md.
#
# The description names every table and column of the MySQL schema of `inventory-feature` with its
# type, whether it takes NULL, and its origin, the migrations, the tables and columns change stream
# entries carry, and the destination table of every scenario of `snmp-feature`. This check holds
# it to itself on every run, and to the PHP repositories where their clones are given:
#
#   Always: the analysed commits it names for inventory-feature, snmp-feature, and metrics-feature
#      are those of docs/reference/README.md; every table has columns and no name stands twice; an
#      origin is 'base' or 'm<N>', optionally followed by ', changed m<N>[, m<N>]...', and names a
#      migration the description lists; a column of a table a migration created comes from that
#      migration; the version the full schema records is a listed migration; a scenario whose
#      destination is described is 'present', one whose destination is not described is 'missing'
#      with an assessment, one without a destination is 'none'; every table, key property, and
#      column of a change stream row is described, and its key properties are among its columns.
#   --inventory <dir>: a clone of inventory-feature. Its full schema and its migrations must yield
#      the same tables, columns, types, NULL, and origins as the description, the same migration
#      numbers, and the same recorded version; a clone that is a git checkout must stand at the
#      analysed commit.
#   --snmp <dir>: a clone of snmp-feature. Every scenario of its scenario file must be described
#      with its destination, and marked active exactly when the scheduler of the analysed commit
#      schedules it; a change stream row whose writer starts with 'scenario' must carry the key
#      properties and the columns of the scenarios it names. A destination in a form the reader
#      does not know fails instead of reading as none. With --snmp but without --inventory,
#      'present' is decided against the described tables.
#
# A run without a clone says so on a line of its own, since it compares nothing with upstream.
#
# Types are written as the full schema declares them, normalized: lower case, no display width on
# integer types, no character set or collation, and an enum as 'enum(a, b)'. A column takes NULL
# unless it is declared NOT NULL; a primary key makes a column NOT NULL in effect, which the
# description notes where the declaration says otherwise.
#
# LICENSE-PENDING(im-edge/inventory-feature@5701d2b): interface — the layout of schema/, the full schema file, the numbered migrations, and the version record
# LICENSE-PENDING(im-edge/snmp-feature@e264775): interface — the scenario file data/scenarios.json and the scenarios the scheduler runs
#
# Pure bash + coreutils/grep/sed/awk. Usage:
#     scripts/check-php-hub-schema.sh [--root <dir>] [--inventory <dir>] [--snmp <dir>]
# The root defaults to this repository; scripts/test-check-php-hub-schema.sh passes fixtures.
# Exit code 0 when the check passes, 1 otherwise, and 2 on an argument it does not read, a root
# that is no directory, or a clone directory that does not exist.

set -uo pipefail

# shellcheck source-path=SCRIPTDIR source=lib/bash.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/bash.sh"
# shellcheck source-path=SCRIPTDIR source=lib/check.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/check.sh"
# shellcheck source-path=SCRIPTDIR source=lib/root.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/root.sh"
usage="scripts/check-php-hub-schema.sh [--root <dir>] [--inventory <dir>] [--snmp <dir>]"
enter_root "${BASH_SOURCE[0]}" "$usage" "$@"
set -- "${ARGS[@]}"
inventory="" snmp=""
while (($#)); do
  case "$1" in
    --inventory|--snmp)
      (($# >= 2)) || { echo "check-php-hub-schema.sh: '$1' needs a directory — usage: $usage" >&2; exit 2; }
      [[ -d "$2" ]] || { echo "check-php-hub-schema.sh: '$2' is not a directory — usage: $usage" >&2; exit 2; }
      if [[ "$1" == --inventory ]]; then inventory="$(cd "$2" && pwd)"; else snmp="$(cd "$2" && pwd)"; fi
      shift 2 ;;
    *) break ;;
  esac
done
rest_args "${BASH_SOURCE[0]}" "$usage" 0 "$@"

DESC="schema/php-hub/central-schema.md"
REFERENCE="docs/reference/README.md"

# ---------------------------------------------------------------------------------------------
# Readers of the description.

# section <name> — the lines of the description's section '## <name>' up to the next '## '.
section() {
  awk -v want="## $1" '
    /^## / { inside = ($0 == want); next }
    inside { print }' "$ROOT/$DESC"
}

# cells <row> — the cells of a Markdown table row, one per line, trimmed.
cells() {
  local row="${1#|}"
  row="${row%|}"
  awk -v RS='|' '{ gsub(/^[ \t]+|[ \t]+$/, ""); print }' <<< "$row" | sed '${/^$/d}'
}

# ticked <cell> — the names in backticks of a cell, one per line.
# shellcheck disable=SC2016 # the backticks are literal
ticked() { grep -oE '`[^`]+`' <<< "$1" | tr -d '`'; }

# described_commit <repo> — the commit the description names for a repository, on a line
# '- <repo> <commit>' of its list 'Analysed commits:'.
described_commit() {
  grep -m1 -oE "^- $1 [0-9a-f]{40}$" "$ROOT/$DESC" | awk '{ print $3 }'
}

# reference_commit <repo> — the commit docs/reference/README.md names for a repository.
reference_commit() {
  grep -m1 -E "^\| \[$1\]" "$ROOT/$REFERENCE" | grep -oE '/tree/[0-9a-f]{40}' | head -n1 | sed 's|/tree/||'
}

# ---------------------------------------------------------------------------------------------
# Readers of upstream.

# sql_tables <file> — the tables and columns of a schema file: 'T <table>' and
# 'C <table> <column> <type> <null>', separated by tabs, the type normalized as the header says.
sql_tables() {
  awk '
    function count(s, c,   n) { n = gsub("\\" c, "", s); return n }
    function trim(s) { gsub(/^[ \t]+|[ \t]+$/, "", s); return s }
    function emit(   text, name, rest, low, type, inner, n, i, vals, v, nul) {
      text = trim(buf)
      name = text; sub(/[ \t].*$/, "", name)
      rest = trim(substr(text, length(name) + 1))
      low = tolower(rest)
      nul = (low ~ /not null/) ? "no" : "yes"
      if (low ~ /^enum[ \t]*\(/) {
        inner = substr(rest, index(rest, "(") + 1)
        inner = substr(inner, 1, index(inner, ")") - 1)
        gsub(/\047/, "", inner)
        n = split(inner, vals, ",")
        type = "enum("
        for (i = 1; i <= n; i++) { v = trim(vals[i]); if (v != "") type = type (i > 1 ? ", " : "") v }
        type = type ")"
      } else {
        match(low, /^[a-z]+([ \t]*\([0-9, ]*\))?([ \t]+unsigned)?/)
        type = substr(low, RSTART, RLENGTH)
        gsub(/[ \t]+\(/, "(", type); gsub(/[ \t]+/, " ", type)
        if (type ~ /^(tinyint|smallint|mediumint|int|integer|bigint)/) sub(/\([0-9]*\)/, "", type)
      }
      printf "C\t%s\t%s\t%s\t%s\n", table, name, type, nul
    }
    /^CREATE TABLE / { table = $3; sub(/\(.*$/, "", table); print "T\t" table; inside = 1; incol = 0; next }
    inside && /^\)/ { if (incol) emit(); inside = 0; incol = 0; next }
    inside {
      line = $0; sub(/[ \t]*--.*$/, "", line)
      if (incol) {
        buf = buf " " line; depth += count(line, "(") - count(line, ")")
        if (depth <= 0) { emit(); incol = 0 }
        next
      }
      if (line ~ /^  [a-z_][a-z0-9_]*[ \t]/) {
        buf = line; depth = count(line, "(") - count(line, ")")
        if (depth <= 0) emit(); else incol = 1
      }
    }' "$1"
}

# migration_changes <file> <N> — what one migration does to tables and columns: 'TC <table> <N>'
# for a table it creates, 'CA <table> <column> <N>' for a column it creates or adds, and
# 'CM <table> <column> <N>' for one it modifies, separated by tabs.
migration_changes() {
  awk -v n="$2" '
    /^CREATE TABLE / { table = $3; sub(/\(.*$/, "", table); print "TC\t" table "\t" n; inside = 1; next }
    inside && /^\)/ { inside = 0; next }
    inside { if ($0 ~ /^  [a-z_][a-z0-9_]*[ \t]/) { c = $1; print "CA\t" table "\t" c "\t" n }; next }
    {
      line = $0; sub(/[ \t]*--.*$/, "", line)
      if (match(line, /ALTER TABLE [a-z_0-9]+/)) { altered = substr(line, RSTART + 12, RLENGTH - 12) }
      while (match(line, /(ADD|MODIFY) COLUMN [a-z_0-9]+/)) {
        word = substr(line, RSTART, RLENGTH)
        split(word, parts, " ")
        print (parts[1] == "ADD" ? "CA" : "CM") "\t" altered "\t" parts[3] "\t" n
        line = substr(line, RSTART + RLENGTH)
      }
    }' "$1"
}

# ---------------------------------------------------------------------------------------------
# The description.

if [[ ! -f "$ROOT/$DESC" ]]; then
  echo "PHP hub schema check FAILED:" >&2
  echo "  - $DESC: not found — the central schema of the PHP hub is undescribed [schema/description:absent]" >&2
  exit 1
fi

for repo in inventory-feature snmp-feature metrics-feature; do
  d="$(described_commit "$repo")" r="$(reference_commit "$repo")"
  if [[ -z "$d" ]]; then
    add_error "$DESC: names no analysed commit of $repo as '- $repo <commit>' [schema/commit:absent]"
  elif [[ "$d" != "$r" ]]; then
    add_error "$DESC: names $repo at $d, but $REFERENCE at '${r:-nothing}' [schema/commit:reference]"
  fi
done

# Migrations: 'm<N>' rows and the recorded version.
declare -A migration=()
while IFS= read -r row; do
  mapfile -t c < <(cells "$row")
  [[ "${c[0]}" =~ ^m([0-9]+)$ ]] && migration[${BASH_REMATCH[1]}]=1
done < <(section "Migrations" | grep -E '^\| m[0-9]+ ')
recorded="$(grep -m1 -oE '^The full schema records version [0-9]+' "$ROOT/$DESC" | grep -oE '[0-9]+$')"
if [[ -z "$recorded" ]]; then
  add_error "$DESC: has no line 'The full schema records version <N>' [schema/version:absent]"
elif [[ -z "${migration[$recorded]:-}" ]]; then
  add_error "$DESC: the recorded version $recorded is no listed migration [schema/version:unlisted]"
fi

# origin_ok <origin> — whether an origin is well formed and names listed migrations; sets
# ORIGIN_FROM to 'base' or the number of the migration it comes from.
origin_ok() {
  local o="$1" m
  [[ "$o" =~ ^(base|m[0-9]+)(,\ changed\ m[0-9]+(,\ m[0-9]+)*)?$ ]] || return 1
  ORIGIN_FROM="${BASH_REMATCH[1]#m}"
  while IFS= read -r m; do
    [[ -n "${migration[${m#m}]:-}" ]] || return 1
  done < <(grep -oE 'm[0-9]+' <<< "$o")
}

# Tables and columns.
declare -A table_origin=() column=() table_columns=()
current=""
while IFS= read -r line; do
  if [[ "$line" =~ ^\#\#\#\ \`([a-z_0-9]+)\`$ ]]; then
    current="${BASH_REMATCH[1]}"
    [[ -z "${table_origin[$current]+x}" ]] \
      || add_error "$DESC: table '$current' is described twice [schema/table:twice]"
    table_origin[$current]="" table_columns[$current]=0
  elif [[ -n "$current" && "$line" =~ ^Origin:\ ([^ .]+) ]]; then
    origin_ok "${BASH_REMATCH[1]}" \
      || add_error "$DESC: table '$current' has the origin '${BASH_REMATCH[1]}', neither 'base' nor a listed migration [schema/origin:form]"
    table_origin[$current]="${BASH_REMATCH[1]}"
  elif [[ -n "$current" && "$line" == '| `'* ]]; then
    mapfile -t c < <(cells "$line")
    name="$(ticked "${c[0]}")"
    if [[ -n "${column[$current.$name]+x}" ]]; then
      add_error "$DESC: column '$current.$name' is described twice [schema/column:twice]"
    fi
    column[$current.$name]="${c[1]}"$'\t'"${c[2]}"$'\t'"${c[3]}"
    table_columns[$current]=$((table_columns[$current] + 1))
    if [[ "${c[2]}" != yes && "${c[2]}" != no ]]; then
      add_error "$DESC: column '$current.$name' says '${c[2]}' for NULL, neither 'yes' nor 'no' [schema/column:null]"
    fi
    if ! origin_ok "${c[3]}"; then
      add_error "$DESC: column '$current.$name' has the origin '${c[3]}', neither 'base' nor a listed migration [schema/origin:form]"
    elif [[ "${table_origin[$current]}" =~ ^m([0-9]+)$ && "$ORIGIN_FROM" != "${BASH_REMATCH[1]}" ]]; then
      add_error "$DESC: column '$current.$name' comes from '${c[3]}', but its table from migration ${BASH_REMATCH[1]} [schema/origin:table]"
    fi
  fi
done < <(section "Tables")
for t in "${!table_origin[@]}"; do
  [[ -n "${table_origin[$t]}" ]] || add_error "$DESC: table '$t' has no line 'Origin:' [schema/origin:absent]"
  ((table_columns[$t] > 0)) || add_error "$DESC: table '$t' has no column [schema/table:empty]"
done
((${#table_origin[@]})) || add_error "$DESC: its section 'Tables' describes no table [schema/table:none]"

# Scenario destinations.
declare -A scenario_dest=() scenario_active=()
while IFS= read -r row; do
  mapfile -t c < <(cells "$row")
  name="$(ticked "${c[0]}")" dest="$(ticked "${c[1]}")"
  scenario_dest[$name]="$dest" scenario_active[$name]="${c[3]}"
  case "${c[2]}" in
    present) [[ -n "$dest" && -n "${table_origin[$dest]+x}" ]] \
      || add_error "$DESC: scenario '$name' is 'present', but its destination '$dest' is not described [schema/scenario:present]" ;;
    missing)
      [[ -n "$dest" && -z "${table_origin[$dest]+x}" ]] \
        || add_error "$DESC: scenario '$name' is 'missing', but its destination '$dest' is described or empty [schema/scenario:missing]"
      [[ -n "${c[4]}" ]] || add_error "$DESC: scenario '$name' has a missing destination without an assessment [schema/scenario:assessment]" ;;
    none) [[ -z "$dest" ]] || add_error "$DESC: scenario '$name' is 'none', but names the destination '$dest' [schema/scenario:none]" ;;
    *) add_error "$DESC: scenario '$name' says '${c[2]}', not 'present', 'missing', or 'none' [schema/scenario:status]" ;;
  esac
  [[ "${c[3]}" == active || "${c[3]}" == inactive ]] \
    || add_error "$DESC: scenario '$name' says '${c[3]}', neither 'active' nor 'inactive' [schema/scenario:activity]"
done < <(section "Scenario destinations" | grep -E '^\| `')
((${#scenario_dest[@]})) || add_error "$DESC: its section 'Scenario destinations' names no scenario [schema/scenario:empty]"

# Change stream rows.
declare -A stream_keys=() stream_columns=() stream_scenarios=()
while IFS= read -r row; do
  mapfile -t c < <(cells "$row")
  t="$(ticked "${c[0]}")"
  stream_keys[$t]="$(ticked "${c[1]}" | sort | tr '\n' ' ')"
  stream_columns[$t]="$(ticked "${c[2]}" | sort | tr '\n' ' ')"
  [[ "${c[3]}" == scenario* ]] && stream_scenarios[$t]="$(ticked "${c[3]}" | tr '\n' ' ')"
  if [[ -z "${table_origin[$t]+x}" ]]; then
    add_error "$DESC: change stream table '$t' is not described [schema/stream:table]"
    continue
  fi
  for k in ${stream_keys[$t]} ${stream_columns[$t]}; do
    [[ -n "${column[$t.$k]+x}" ]] || add_error "$DESC: change stream column '$t.$k' is not described [schema/stream:column]"
  done
  for k in ${stream_keys[$t]}; do
    [[ " ${stream_columns[$t]}" == *" $k "* ]] || add_error "$DESC: key property '$t.$k' is not among the columns its entries carry [schema/stream:key]"
  done
done < <(section "Change stream entries" | grep -E '^\| `')
((${#stream_keys[@]})) || add_error "$DESC: its section 'Change stream entries' names no table [schema/stream:none]"

# ---------------------------------------------------------------------------------------------
# inventory-feature.

# at_commit <dir> <repo> — a git checkout must stand at the described commit.
at_commit() {
  local head want
  git -C "$1" rev-parse --is-inside-work-tree > /dev/null 2>&1 || return 0
  [[ "$(git -C "$1" rev-parse --show-toplevel 2> /dev/null)" == "$1" ]] || return 0
  head="$(git -C "$1" rev-parse HEAD)" want="$(described_commit "$2")"
  [[ "$head" == "$want" ]] || add_error "$1: stands at $head, not at the analysed commit $want of $2 [schema/upstream:commit]"
}

compared=()
if [[ -n "$inventory" ]]; then
  compared+=(inventory-feature)
  at_commit "$inventory" inventory-feature
  full="$inventory/schema/mysql.sql" mdir="$inventory/schema/mysql-migrations"
  if [[ ! -f "$full" || ! -d "$mdir" ]]; then
    add_error "$inventory: holds no schema/mysql.sql and schema/mysql-migrations/ [schema/upstream:layout]"
  else
    declare -A up_table=() up_column=() up_from=() up_changed=() up_migration=()
    while IFS=$'\t' read -r kind t c ty nul; do
      if [[ "$kind" == T ]]; then up_table[$t]=base; else up_column[$t.$c]="$ty"$'\t'"$nul"; fi
    done < <(sql_tables "$full")
    for f in "$mdir"/upgrade_*.sql; do
      [[ -e "$f" ]] || continue
      n="${f##*/upgrade_}" n="${n%.sql}"
      up_migration[$n]=1
      while IFS=$'\t' read -r kind t c m; do
        case "$kind" in
          TC) up_table[$t]="m$c" ;;
          CA) up_from[$t.$c]="m$m" ;;
          CM) [[ "${up_from[$t.$c]:-}" == "m$m" ]] || up_changed[$t.$c]+="${up_changed[$t.$c]:+, }m$m" ;;
        esac
      done < <(migration_changes "$f" "$n")
    done
    # A modification listed before the addition of the same migration is dropped, and the
    # modifications are listed in migration order.
    for k in "${!up_changed[@]}"; do
      up_changed[$k]="$(tr ',' '\n' <<< "${up_changed[$k]}" | tr -d ' ' | grep -vx "${up_from[$k]:-none}" \
        | sort -t m -k2 -n | paste -sd, - | sed 's/,/, /g')"
    done

    for n in "${!up_migration[@]}"; do
      [[ -n "${migration[$n]:-}" ]] || add_error "$DESC: does not list migration $n of upstream [schema/upstream:migration]"
    done
    for n in "${!migration[@]}"; do
      [[ -n "${up_migration[$n]:-}" ]] || add_error "$DESC: lists migration $n, which upstream lacks [schema/upstream:migration]"
    done
    up_recorded="$(grep -oE "VALUES \(([0-9]+), 'inventory'" "$full" | tail -n1 | grep -oE '[0-9]+')"
    [[ "$up_recorded" == "$recorded" ]] \
      || add_error "$DESC: says the full schema records version '$recorded', upstream records '$up_recorded' [schema/upstream:version]"

    for t in "${!up_table[@]}"; do
      if [[ -z "${table_origin[$t]+x}" ]]; then
        add_error "$DESC: does not describe table '$t' [schema/upstream:table]"
      elif [[ "${table_origin[$t]}" != "${up_table[$t]}" ]]; then
        add_error "$DESC: table '$t' has the origin '${table_origin[$t]}', upstream '${up_table[$t]}' [schema/upstream:origin]"
      fi
    done
    for t in "${!table_origin[@]}"; do
      [[ -n "${up_table[$t]+x}" ]] || add_error "$DESC: describes table '$t', which upstream lacks [schema/upstream:table]"
    done
    for k in "${!up_column[@]}"; do
      t="${k%%.*}"
      want_origin="${up_from[$k]:-base}${up_changed[$k]:+, changed ${up_changed[$k]}}"
      if [[ -z "${column[$k]+x}" ]]; then
        add_error "$DESC: does not describe column '$k' [schema/upstream:column]"
        continue
      fi
      IFS=$'\t' read -r ty nul origin <<< "${column[$k]}"
      IFS=$'\t' read -r up_ty up_nul <<< "${up_column[$k]}"
      [[ "$ty" == "$up_ty" ]] || add_error "$DESC: column '$k' has the type '$ty', upstream '$up_ty' [schema/upstream:type]"
      [[ "$nul" == "$up_nul" ]] || add_error "$DESC: column '$k' says '$nul' for NULL, upstream '$up_nul' [schema/upstream:null]"
      [[ "$origin" == "$want_origin" ]] || add_error "$DESC: column '$k' has the origin '$origin', upstream '$want_origin' [schema/upstream:origin]"
    done
    for k in "${!column[@]}"; do
      [[ -n "${up_column[$k]+x}" ]] || add_error "$DESC: describes column '$k', which upstream lacks [schema/upstream:column]"
    done
    for k in "${!up_from[@]}"; do
      [[ -n "${up_column[$k]+x}" ]] || add_error "$inventory: migration ${up_from[$k]#m} adds column '$k', which the full schema lacks [schema/upstream:drift]"
    done
  fi
fi

# ---------------------------------------------------------------------------------------------
# snmp-feature.

if [[ -n "$snmp" ]]; then
  compared+=(snmp-feature)
  at_commit "$snmp" snmp-feature
  file="$snmp/data/scenarios.json" scheduler="$snmp/src/Polling/Worker/Scheduler/SnmpScenarioScheduler.php"
  if [[ ! -f "$file" || ! -f "$scheduler" ]]; then
    add_error "$snmp: holds no data/scenarios.json and $(basename "$scheduler") [schema/upstream:layout]"
  else
    declare -A scheduled=() up_dest=() up_keys=() up_cols=()
    while IFS= read -r name; do scheduled[$name]=1; done < <(
      awk '/\$allowed = \[/ { inside = 1; next } inside && /\];/ { inside = 0 } inside' "$scheduler" \
        | grep -oE "'[A-Za-z0-9]+'" | tr -d "'")
    # A scenario is one line that starts with its uuid and name. A line that names a destination
    # in a form this reader does not know fails, rather than reading as a scenario without one.
    n=0
    while IFS= read -r line; do
      n=$((n + 1))
      if [[ ! "$line" =~ ^[[:space:]]*\{\"uuid\":\"[^\"]*\",\"name\":\"([^\"]+)\" ]]; then
        [[ "$line" != *'"dbTable"'* ]] \
          || add_error "$file:$n: a scenario this check cannot read, not one per line starting with its uuid and name [schema/upstream:unparsed]"
        continue
      fi
      name="${BASH_REMATCH[1]}" dest="" keys=""
      if [[ "$line" =~ \"dbTable\":\[\"([a-z_0-9]+)\",\[([^]]*)\]\] ]]; then
        dest="${BASH_REMATCH[1]}"
        keys="$(grep -oE '"[a-z_0-9]+"' <<< "${BASH_REMATCH[2]}" | tr -d '"' | sort | tr '\n' ' ')"
      elif [[ "$line" == *'"dbTable"'* && "$line" != *'"dbTable":null'* ]]; then
        add_error "$file:$n: scenario '$name' names its destination in a form this check cannot read [schema/upstream:unparsed]"
      fi
      up_dest[$name]="$dest" up_keys[$name]="$keys"
      up_cols[$name]="$(grep -oE '"dbColumn":"[a-z_0-9]+"' <<< "$line" | sed 's/.*:"//; s/"$//' | sort -u | tr '\n' ' ')"
    done < "$file"
    ((${#up_dest[@]})) || add_error "$file: no scenario read [schema/upstream:scenarios]"

    for name in "${!up_dest[@]}"; do
      want_activity=inactive
      [[ -n "${scheduled[$name]:-}" ]] && want_activity=active
      if [[ -z "${scenario_dest[$name]+x}" ]]; then
        add_error "$DESC: does not name scenario '$name' [schema/upstream:scenario]"
        continue
      fi
      [[ "${scenario_dest[$name]}" == "${up_dest[$name]}" ]] \
        || add_error "$DESC: scenario '$name' writes to '${scenario_dest[$name]}', upstream to '${up_dest[$name]}' [schema/upstream:destination]"
      [[ "${scenario_active[$name]}" == "$want_activity" ]] \
        || add_error "$DESC: scenario '$name' is '${scenario_active[$name]}', upstream '$want_activity' [schema/upstream:activity]"
      if [[ -n "$inventory" && -n "${up_dest[$name]}" && -n "${up_table[${up_dest[$name]}]+x}" ]] \
        && [[ -z "${table_origin[${up_dest[$name]}]+x}" ]]; then
        add_error "$DESC: scenario '$name' writes to '${up_dest[$name]}', which upstream holds [schema/upstream:held]"
      fi
    done
    for name in "${!scenario_dest[@]}"; do
      [[ -n "${up_dest[$name]+x}" ]] || add_error "$DESC: names scenario '$name', which upstream lacks [schema/upstream:scenario]"
    done

    for t in "${!stream_scenarios[@]}"; do
      keys="" cols=""
      for name in ${stream_scenarios[$t]}; do
        if [[ -z "${up_dest[$name]+x}" ]]; then
          add_error "$DESC: change stream table '$t' names scenario '$name', which upstream lacks [schema/upstream:stream]"
          continue
        fi
        [[ "${up_dest[$name]}" == "$t" ]] \
          || add_error "$DESC: change stream table '$t' names scenario '$name', which writes to '${up_dest[$name]}' [schema/upstream:stream]"
        # The scenarios of one table must agree on its key properties.
        [[ -z "$keys" || "$keys" == "${up_keys[$name]}" ]] \
          || add_error "$DESC: change stream table '$t' names scenarios with different key properties, '${keys% }' and '${up_keys[$name]% }' [schema/upstream:split]"
        keys="${up_keys[$name]}" cols+="${up_cols[$name]}"
      done
      cols="$(tr ' ' '\n' <<< "$cols" | grep -v '^$' | sort -u | tr '\n' ' ')"
      [[ "${stream_keys[$t]}" == "$keys" ]] \
        || add_error "$DESC: change stream table '$t' has the key properties '${stream_keys[$t]% }', its scenarios '${keys% }' [schema/upstream:keys]"
      [[ "${stream_columns[$t]}" == "$cols" ]] \
        || add_error "$DESC: change stream table '$t' carries '${stream_columns[$t]% }', its scenarios '${cols% }' [schema/upstream:columns]"
    done
  fi
fi

# ---------------------------------------------------------------------------------------------

if ((${#errors[@]})); then
  echo "PHP hub schema check FAILED:" >&2
  printf '  - %s\n' "${errors[@]}" >&2
  exit 1
fi

n_columns=0
for t in "${!table_columns[@]}"; do n_columns=$((n_columns + table_columns[$t])); done
if ((${#compared[@]})); then
  echo "PHP hub schema check passed: ${#table_origin[@]} tables, $n_columns columns, ${#scenario_dest[@]} scenarios, compared with ${compared[*]}. [schema/check:passed]"
else
  echo "PHP hub schema check skipped the comparison with upstream: no clone given (--inventory, --snmp). [schema/upstream:skipped]"
  echo "PHP hub schema check passed: ${#table_origin[@]} tables, $n_columns columns, ${#scenario_dest[@]} scenarios, consistent in itself. [schema/check:passed]"
fi
exit 0
