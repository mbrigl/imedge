#!/usr/bin/env bash
#
# Self-test of scripts/check-install.sh, and with it of packaging/install.sh, the installation of
# the README.
#
# No case installs anything: each runs the check with --in-container and --dest, which puts the
# files below a directory of the case, or install.sh alone with --dest, or the check without
# either, and always with a PATH of stand-ins alone: a package manager, rpm, useradd, groupadd,
# usermod, id, getent, chown, sysctl, systemd-tmpfiles, systemd-analyze, systemctl, runuser,
# docker, and the release binaries, beside links to the few programs of the system the scripts
# call. The cases stand in scripts/fixtures/check-install.txt, which says the stand-ins, their
# defaults, the steps that change them, and the facts a case asserts, so that a port of the check
# or of install.sh is held to them: for each package manager, the packages it is asked for, the
# files of the edge and of the hub with their modes, the accounts, the tmpfiles entries, the sysctl
# file, the group imedge-web, and the hub started as imedge-hub; a host whose accounts or home
# exist; the web server's user of a hub host and its refusals; the operator's socket unit of the
# hub by its lines, its drop-ins, or systemctl show; a shipped or enabled socket unit, a hub
# program installed without --hub, a hub that binds no admin socket or lacks the feature mysql;
# install.sh alone with each range of net.ipv4.ping_group_range it may meet; the skip, the
# arguments refused, and --image; the PHP node's package, and the PHP hub's host with and without
# --hub; and the failures of the package manager, the units, the tmpfiles entries, the directory
# pki, and imedge init. Each case expects the exit code and the key and the data of a line, never
# its wording. The table is read twice, the second time against copies of the check and of
# install.sh that reword their messages. Whether the real distributions accept the installation,
# scripts/check-build.sh --install decides in CI.
#
# Verifies: OPS-node-and-hub-released-apart
# Inputs: scripts/check-install.sh scripts/fixtures/check-install.txt packaging/install.sh packaging/imedge.service packaging/imedge-traps.socket packaging/imedge-hub.service packaging/imedge-hub-compare.service packaging/imedge-hub-compare.timer packaging/imedge-hub.tmpfiles packaging/imedge.tmpfiles packaging/imedge-edge.tmpfiles packaging/imedge-rollback-php.sh packaging/imedge-hub-rollback.sh LICENSE THIRD-PARTY-NOTICES.md scripts/lib/
#
# Usage:
#     scripts/test-check-install.sh
# Exit code 0 when every case passes, 1 otherwise.

# The bodies of the stand-ins are shell text for the stand-ins to expand, not this script.
# shellcheck disable=SC2016
set -uo pipefail

# shellcheck source-path=SCRIPTDIR source=lib/selftest.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/selftest.sh"
TABLE="$ROOT/scripts/fixtures/check-install.txt"
# The tree whose check and install.sh run: the repository, then the reworded copy.
TREE="$ROOT"

# The programs of the system the scripts call, linked into each case's PATH; nothing else of the
# system is on it, so that no real package manager is found.
SYSTEM=(bash sh env cat chmod cut dirname grep install mkdir paste printf rm sed sleep sort stat touch uname)

# stand_in <bin> <name> <body> — a stand-in program that logs its name and arguments to
# $CASE/log, then runs the body.
stand_in() {
  printf '#!/bin/sh\necho "%s $*" >> "$CASE/log"\n%s\n' "$2" "$3" > "$1/$2"
  chmod 0755 "$1/$2"
}

# manager <case> <name> [program...] — the package manager of the case, which puts the programs,
# rrdtool and rrdcached without any, on the PATH when it is asked for rrdtool; the one before it
# is gone.
manager() {
  local dir="$1" name="$2" programs
  shift 2
  programs="${*:-rrdtool rrdcached}"
  rm -f "$dir/bin/dnf" "$dir/bin/apt-get" "$dir/bin/zypper"
  stand_in "$dir/bin" "$name" \
    'case "$*" in *rrdtool*) for p in '"$programs"'; do printf "#!/bin/sh\n" > "$CASE/bin/$p"; chmod 0755 "$CASE/bin/$p"; done ;; esac'
}

# new_case <name> — a case directory with its PATH of stand-ins, the package manager dnf, printed
# as its path. The service user exists once useradd ran, and its group once useradd -U or
# groupadd ran.
new_case() {
  local dir="$work/$1" program
  mkdir -p "$dir/bin" "$dir/dest" "$dir/release"
  for program in "${SYSTEM[@]}"; do ln -s "$(command -v "$program")" "$dir/bin/$program"; done
  manager "$dir" dnf
  stand_in "$dir/bin" rpm 'exit 1'
  stand_in "$dir/bin" useradd 'case "$*" in *imedge-check-web*) touch "$CASE/web-user"; exit 0 ;; esac
case "$*" in *imedge-hub) touch "$CASE/hub-user"; case "$*" in *-U*) touch "$CASE/hub-group" ;; esac; exit 0 ;; esac
touch "$CASE/user"; case "$*" in *-U*) touch "$CASE/group" ;; esac'
  stand_in "$dir/bin" groupadd 'case "$*" in *imedge-web*) touch "$CASE/web-group" ;; *imedge-hub) touch "$CASE/hub-group" ;; *) touch "$CASE/group" ;; esac'
  # getent group imedge-web: its members are those usermod added, one per line of web-members.
  stand_in "$dir/bin" getent 'if [ "$1 $2" = "group imedge-web" ]; then
  [ -e "$CASE/web-group" ] || exit 2
  printf "imedge-web:x:991:%s\n" "$(paste -sd, "$CASE/web-members" 2> /dev/null)"; exit 0
fi
if [ "$1 $2" = "group imedge-hub" ]; then [ -e "$CASE/hub-group" ] || exit 2; echo imedge-hub:x:992:; exit 0; fi
[ "$1 $2" = "group imedge" ] && [ -e "$CASE/group" ] || exit 2; echo imedge:x:990:'
  stand_in "$dir/bin" usermod 'eval "user=\${$#}"; echo "$user" >> "$CASE/web-members"'
  stand_in "$dir/bin" sysctl '[ "$1" = -n ] && cat "$CASE/range"; exit 0'
  echo "1 0" > "$dir/range"
  # id imedge: whether the user exists; id -u imedge: the uid of this user, which owns what the
  # case makes.
  # id imedge-check-web: whether the web server's user of the check exists.
  printf '#!/bin/sh\ncase "$*" in *imedge-check-web*) [ -e "$CASE/web-user" ]; exit ;; esac\ncase "$*" in *imedge-hub) [ -e "$CASE/hub-user" ] || exit 1; [ "$1" = -u ] && exec %s -u; exit 0 ;; esac\n[ -e "$CASE/user" ] || exit 1\n[ "$1" = -u ] && exec %s -u\nexit 0\n' \
    "$(command -v id)" "$(command -v id)" > "$dir/bin/id"
  chmod 0755 "$dir/bin/id"
  stand_in "$dir/bin" chown ''
  stand_in "$dir/bin" systemd-tmpfiles 'case "$*" in
  *imedge-hub*) mkdir -p "$CASE/dest/run/imedge-hub" && chmod 0700 "$CASE/dest/run/imedge-hub" ;;
  *imedge-edge*) mkdir -p "$CASE/dest/run/imedge-edge" && chmod 0750 "$CASE/dest/run/imedge-edge" ;;
  *) mkdir -p "$CASE/dest/run/imedge" && chmod 0755 "$CASE/dest/run/imedge" ;;
esac'
  stand_in "$dir/bin" systemd-analyze ''
  stand_in "$dir/bin" systemctl ''
  stand_in "$dir/bin" runuser 'case "$1 $2 $3" in "-u imedge --"|"-u imedge-hub --") ;; *) exit 1 ;; esac; shift 3; exec "$@"'
  stand_in "$dir/bin" docker ''
  stand_in "$dir/release" imedge \
    'case "$1" in --version) echo "imedge 0.1.0" ;; init) printf "[node]\nuuid = \"x\"\n" > "$3" ;; esac'
  stand_in "$dir/release" imedge-shadow-compare ''
  # The hub: run binds its admin socket and writes its state, as its configuration names them,
  # and stops on SIGTERM. It takes SIGTERM before anything shows, writes its state first, and
  # makes the socket last, with its mode at once: the check acts as soon as the socket shows, and
  # on a slow runner it saw it before its chmod or stopped the hub before its trap.
  stand_in "$dir/release" imedge-hub 'case "$1" in
  --version) echo "imedge-hub 0.1.0" ;;
  compare) echo "imedge-hub: no configuration file /nonexistent" >&2; exit 1 ;;
  run) trap "exit 0" TERM
    admin="$(sed -n "s/^admin_socket = \"\(.*\)\"$/\1/p" "$3")"
    state="$(sed -n "s/^state_directory = \"\(.*\)\"$/\1/p" "$3")"
    touch "$state/inventory.db" || exit 1
    (umask 077 && touch "$admin") || exit 1
    while :; do sleep 0.1; done ;;
esac'
  echo "$dir"
}

# The PHP node's files of the step php-node.
PHP_FILES=(usr/bin/imedge usr/bin/imedge-worker usr/lib/systemd/system/imedge.service usr/lib/tmpfiles.d/imedge.conf)

# php_files <case> — the path, mode, and content of each of the PHP node's files, and its home.
php_files() {
  (cd "$1/dest" && stat -c '%n %a' "${PHP_FILES[@]}" var/lib/imedge && sha256sum "${PHP_FILES[@]}")
}

# expand <case> <text> — sets TEXT to the text with the placeholders of the table replaced, and
# refuses a placeholder it does not know, such as '<dset>': a negative fact on it would hold.
expand() {
  local re='<[a-z]+>'
  TEXT="${2//<dest>/$1/dest}"
  TEXT="${TEXT//<release>/$1/release}"
  TEXT="${TEXT//<outside>/$1/outside}"
  TEXT="${TEXT//<root>/$TREE}"
  [[ ! "$TEXT" =~ $re ]] || refuse_table "no placeholder ${BASH_REMATCH[0]}: '$2'"
}

# at <case> <path> — sets AT to the path of the table: below <dest> unless it starts with '/'.
at() { if [[ "$2" == /* ]]; then AT="$2"; else AT="$1/dest/$2"; fi; }

# program_at <case> <program> — sets AT to the stand-in's file, in <release> or on the PATH, and
# refuses a program that is in neither, so that a misspelled one stops the table.
program_at() {
  if [[ -e "$1/release/$2" ]]; then AT="$1/release/$2"
  elif [[ -e "$1/bin/$2" ]]; then AT="$1/bin/$2"
  else refuse_table "no stand-in $2"
  fi
}

# answer <case> <program> <word> <text> <how> — where an argument is the word, the stand-in prints
# the text, '-' none, and runs <how>, before anything else of its body.
answer() {
  local file n
  program_at "$1" "$2"
  file="$AT"
  n=$((++ANSWERS))
  if [[ "$4" == - ]]; then : > "$1/answer-$n"; else printf '%s' "${4//\\n/$'\n'}" > "$1/answer-$n"; fi
  { sed -n 1,2p "$file"
    printf 'for a in "$@"; do if [ "$a" = "%s" ]; then %s; fi; done\n' "$3" \
      "${5//@/"\"\$CASE/answer-$n\""}"
    sed '1,2d' "$file"; } > "$1/answer.tmp"
  cat "$1/answer.tmp" > "$file" && rm "$1/answer.tmp"
}
ANSWERS=0

# step <case> <step> — apply one step of the table to the case.
step() {
  local d="$1" op rest a b c path
  read -r op rest <<< "$2"
  case "$op" in
    manager) read -ra a <<< "$rest"; manager "$d" "${a[@]}" ;;
    exists)
      read -r a b <<< "$rest"
      case "$a $b" in
        "user imedge") touch "$d/user" ;;
        "group imedge") touch "$d/group" ;;
        "user imedge-check-web") touch "$d/web-user" ;;
        "group imedge-web") touch "$d/web-group" ;;
        "user imedge-hub") touch "$d/hub-user" ;;
        "group imedge-hub") touch "$d/hub-group" ;;
        *) echo "fixture table: no stand-in knows the $a '$b'" >&2; exit 1 ;;
      esac ;;
    member)
      read -r a b <<< "$rest"
      [[ "$a" == imedge-web ]] || { echo "fixture table: no group $a has members" >&2; exit 1; }
      echo "$b" >> "$d/web-members" ;;
    range) printf '%s\n' "${rest//\\t/$'\t'}" > "$d/range" ;;
    dir)
      read -r a b <<< "$rest"
      at "$d" "$a"
      path="$AT"
      mkdir -p "$path" && chmod "$b" "$path" ;;
    file)
      read -r a b <<< "$rest"
      [[ "$rest" == *" "* ]] && b="${rest#* }" || b=""
      at "$d" "$a"
      path="$AT"
      mkdir -p "$(dirname "$path")" && printf '%s' "${b//\\n/$'\n'}" > "$path" ;;
    link)
      read -r a b <<< "$rest"
      at "$d" "$a"
      path="$AT"
      mkdir -p "$(dirname "$path")" && ln -s "$b" "$path" ;;
    socket-unit)
      read -r a b c <<< "$rest"
      mkdir -p "$d/dest/etc/systemd/system"
      printf '[Socket]\nListenStream=/run/imedge/node.sock\nFileDescriptorName=compat\nSocketUser=imedge-hub\nSocketGroup=%s\nSocketMode = %s\n%s' \
        "$a" "$b" "${c//\\n/$'\n'}" > "$d/dest/etc/systemd/system/imedge-hub.socket" ;;
    exits)
      read -r a b <<< "$rest"
      program_at "$d" "$a"
      path="$AT"
      stand_in "$(dirname "$path")" "$a" "exit $b" ;;
    say)
      read -r a b c <<< "$rest"
      answer "$d" "$a" "$b" "$c" 'cat @; exit 0' ;;
    refuse)
      read -r a b c <<< "$rest"
      answer "$d" "$a" "$b" "$c" 'cat @ >&2; exit 1' ;;
    ends)
      read -r a b c <<< "$rest"
      program_at "$d" "$a"
      printf 'for a in "$@"; do if [ "$a" = "%s" ]; then exit %s; fi; done\n' "$b" "$c" >> "$AT" ;;
    drop) program_at "$d" "$rest"; rm "$AT" ;;
    php-node)
      stand_in "$d/bin" rpm 'case "$*" in "-q imedge-node") exit 0 ;; esac; exit 1'
      touch "$d/user" "$d/group" "$d/web-user"
      mkdir -p "$d/dest/var/lib/imedge" "$d/dest/usr/bin" "$d/dest/usr/lib/systemd/system" \
        "$d/dest/usr/lib/tmpfiles.d" "$d/dest/run/systemd/system"
      chmod 0700 "$d/dest/var/lib/imedge"
      for path in "${PHP_FILES[@]}"; do printf 'the PHP node: %s\n' "$path" > "$d/dest/$path"; done
      php_files "$d" > "$d/php-files" ;;
    *) echo "fixture table: unknown step '$op'" >&2; exit 1 ;;
  esac
}

# fact <case> <fact> — whether one fact of the table holds for the case.
# shellcheck disable=SC2317,SC2329 # run by check
fact() {
  local d="$1" op rest a b
  read -r op rest <<< "$2"
  case "$op" in
    logged) grep -qxF -- "$rest" "$d/log" 2> /dev/null ;;
    'logged~') grep -qxE -- "$rest" "$d/log" 2> /dev/null ;;
    '!logged') ! grep -qF -- "$rest" "$d/log" 2> /dev/null ;;
    '!logged~') ! grep -qxE -- "$rest" "$d/log" 2> /dev/null ;;
    mode) read -r a b <<< "$rest"; at "$d" "$a"; [[ "$(stat -c '%a' "$AT" 2> /dev/null)" == "$b" ]] ;;
    same) read -r a b <<< "$rest"; at "$d" "$b"; cmp -s "$TREE/packaging/$a" "$AT" ;;
    copied)
      read -r a b <<< "$rest"
      at "$d" "$b"
      if [[ "$a" == /* ]]; then cmp -s "$a" "$AT"; else cmp -s "$TREE/$a" "$AT"; fi ;;
    absent) at "$d" "$rest"; [[ ! -e "$AT" && ! -L "$AT" ]] ;;
    ping) grep -qxF -- "net.ipv4.ping_group_range = $rest" "$d/dest/etc/sysctl.d/60-imedge-ping.conf" 2> /dev/null ;;
    php-untouched) [[ "$(php_files "$d" 2> /dev/null)" == "$(< "$d/php-files")" ]] ;;
    holds) table_holds "$(< "$d/out")" "$rest" ;;
    detail) grep -qxF -- "  $rest" "$d/out" ;;
    *) echo "fixture table: unknown fact '$op'" >&2; exit 1 ;;
  esac
}

# refuse_table <what> — stop the self-test on a line of the table it cannot read.
refuse_table() { echo "fixture table: $1" >&2; exit 1; }

# fields_of <line> — sets FIELDS to the fields of a line of the table, separated by ' | '.
fields_of() {
  local rest="$1"
  FIELDS=()
  while [[ "$rest" == *' | '* ]]; do FIELDS+=("${rest%% | *}"); rest="${rest#* | }"; done
  FIELDS+=("$rest")
}

# items_of <field> — sets ITEMS to the steps or facts of a field, separated by '; '; refuses an
# item that holds a ';' of its own, a separator without its blank, which would merge two.
items_of() {
  local item
  ITEMS=()
  [[ "$1" != - ]] || return 0
  while IFS= read -r item; do
    [[ -n "$item" ]] || continue
    [[ "$item" != *';'* ]] || refuse_table "'$item' holds a ';' that separates nothing; write '; '"
    ITEMS+=("$item")
  done <<< "${1//; /$'\n'}"
}

# step_shape <step> — refuses a step of a name the header does not give, or with too few or too
# many words for it.
step_shape() {
  local -a w
  local n
  read -ra w <<< "$1"
  n=$((${#w[@]} - 1))
  case "${w[0]:-}" in
    manager) ((n >= 1)) && [[ "${w[1]}" =~ ^(dnf|apt-get|zypper)$ ]] ;;
    exists) ((n == 2)) && [[ "${w[1]}" =~ ^(user|group)$ ]] ;;
    member | dir | link | exits) ((n == 2)) ;;
    ends) ((n == 3)) ;;
    range | file) ((n >= 1)) ;;
    socket-unit) ((n >= 2)) ;;
    say | refuse) ((n >= 3)) ;;
    drop) ((n == 1)) ;;
    php-node) ((n == 0)) ;;
    *) false ;;
  esac || refuse_table "no step '$1': a name the header gives, with its words"
}

# read_table <table> — reads the sets of facts into SETS, each a list of
# '<fact>'$'\x1f''<what it asserts>' lines, and refuses a table a case could drop out of: a line
# that is neither a comment, an empty line, a set line of three fields, nor a case of six fields
# with the outcome pass, fail, or usage; a step or a fact that holds a ';' of its own; a step the
# header does not give, or with the wrong number of words; a set that is not defined; a set no case
# reaches; a cycle of sets; a set line whose fact is '-'; and two cases of one name, whose failures
# could not be told apart.
read_table() {
  local line item name
  local -A reached=() names=()
  local -a todo=()
  SETS=()
  while IFS= read -r line; do
    [[ -n "$line" && "$line" != '#'* ]] || continue
    fields_of "$line"
    if [[ "$line" == 'set '* ]]; then
      [[ ${#FIELDS[@]} -eq 3 && "${FIELDS[0]}" =~ ^set\ @[a-z-]+$ && -n "${FIELDS[1]}" \
        && -n "${FIELDS[2]}" ]] || refuse_table "no set line of three fields: '$line'"
      [[ "${FIELDS[1]}" != - ]] || refuse_table "a set line without a fact: '$line'"
      items_of "${FIELDS[1]}"
      ((${#ITEMS[@]} == 1)) || refuse_table "a set line of more than one fact: '$line'"
      name="${FIELDS[0]#set }"
      SETS[$name]+="${FIELDS[1]}"$'\x1f'"${FIELDS[2]}"$'\n'
    else
      [[ ${#FIELDS[@]} -eq 6 && "${FIELDS[0]}" =~ ^(pass|fail|usage)$ ]] \
        || refuse_table "no case of six fields with the outcome pass, fail, or usage: '$line'"
      [[ -z "${names[${FIELDS[2]}]:-}" ]] || refuse_table "a second case named '${FIELDS[2]}'"
      names[${FIELDS[2]}]=1
      items_of "${FIELDS[4]}"
      for item in "${ITEMS[@]}"; do step_shape "$item"; done
      items_of "${FIELDS[5]}"
      for item in "${ITEMS[@]}"; do [[ "$item" != @* ]] || todo+=("$item"); done
    fi
  done < "$1"
  # The sets the cases name, and the sets those name.
  while ((${#todo[@]})); do
    item="${todo[0]}"
    todo=("${todo[@]:1}")
    [[ -n "${SETS[$item]:-}" ]] || refuse_table "no set $item"
    [[ -z "${reached[$item]:-}" ]] || continue
    reached[$item]=1
    while IFS= read -r line; do
      [[ "$line" != @* ]] || todo+=("${line%%$'\x1f'*}")
    done <<< "${SETS[$item]}"
  done
  for name in "${!SETS[@]}"; do
    [[ -n "${reached[$name]:-}" ]] || refuse_table "the set $name, which no case reaches"
  done
  for name in "${!SETS[@]}"; do set_cycle "$name" ""; done
}

# set_cycle <set> <the sets it is reached through> — refuses a set that names itself, through any
# sets between, which would expand without end.
set_cycle() {
  local line inner
  [[ " $2 " != *" $1 "* ]] || refuse_table "a cycle of sets:$2 $1"
  while IFS= read -r line; do
    inner="${line%%$'\x1f'*}"
    [[ "$inner" != @* ]] || set_cycle "$inner" "$2 $1"
  done <<< "${SETS[$1]}"
}
declare -A SETS=()
read_table "$TABLE"

# facts_of <list> <label> — appends to FACTS each fact of the list, a '; '-separated field, as
# '<fact>'$'\x1f''<what it asserts>', a set expanded into its facts.
facts_of() {
  local f set_line
  local -a items
  items_of "$1"
  items=("${ITEMS[@]}")
  for f in "${items[@]}"; do
    if [[ "$f" == @* ]]; then
      [[ -n "${SETS[$f]:-}" ]] || { echo "fixture table: no set $f" >&2; exit 1; }
      while IFS= read -r set_line; do
        [[ -n "$set_line" ]] || continue
        facts_of "${set_line%%$'\x1f'*}" "${set_line#*$'\x1f'}"
      done <<< "${SETS[$f]}"
    else
      FACTS+=("$f"$'\x1f'"${2:-$f}")
    fi
  done
}

# A case before its steps, copied for each case of the table rather than made anew: the copy is the
# case's own, and making each takes about 40 ms against 2 ms for the copy.
TEMPLATE="$(new_case template)"

# table_cases <prefix> — run each case of the table against the check and install.sh of $TREE.
table_cases() {
  local n=0 line want needle name run steps facts d s kind rc entry f
  local -a args
  while IFS= read -r line; do
    [[ -n "$line" && "$line" != '#'* && "$line" != 'set '* ]] || continue
    n=$((n + 1))
    fields_of "$line"
    want="${FIELDS[0]}" needle="${FIELDS[1]}" name="${FIELDS[2]}" run="${FIELDS[3]}"
    steps="${FIELDS[4]}" facts="${FIELDS[5]}"
    d="$work/$1-$n"
    cp -a "$TEMPLATE" "$d"
    [[ "$steps" != - ]] || steps=""
    items_of "$steps"
    for s in "${ITEMS[@]}"; do
      expand "$d" "$s"
      step "$d" "$TEXT" || refuse_table "the step '$s' of '$name' failed"
    done
    expand "$d" "$run"
    read -ra args <<< "$TEXT"
    kind="${args[0]}"
    args=("${args[@]:1}")
    case "$kind" in
      check) args=("$TREE/scripts/check-install.sh" --in-container --dest "$d/dest" --release "$d/release" "${args[@]}") ;;
      install) args=("$TREE/packaging/install.sh" --dest "$d/dest" --release "$d/release" "${args[@]}") ;;
      bare) args=("$TREE/scripts/check-install.sh" "${args[@]}") ;;
      *) echo "fixture table: unknown run '$kind'" >&2; exit 1 ;;
    esac
    CASE="$d" PATH="$d/bin" "$d/bin/bash" "${args[@]}" > "$d/out" 2>&1
    rc=$?
    expand "$d" "$needle"
    table_case "$name" "$want" "$TEXT" "$rc" "$(< "$d/out")"
    FACTS=()
    facts_of "$facts"
    for entry in "${FACTS[@]}"; do
      expand "$d" "${entry%%$'\x1f'*}"
      f="$TEXT"
      check "$name: ${entry#*$'\x1f'}" fact "$d" "$f"
    done
  done < "$TABLE"
  ((n > 0)) || { echo "FAIL: no case read from $TABLE" >&2; failed=$((failed + 1)); }
}
table_cases table

# --- the reader of the steps and the facts -------------------------------------------------

# A case of its own, whose log, output, and files each fact is held to where it holds and where it
# does not, and on which each step that writes something is read back.
d="$(new_case reader)"
printf 'useradd -r -U imedge\nsysctl -n x\n' > "$d/log"
printf 'a finding [install/x:y]\n  the detail\n' > "$d/out"
mkdir -p "$d/dest/etc/x" "$d/dest/etc/sysctl.d" && chmod 750 "$d/dest/etc/x"
cp "$ROOT/LICENSE" "$d/dest/LICENSE" && cp "$ROOT/packaging/imedge.service" "$d/dest/unit"
echo 'net.ipv4.ping_group_range = 1 2' > "$d/dest/etc/sysctl.d/60-imedge-ping.conf"
ln -s nowhere "$d/dest/dangling"
# shellcheck disable=SC2317,SC2329 # run by check
holds_fact() { (fact "$d" "$1") 2> /dev/null; }
# shellcheck disable=SC2317,SC2329 # run by check
lacks_fact() { ! holds_fact "$1"; }
for pair in \
  "holds|logged useradd -r -U imedge" "lacks|logged useradd -r -U" \
  "holds|logged~ useradd .* imedge" "lacks|logged~ useradd" \
  "holds|!logged groupadd" "lacks|!logged sysctl" \
  "holds|!logged~ sysctl" "lacks|!logged~ sysctl .*" \
  "holds|mode etc/x 750" "lacks|mode etc/x 755" \
  "holds|copied LICENSE LICENSE" "lacks|copied THIRD-PARTY-NOTICES.md LICENSE" \
  "holds|same imedge.service unit" "lacks|same imedge-traps.socket unit" \
  "holds|absent nothing-here" "lacks|absent dangling" "lacks|absent etc/x" \
  "holds|ping 1 2" "lacks|ping 1 3" \
  "holds|holds install/x:y" "lacks|holds install/x:z" \
  "holds|detail the detail" "lacks|detail a finding"; do
  check "the fact '${pair#*|}' ${pair%%|*}" "${pair%%|*}_fact" "${pair#*|}"
done
# refused_as <words> <table line...> — whether read_table refuses a table of the lines, beside a
# case of its own name and a set that case reaches, with exit 1 and a message of its own,
# 'fixture table: …' that holds the words, not with any failure, such as bash's on an unbound
# field, nor with a refusal of another line.
# shellcheck disable=SC2317,SC2329 # run by check
refused_as() {
  local words="$1" said
  shift
  printf '%s\n' "pass | - | the reader's own case | check | - | @ok" \
    "set @ok | absent x | nothing at x" "$@" > "$work/reader-table.txt"
  said="$( (read_table "$work/reader-table.txt") 2>&1)"
  (($? == 1)) && [[ "$said" == "fixture table: "*"$words"* ]]
}
# refused <table line...> — refused_as with any words.
# shellcheck disable=SC2317,SC2329 # run by check
refused() { refused_as "" "$@"; }
check "a table the reader reads whole is not refused" eval '! refused "# a comment" ""'
six="no case of six fields"
check "a case of an unknown outcome is refused" refused_as "$six" "fial | x/y:z | a case | check | - | -"
check "a case of five fields is refused" refused_as "$six" "pass | - | a case | check | -"
check "a case of seven fields is refused" refused_as "$six" "pass | - | a case | check | - | - | -"
check "a set line of two fields is refused" refused "set @ok | absent y"
check "a set no case reaches is refused" refused "set @okk | absent y | nothing at y"
check "a set a case names but no line defines is refused" refused "pass | - | b | check | - | @none"
check "a set reached only through a set is not refused" \
  eval '! refused "set @ok | @inner | the inner set" "set @inner | absent y | nothing at y"'
check "steps joined by a bare ';' in a socket-unit row are refused" \
  refused "pass | - | b | check | socket-unit imedge-web 0660;file etc/x [Socket]\nSocketGroup=imedge\n | -"
check "two files joined by a bare ';' are refused" \
  refused "pass | - | b | check | file etc/a x;file etc/b y | -"
check "two drops joined by a bare ';' are refused" \
  refused "pass | - | b | check | drop imedge;drop imedge-shadow-compare | -"
check "a step the header does not give is refused" refused "pass | - | b | check | dorp imedge | -"
check "a drop of no program is refused" refused "pass | - | b | check | drop | -"
check "a step exists of neither a user nor a group is refused" \
  refused "pass | - | b | check | exists users imedge | -"
every_step="manager zypper rrdtool; exists user imedge; member imedge-web x; range 1\t0; dir a 700"
every_step+="; file a; link a b; socket-unit g 0660; exits rpm 0; say a b c; refuse a b -; drop dnf"
every_step+="; php-node"
check "every step of the header is read" eval '! refused "pass | - | b | check | $every_step | -"'
check "a set line whose fact is '-' is refused as one without a fact" \
  refused_as "a set line without a fact" "set @ok | - | nothing"
check "two cases of one name are refused" \
  refused_as "a second case named 'the reader's own case'" \
  "fail | x/y:z | the reader's own case | check | - | -"
check "a set that names itself is refused" refused "set @ok | @ok | itself"
check "a cycle of two sets is refused" refused "set @ok | @loop | a loop" "set @loop | @ok | back"
check "a cycle of three sets is refused" \
  refused "set @ok | @a | a" "set @a | @b | b" "set @b | @a | back to a"
check "a set named twice, through two sets, is no cycle" \
  eval '! refused "set @ok | @a | a" "set @ok | @b | b" "set @a | @c | c" "set @b | @c | c" \
    "set @c | absent y | y"'
check "a fact with a ';' of its own is refused" refused "pass | - | b | check | - | absent x;absent y"
check "a set fact with a ';' of its own is refused" refused "set @ok | absent x;absent y | both"
# shellcheck disable=SC2317,SC2329 # run by check
expands() { (expand "$d" "$1") 2> /dev/null; }
check "a known placeholder expands" expands "!logged chown <dest>/x <release> <outside> <root>"
check "an unknown placeholder is refused" eval '! expands "!logged chown <dset>/x"'
# runs_as_imedge — whether a negative fact of the row of the PHP hub's host with --hub fails on a
# log that runs anything as imedge, whatever comes after the user.
# shellcheck disable=SC2317,SC2329 # run by check
runs_as_imedge() {
  local line entry f
  line="$(grep -F "| the PHP hub's host, --hub: the hub alone" "$TABLE")"
  fields_of "$line"
  FACTS=()
  facts_of "${FIELDS[5]}"
  printf 'runuser -u imedge sh -c x\n' > "$d/log"
  for entry in "${FACTS[@]}"; do
    f="${entry%%$'\x1f'*}"
    [[ "$f" == '!'* ]] || continue
    expand "$d" "$f"
    fact "$d" "$TEXT" || return 0
  done
  return 1
}
check "the PHP hub's host with --hub refuses anything run as imedge" runs_as_imedge
# step_refused <step> — whether the step, on a copy of the reader's case, stops the table with a
# message of the reader.
# shellcheck disable=SC2317,SC2329 # run by check
step_refused() {
  local said
  rm -rf "$work/reader-step" && cp -a "$TEMPLATE" "$work/reader-step"
  said="$( (step "$work/reader-step" "$1") 2>&1)"
  (($? == 1)) && [[ "$said" == "fixture table: "* ]]
}
check "a drop of a misspelled program is refused" step_refused "drop imedge-shadow-compar"
check "an exits of a misspelled program is refused" step_refused "exits systemd-analyse 1"
check "a say of a misspelled program is refused" step_refused "say systemctll show x"
check "a drop of a program that is there is not refused" \
  eval '! step_refused "drop imedge-shadow-compare"'
# A step that fails, such as a link made twice, stops the table with the name of its case.
printf '%s\n' "pass | - | a step that fails | check | link etc/x y; link etc/x y | -" \
  > "$work/reader-steps.txt"
said="$( (TABLE="$work/reader-steps.txt" table_cases reader-steps) 2>&1)"
check "a step that fails stops the table" test "$?" -eq 1 -a -n \
  "$(grep -F "fixture table: the step 'link etc/x y' of 'a step that fails' failed" <<< "$said")"
step "$d" php-node
check "php-untouched holds on the files of php-node" holds_fact php-untouched
echo changed >> "$d/dest/usr/bin/imedge"
check "php-untouched does not hold on a file of php-node changed" lacks_fact php-untouched
FACTS=()
facts_of "@family"
check "a set holds the facts of a set it names" \
  test -n "$(printf '%s\n' "${FACTS[@]}" | grep -F "the hub's service user")"
step "$d" 'range 1\t0'
check "the step range writes a tab for '\\t'" test "$(< "$d/range")" = $'1\t0'
step "$d" 'socket-unit imedge-x 0640 Extra=1\n'
check "the step socket-unit writes its group, its mode, and its text" \
  grep -qxF 'SocketGroup=imedge-x' "$d/dest/etc/systemd/system/imedge-hub.socket"
check "the step socket-unit writes its mode" \
  grep -qxF 'SocketMode = 0640' "$d/dest/etc/systemd/system/imedge-hub.socket"
check "the step socket-unit writes its text" \
  grep -qxF 'Extra=1' "$d/dest/etc/systemd/system/imedge-hub.socket"
step "$d" 'say systemctl show A=1\nB=2'
check "the step say answers on its word" \
  test "$(CASE="$d" PATH="$d/bin" "$d/bin/systemctl" show x)" = $'A=1\nB=2'
step "$d" 'say systemd-analyze quiet -'
check "the step say prints nothing for '-'" \
  test -z "$(CASE="$d" PATH="$d/bin" "$d/bin/systemd-analyze" quiet)"
check "the step say leaves the rest as it was" \
  test -z "$(CASE="$d" PATH="$d/bin" "$d/bin/systemctl" daemon-reload)"
step "$d" 'refuse runuser init -'
CASE="$d" PATH="$d/bin" "$d/bin/runuser" -u imedge -- "$d/release/imedge" init --output /dev/null
check "the step refuse exits 1 on its word" test "$?" -eq 1
CASE="$d" PATH="$d/bin" "$d/bin/runuser" -u imedge -- "$d/release/imedge" --version > /dev/null
check "the step refuse leaves the rest as it was" test "$?" -eq 0

# --- every refusal and note ends in its key ----------------------------------------------

# keyless <file> <area> — the lines of the file that refuse, 'fail "…"', or that note, 'echo
# "install.sh: …"', with no key '[<area>/<rule>:<reason>]' closing their message; a usage line,
# which exits 2, needs none. The rows of the table reach only some of the messages; this reaches
# every one.
keyless() {
  grep -nE '(fail|echo) "(install\.sh: )?' "$1" | grep -E 'fail "|echo "install\.sh: ' \
    | grep -vE "\\[$2/[a-z-]+:[a-z]+\\]\"" | grep -vE ' — usage: \$usage"' | grep -v 'fail() {'
}
check "every refusal of scripts/check-install.sh ends in its key" \
  test -z "$(keyless "$ROOT/scripts/check-install.sh" install)"
check "every refusal and note of packaging/install.sh ends in its key" \
  test -z "$(keyless "$ROOT/packaging/install.sh" packaging)"
printf '%s\n' '  [[ -d x ]] || fail "no directory x [install/directories:absent]"' \
  '  [[ -e y ]] || fail "no file y"' '  echo "install.sh: a note"' > "$work/keyless.sh"
check "a refusal and a note without a key are found" \
  test "$(keyless "$work/keyless.sh" install | wc -l)" -eq 2

# --- the key decides, not the wording ------------------------------------------------------

# Every message the table expects, reworded in copies of the check and of install.sh, their keys
# and their data kept: the table still passes.
TREE="$work/reworded"
mkdir -p "$TREE/scripts"
cp -R "$ROOT/scripts/lib" "$TREE/scripts/"
cp -R "$ROOT/packaging" "$ROOT/LICENSE" "$ROOT/THIRD-PARTY-NOTICES.md" "$TREE/"
# reword <file> <copy> — each line with a key: 'reworded' at the start of its message, and in
# place of some of its words.
reword() {
  sed -E '/\[(install|packaging)\//{s/(fail|echo) "/\1 "reworded /; s/ (a|is|no|not|the|of|cannot) / reworded /g;}' \
    "$1" > "$2"
}
reword "$ROOT/scripts/check-install.sh" "$TREE/scripts/check-install.sh"
reword "$ROOT/packaging/install.sh" "$TREE/packaging/install.sh"
for file in scripts/check-install.sh packaging/install.sh; do
  keyed="$(grep -Ec '(fail|echo) ".*\[(install|packaging)/' "$ROOT/$file")"
  check "a copy of $file rewords each message with a key" \
    test "$keyed" -gt 0 -a "$keyed" -eq "$(grep -Ec '(fail|echo) "reworded .*\[(install|packaging)/' "$TREE/$file")"
done
table_cases reworded

# --- summary -------------------------------------------------------------------------------

summary "Install check self-test"
