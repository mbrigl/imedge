#!/usr/bin/env bash
#
# Self-test of scripts/check-php-hub-schema.sh.
#
# Each case of scripts/fixtures/check-php-hub-schema.txt, which says its format, builds a fixture
# under a temporary directory: a repository root with a reference table and a description of a
# small invented schema, a stand-in for inventory-feature with a full schema and two migrations,
# and a stand-in for snmp-feature with a scenario file and a scheduler. It changes them by the
# case's steps, runs the check, alone or with the stand-ins, and asserts the exit code and the rule
# the output names. CI never has the clones of the PHP repositories, so the table covers each rule
# of the comparison with them. Three cases of its own follow: the arguments the check refuses, and
# this repository's own description.
#
# LICENSE-PENDING(im-edge/inventory-feature@5701d2b): interface — the stand-in's layout of schema/, the full schema file, the numbered migrations, and the version record
# LICENSE-PENDING(im-edge/snmp-feature@e264775): interface — the stand-in's scenario file data/scenarios.json and the scheduler's list of scenarios
#
# Inputs: scripts/check-php-hub-schema.sh scripts/lib/ scripts/fixtures/check-php-hub-schema.txt schema/php-hub/ docs/reference/README.md
#
# Usage:
#     scripts/test-check-php-hub-schema.sh
# Exit code 0 when every case passes, 1 otherwise.

set -uo pipefail

# shellcheck source-path=SCRIPTDIR source=lib/selftest.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/selftest.sh"
CHECK="$ROOT/scripts/check-php-hub-schema.sh"
TABLE="$ROOT/scripts/fixtures/check-php-hub-schema.txt"

A=1111111111111111111111111111111111111111
B=2222222222222222222222222222222222222222
C=3333333333333333333333333333333333333333

# root <name> — a fixture root with the reference table and the baseline description.
root() {
  local dir="$work/$1"
  mkdir -p "$dir/docs/reference" "$dir/schema/php-hub"
  cat > "$dir/docs/reference/README.md" <<EOF
| Repository | Commit |
| --- | --- |
| [snmp-feature](x) | [\`2222222\`](https://example.org/snmp-feature/tree/$B) |
| [metrics-feature](x) | [\`3333333\`](https://example.org/metrics-feature/tree/$C) |
| [inventory-feature](x) | [\`1111111\`](https://example.org/inventory-feature/tree/$A) |
EOF
  cat > "$dir/schema/php-hub/central-schema.md" <<EOF
# Fixture

Analysed commits:

- inventory-feature $A
- snmp-feature $B
- metrics-feature $C

## Tables

### \`owner\`

Origin: m2. Written by: nobody.

| Column | Type | Null | Origin | Meaning |
| --- | --- | --- | --- | --- |
| \`id\` | varbinary(16) | no | m2 | Key. |

### \`widget\`

Origin: base. Written by: scenario.

| Column | Type | Null | Origin | Meaning |
| --- | --- | --- | --- | --- |
| \`id\` | varbinary(16) | no | base | Key. |
| \`size\` | int unsigned | yes | base, changed m1 | Size. |
| \`kind\` | enum(round, square) | no | base | Kind. |
| \`owner_id\` | varbinary(16) | yes | m2 | Owner. |

## Migrations

| Migration | What it does |
| --- | --- |
| m1 | Changes the size. |
| m2 | Adds owners. |

The full schema records version 2.

## Change stream entries

| Table | Key properties | Columns the entries carry | Written by |
| --- | --- | --- | --- |
| \`widget\` | \`id\` | \`id\`, \`size\`, \`kind\` | scenario \`widgets\` |

## Scenario destinations

| Scenario | Destination | Schema | Runs | Assessment |
| --- | --- | --- | --- | --- |
| \`widgets\` | \`widget\` | present | active | |
| \`gadgets\` | \`gadget\` | missing | inactive | No table. |
| \`counters\` | — | none | inactive | Measurements only. |
EOF
  echo "$dir"
}

# inventory <name> — a stand-in for inventory-feature.
inventory() {
  local dir="$work/$1"
  mkdir -p "$dir/schema/mysql-migrations"
  cat > "$dir/schema/mysql.sql" <<'EOF'
CREATE TABLE widget (
  id VARBINARY(16) NOT NULL, -- the key
  size INT(10) UNSIGNED NULL DEFAULT NULL,
  kind ENUM(
    'round',
    'square'
  ) NOT NULL,
  owner_id VARBINARY(16) NULL DEFAULT NULL,
  PRIMARY KEY (id)
) ENGINE=InnoDB;

CREATE TABLE owner (
  id VARBINARY(16) NOT NULL,
  PRIMARY KEY (id)
) ENGINE=InnoDB;

INSERT INTO schema_migration (schema_version, component_name, migration_time)
VALUES (2, 'inventory', NOW());
EOF
  cat > "$dir/schema/mysql-migrations/upgrade_1.sql" <<'EOF'
ALTER TABLE widget MODIFY COLUMN size INT(10) UNSIGNED NULL DEFAULT NULL;
EOF
  cat > "$dir/schema/mysql-migrations/upgrade_2.sql" <<'EOF'
CREATE TABLE owner (
  id VARBINARY(16) NOT NULL,
  PRIMARY KEY (id)
) ENGINE=InnoDB;

ALTER TABLE widget
  ADD COLUMN owner_id VARBINARY(16) NULL DEFAULT NULL AFTER kind;
EOF
  echo "$dir"
}

# snmp <name> — a stand-in for snmp-feature.
snmp() {
  local dir="$work/$1"
  mkdir -p "$dir/data" "$dir/src/Polling/Worker/Scheduler"
  cat > "$dir/data/scenarios.json" <<'EOF'
[
    {"uuid":"a","name":"widgets","properties":[{"name":"i","dbColumn":"id"},{"name":"s","dbColumn":"size"},{"name":"k","dbColumn":"kind"},{"name":"x"}],"dbTable":["widget",["id"]]},
    {"uuid":"b","name":"gadgets","properties":[{"name":"i","dbColumn":"id"}],"dbTable":["gadget",[0]]},
    {"uuid":"c","name":"counters","properties":[{"name":"n"}],"dbTable":null}
]
EOF
  cat > "$dir/src/Polling/Worker/Scheduler/SnmpScenarioScheduler.php" <<'EOF'
<?php
        $allowed = [
            'widgets',
        ];
EOF
  echo "$dir"
}

# rewrite <file> <sed expression> — change a fixture file in place.
rewrite() { sed "$2" "$1" > "$1.tmp" && cat "$1.tmp" > "$1" && rm "$1.tmp"; }

# --- cases read from the fixture table ----------------------------------------------------

n=0
while IFS= read -r line; do
  [[ "$line" =~ ^(pass|fail) ]] || continue
  n=$((n + 1))
  IFS=$'\x1f' read -r want needle name tree <<< "${line// | /$'\x1f'}"
  tree="${tree//$'\x1f'/ | }"
  dir="$(root "case-$n")" inv="$(inventory "case-$n-inv")" sn="$(snmp "case-$n-snmp")"
  declare -A base=([root]="$dir" [inv]="$inv" [snmp]="$sn")
  args=(--root "$dir")
  with_inv=0 with_snmp=0
  [[ "$tree" != - ]] || tree=""
  while IFS= read -r step; do
    [[ -n "$step" ]] || continue
    read -r op where rest <<< "$step"
    case "$op" in
      upstream) with_inv=1 with_snmp=1 ;;
      inventory) with_inv=1 ;;
      desc) rewrite "$dir/schema/php-hub/central-schema.md" "${step#desc }" ;;
      inv | snmp)
        rewrite "${base[$op]}/$where" "${step#"$op $where "}"
        [[ "$op" == inv ]] && with_inv=1 || with_snmp=1 ;;
      write)
        path="${rest%% *}" text="${step#"write $where $path "}"
        mkdir -p "$(dirname "${base[$where]}/$path")"
        printf '%s' "${text//\\n/$'\n'}" > "${base[$where]}/$path"
        [[ "$where" == inv ]] && with_inv=1
        [[ "$where" == snmp ]] && with_snmp=1 ;;
      rm)
        rm -r "${base[$where]:?}/$rest"
        [[ "$where" == inv ]] && with_inv=1
        [[ "$where" == snmp ]] && with_snmp=1 ;;
      git)
        git -C "$inv" init -q && git -C "$inv" add -A \
          && git -C "$inv" -c user.name=t -c user.email=t@example.org commit -qm fixture
        with_inv=1 ;;
      *) echo "fixture table: unknown step '$op'" >&2; exit 1 ;;
    esac
  done <<< "${tree//; /$'\n'}"
  ((with_inv)) && args+=(--inventory "$inv")
  ((with_snmp)) && args+=(--snmp "$sn")
  out="$(bash "$CHECK" "${args[@]}" 2>&1)"
  table_case "$name" "$want" "$needle" "$?" "$out"
done < "$TABLE"
((n > 0)) || { echo "FAIL: no case read from $TABLE" >&2; failed=$((failed + 1)); }

# --- cases of its own ---------------------------------------------------------------------

# refused <args...> — the check exits 2.
# shellcheck disable=SC2317,SC2329 # run by check
refused() { bash "$CHECK" "$@" > /dev/null 2>&1; (($? == 2)); }

check "an unknown argument is refused" refused --root "$(root args)" --verbose
check "a clone directory that does not exist is refused" refused --root "$(root nodir)" --inventory "$work/none"
own="$(bash "$CHECK" 2>&1)"; rc=$?
check "this repository's description holds" test "$rc" -eq 0 -a -n "$(grep -F '[schema/check:passed]' <<< "$own")"

summary "PHP hub schema check self-test"
