#!/usr/bin/env bash
#
# Self-test of scripts/check-install.sh, and with it of packaging/install.sh, the installation of
# the README.
#
# No case installs anything: each runs the check with --in-container and --dest, which puts the
# files below a directory of the case, and with a PATH of stand-ins alone. The stand-ins are a
# package manager (dnf, apt-get, or zypper) that logs its arguments and puts a stand-in rrdtool
# and rrdcached on the PATH, rpm (no package installed), useradd, groupadd, id, getent (the group
# imedge has the gid 990), chown, sysctl (net.ipv4.ping_group_range as the case sets it, '1 0' by
# default), systemd-tmpfiles (which makes <dest>/run/imedge), systemd-analyze, systemctl,
# runuser, docker, and release binaries imedge and imedge-shadow-compare; next to them, links to
# the few programs of the system the scripts call.
# The cases hold, for each package manager, the packages it is asked for, the files installed with
# their modes, the programs installed on the dnf family alone, the service user made once, and the
# sysctl file that admits the group, and the directory pki of the home made by the service user; a
# host of a PHP node, whose user and home exist and stay as they are, and which gets pki; a group
# imedge without the user, and the user without the group; the daemon-reload where systemd runs;
# packaging/install.sh alone with the ranges it meets, empty, covering the gid, and leaving it out
# below or above, each also with the tab between its numbers that the real sysctl -n prints, and the
# sysctl file it then applies; a check that skips itself without --in-container or --image; the
# container that --image starts; the PHP hub's host, where imedge-node is installed, on which
# install.sh --hub installs the hub alone, without a file of the edge and without touching the PHP
# node's files, with or without the edge's release binaries, and without --hub refuses; and the
# failures: the PHP node's package still installed, no package manager, a package without
# rrdcached, a unit that systemd-analyze refuses, a tmpfiles entry that systemd-tmpfiles refuses, a
# pki that is a symbolic link, a pki that exists with a mode the service user cannot write to, and
# an imedge init that fails. A hub host's install with
# --web-user, the check's own, gets the group imedge-web with the web server's user alone and the
# socket directory /run/imedge-edge, and is refused for the edge's user, an unknown user, or a group
# with another member. An operator's socket unit of the hub passes with the owner, group, and mode
# of §5 that systemd takes, by its lines and drop-ins or by systemctl show, and fails otherwise.
# A failure of the check is also asserted by the key its line ends in,
# '[install/<rule>:<reason>]', and the data the line names, as a field of a fixture table reads
# them; a pass and a skip by their keys too.
# Whether the real distributions accept the installation, the install job of CI decides.
#
# Inputs: scripts/check-install.sh packaging/install.sh packaging/imedge.service packaging/imedge-traps.socket packaging/imedge-hub.service packaging/imedge-hub-compare.service packaging/imedge-hub-compare.timer packaging/imedge-hub.tmpfiles packaging/imedge.tmpfiles packaging/imedge-edge.tmpfiles packaging/imedge-rollback-php.sh packaging/imedge-hub-rollback.sh LICENSE THIRD-PARTY-NOTICES.md scripts/lib/
#
# Usage:
#     scripts/test-check-install.sh
# Exit code 0 when every case passes, 1 otherwise.

# The bodies of the stand-ins are shell text for the stand-ins to expand, not this script.
# shellcheck disable=SC2016
set -uo pipefail

# shellcheck source-path=SCRIPTDIR source=lib/selftest.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/selftest.sh"
CHECK="$ROOT/scripts/check-install.sh"

# The programs of the system the scripts call, linked into each case's PATH; nothing else of the
# system is on it, so that no real package manager is found.
SYSTEM=(bash sh env cat chmod cut dirname grep install mkdir paste printf rm sed sleep sort stat touch uname)

# stand_in <bin> <name> <body> — a stand-in program that logs its name and arguments to
# $CASE/log, then runs the body.
stand_in() {
  printf '#!/bin/sh\necho "%s $*" >> "$CASE/log"\n%s\n' "$2" "$3" > "$1/$2"
  chmod 0755 "$1/$2"
}

# new_case <name> <package manager> — a case directory with its PATH of stand-ins, printed as
# its path. The package manager puts rrdtool and rrdcached on the PATH; the service user exists
# once useradd ran, and its group once useradd -U or groupadd ran.
new_case() {
  local dir="$work/$1" manager="$2" program
  mkdir -p "$dir/bin" "$dir/dest" "$dir/release"
  for program in "${SYSTEM[@]}"; do ln -s "$(command -v "$program")" "$dir/bin/$program"; done
  stand_in "$dir/bin" "$manager" \
    'case "$*" in *rrdtool*) for p in rrdtool rrdcached; do printf "#!/bin/sh\n" > "$CASE/bin/$p"; chmod 0755 "$CASE/bin/$p"; done ;; esac'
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

# run_check <case> [args...] — the check with --in-container, --dest, and --release of the case,
# its output in <case>/out and its exit code printed.
run_check() {
  local dir="$1"
  shift
  CASE="$dir" PATH="$dir/bin" "$dir/bin/bash" "$CHECK" --in-container --dest "$dir/dest" \
    --release "$dir/release" "$@" > "$dir/out" 2>&1
  echo $?
}

# run_install <case> [args...] — packaging/install.sh alone with --release and --dest of the case,
# its output in <case>/out and its exit code printed.
run_install() {
  local dir="$1"
  shift
  CASE="$dir" PATH="$dir/bin" "$dir/bin/bash" "$ROOT/packaging/install.sh" --dest "$dir/dest" \
    --release "$dir/release" "$@" > "$dir/out" 2>&1
  echo $?
}

# shellcheck disable=SC2317,SC2329 # run by check
logged() { grep -qxF -- "$2" "$1/log"; }
# shellcheck disable=SC2317,SC2329 # run by check
logged_like() { grep -qxE -- "$2" "$1/log"; }
# shellcheck disable=SC2317,SC2329 # run by check
not_logged() { ! grep -qF -- "$2" "$1/log"; }
# shellcheck disable=SC2317,SC2329 # run by check
no_line_like() { ! grep -qxE -- "$2" "$1/log"; }
# shellcheck disable=SC2317,SC2329 # run by check
said() { grep -qF -- "$2" "$1/out"; }
# shellcheck disable=SC2317,SC2329 # run by check
not_said() { ! grep -qF -- "$2" "$1/out"; }
# keyed <case> <field> — the check's output meets a field of a fixture table: a line that ends
# in the key and names the subjects, as table_holds of scripts/lib/selftest.sh reads it.
# shellcheck disable=SC2317,SC2329 # run by check
keyed() { table_holds "$(< "$1/out")" "$2"; }
# shellcheck disable=SC2317,SC2329 # run by check
mode() { [[ "$(stat -c '%a' "$1/dest/$2")" == "$3" ]]; }
# shellcheck disable=SC2317,SC2329 # run by check
same() { cmp -s "$ROOT/packaging/$2" "$1/dest/$3"; }
# shellcheck disable=SC2317,SC2329 # run by check
copied() { cmp -s "$ROOT/$2" "$1/dest/$3"; }
# shellcheck disable=SC2317,SC2329 # run by check
absent() { [[ ! -e "$1/dest/$2" ]]; }
# shellcheck disable=SC2317,SC2329 # run by check
ping_range() { grep -qxF -- "net.ipv4.ping_group_range = $2" "$1/dest/etc/sysctl.d/60-imedge-ping.conf"; }

# The service user, with the shell of nologin where the machine has it.
NEW_USER='useradd -r -U -d /var/lib/imedge -s (/usr)?/sbin/nologin imedge'
PING_CONF=etc/sysctl.d/60-imedge-ping.conf

# The installation on each family: the packages, the files, and the service user.
declare -A packages=(
  [dnf]="dnf -y install rrdtool"
  [apt-get]="apt-get install -y -q --no-install-recommends rrdtool rrdcached"
  [zypper]="zypper --non-interactive install rrdtool rrdtool-cached"
)
declare -A prerequisites=(
  [dnf]="dnf -y install systemd util-linux shadow-utils procps-ng"
  [apt-get]="apt-get install -y -q --no-install-recommends systemd util-linux passwd procps"
  [zypper]="zypper --non-interactive install systemd util-linux shadow procps"
)
for manager in dnf apt-get zypper; do
  dir="$(new_case "family-$manager" "$manager")"
  check "$manager: the check passes" [ "$(run_check "$dir")" = 0 ]
  check "$manager: the check says so by its key" keyed "$dir" install/check:passed
  check "$manager: the prerequisites of a container" logged "$dir" "${prerequisites[$manager]}"
  check "$manager: rrdtool and rrdcached" logged "$dir" "${packages[$manager]}"
  check "$manager: the service user" logged_like "$dir" "$NEW_USER"
  check "$manager: no group of its own" no_line_like "$dir" "groupadd -r imedge"
  check "$manager: its home, mode 0750" mode "$dir" var/lib/imedge 750
  check "$manager: the home given to it" logged "$dir" "chown imedge:imedge $dir/dest/var/lib/imedge"
  check "$manager: its directory pki, mode 0750" mode "$dir" var/lib/imedge/pki 750
  check "$manager: the directory pki made by imedge" logged "$dir" "runuser -u imedge -- install -d -m 0750 $dir/dest/var/lib/imedge/pki"
  check "$manager: no chown of pki as root" no_line_like "$dir" "chown .*/var/lib/imedge/pki"
  check "$manager: /etc/imedge" mode "$dir" etc/imedge 755
  check "$manager: the program" mode "$dir" usr/bin/imedge 755
  check "$manager: the licence beside it" copied "$dir" LICENSE usr/share/doc/imedge/LICENSE
  check "$manager: the licence's mode" mode "$dir" usr/share/doc/imedge/LICENSE 644
  check "$manager: the third-party notices" copied "$dir" THIRD-PARTY-NOTICES.md usr/share/doc/imedge/THIRD-PARTY-NOTICES.md
  check "$manager: the notices' mode" mode "$dir" usr/share/doc/imedge/THIRD-PARTY-NOTICES.md 644
  check "$manager: the unit at the PHP package's path" same "$dir" imedge.service usr/lib/systemd/system/imedge.service
  check "$manager: the unit's mode" mode "$dir" usr/lib/systemd/system/imedge.service 644
  check "$manager: the socket unit of the traps" same "$dir" imedge-traps.socket usr/lib/systemd/system/imedge-traps.socket
  check "$manager: the socket unit's mode" mode "$dir" usr/lib/systemd/system/imedge-traps.socket 644
  check "$manager: the tmpfiles entry" same "$dir" imedge.tmpfiles usr/lib/tmpfiles.d/imedge.conf
  check "$manager: the entry created below --dest" logged "$dir" "systemd-tmpfiles --root $dir/dest --create --prefix /run/imedge"
  check "$manager: the entry of the edge beside a hub" same "$dir" imedge-edge.tmpfiles usr/lib/tmpfiles.d/imedge-edge.conf
  check "$manager: that entry's mode" mode "$dir" usr/lib/tmpfiles.d/imedge-edge.conf 644
  check "$manager: that entry created below --dest" logged "$dir" "systemd-tmpfiles --root $dir/dest --create --prefix /run/imedge-edge"
  check "$manager: /run/imedge-edge, mode 0750" mode "$dir" run/imedge-edge 750
  check "$manager: the web server's user of the check" logged "$dir" "useradd -r -M imedge-check-web"
  check "$manager: the group imedge-web" logged "$dir" "groupadd -r imedge-web"
  check "$manager: the web server's user in it" logged "$dir" "usermod -a -G imedge-web imedge-check-web"
  check "$manager: the restart of the web server told" said "$dir" "restart the web server"
  check "$manager: the empty range widened to the group" ping_range "$dir" "990 990"
  check "$manager: the sysctl file's mode" mode "$dir" "$PING_CONF" 644
  check "$manager: the sysctl file not applied in a container" not_logged "$dir" "sysctl -p"
  units="$dir/dest/usr/lib/systemd/system"
  check "$manager: the units verified" logged "$dir" "systemd-analyze verify $units/imedge.service $units/imedge-traps.socket $units/imedge-hub.service $units/imedge-hub-compare.service $units/imedge-hub-compare.timer"
  check "$manager: installed first without --hub" said "$dir" "==> packaging/install.sh without --hub"
  check "$manager: then with --hub" said "$dir" "==> packaging/install.sh --hub"
  check "$manager: the hub's service user" logged_like "$dir" 'useradd -r -U -d /var/lib/imedge-hub -s (/usr)?/sbin/nologin imedge-hub'
  check "$manager: the hub's home, mode 0700" mode "$dir" var/lib/imedge-hub 700
  check "$manager: the hub's home given to it" logged "$dir" "chown imedge-hub:imedge-hub $dir/dest/var/lib/imedge-hub"
  check "$manager: /etc/imedge-hub, mode 0750" mode "$dir" etc/imedge-hub 750
  check "$manager: /etc/imedge-hub of the group imedge-hub" logged "$dir" "chown root:imedge-hub $dir/dest/etc/imedge-hub"
  check "$manager: the hub's program" mode "$dir" usr/bin/imedge-hub 755
  check "$manager: the rollback of the hub's switch" same "$dir" imedge-hub-rollback.sh usr/sbin/imedge-hub-rollback
  check "$manager: its mode" mode "$dir" usr/sbin/imedge-hub-rollback 755
  for hub_unit in imedge-hub.service imedge-hub-compare.service imedge-hub-compare.timer; do
    check "$manager: the hub's unit $hub_unit" same "$dir" "$hub_unit" "usr/lib/systemd/system/$hub_unit"
    check "$manager: the mode of $hub_unit" mode "$dir" "usr/lib/systemd/system/$hub_unit" 644
  done
  check "$manager: no socket unit of the hub" absent "$dir" usr/lib/systemd/system/imedge-hub.socket
  check "$manager: the hub's tmpfiles entry" same "$dir" imedge-hub.tmpfiles usr/lib/tmpfiles.d/imedge-hub.conf
  check "$manager: that entry created below --dest" logged "$dir" "systemd-tmpfiles --root $dir/dest --create --prefix /run/imedge-hub"
  check "$manager: /run/imedge-hub, mode 0700" mode "$dir" run/imedge-hub 700
  check "$manager: the hub started as imedge-hub" logged_like "$dir" "runuser -u imedge-hub -- sh -c .* $dir/dest/run/imedge-hub/check-install.pid $dir/dest/usr/bin/imedge-hub run --config $dir/dest/etc/imedge-hub/check-install.toml"
  check "$manager: the hub's configuration of the check removed" absent "$dir" etc/imedge-hub/check-install.toml
  check "$manager: the hub's state of the check removed" absent "$dir" var/lib/imedge-hub/inventory.db
  check "$manager: imedge init as imedge" logged "$dir" "runuser -u imedge -- $dir/dest/usr/bin/imedge init --output $dir/dest/var/lib/imedge/check-install.toml"
  check "$manager: the written configuration removed" absent "$dir" var/lib/imedge/check-install.toml
  check "$manager: no daemon-reload without systemd running" not_logged "$dir" "systemctl"
  if [[ "$manager" == dnf ]]; then
    check "dnf: the PHP node's package looked for" logged "$dir" "rpm -q imedge-node"
    check "dnf: the comparison" mode "$dir" usr/bin/imedge-shadow-compare 755
    check "dnf: the rollback" same "$dir" imedge-rollback-php.sh usr/sbin/imedge-rollback-php
  else
    check "$manager: no rpm off the dnf family" not_logged "$dir" "rpm "
    check "$manager: no comparison off the dnf family" absent "$dir" usr/bin/imedge-shadow-compare
    check "$manager: no rollback off the dnf family" absent "$dir" usr/sbin/imedge-rollback-php
  fi
  if [[ "$manager" == apt-get ]]; then
    check "apt-get: no daemon started by a package" mode "$dir" usr/sbin/policy-rc.d 755
  fi
done

# A host of a PHP node: the user and its home exist and keep their mode; systemd runs.
dir="$(new_case php-host dnf)"
touch "$dir/user" "$dir/group"
mkdir -p "$dir/dest/var/lib/imedge" "$dir/dest/run/systemd/system"
chmod 0700 "$dir/dest/var/lib/imedge"
check "a PHP node's host: the check passes" [ "$(run_check "$dir")" = 0 ]
check "a PHP node's host: no new user" no_line_like "$dir" "useradd .* imedge"
check "a PHP node's host: the home untouched" mode "$dir" var/lib/imedge 700
check "a PHP node's host: the home's owner untouched" no_line_like "$dir" "chown .*$dir/dest/var/lib/imedge"
check "a PHP node's host: the directory pki made" mode "$dir" var/lib/imedge/pki 750
check "a PHP node's host: the directory pki made by imedge" logged "$dir" "runuser -u imedge -- install -d -m 0750 $dir/dest/var/lib/imedge/pki"
check "where systemd runs: a daemon-reload" logged "$dir" "systemctl daemon-reload"

# A group imedge without the user, and the user without the group: the missing one is made.
dir="$(new_case group-alone apt-get)"
touch "$dir/group"
check "a group without the user: the check passes" [ "$(run_check "$dir")" = 0 ]
check "a group without the user: the user in that group" logged_like "$dir" 'useradd -r -g imedge -d /var/lib/imedge -s (/usr)?/sbin/nologin imedge'
check "a group without the user: no group made" no_line_like "$dir" "useradd -r -U .* imedge"
dir="$(new_case user-alone zypper)"
touch "$dir/user"
check "a user without the group: the check passes" [ "$(run_check "$dir")" = 0 ]
check "a user without the group: the group" logged "$dir" "groupadd -r imedge"
check "a user without the group: no user made" no_line_like "$dir" "useradd .* imedge"

# A hub host: packaging/install.sh with --web-user alone. Without it no group imedge-web; a group
# that holds the user already is left; the edge's user, a user that does not exist, and a group
# with another member are refused before anything is installed.
dir="$(new_case edge-alone apt-get)"
check "an edge host: install.sh passes" [ "$(run_install "$dir")" = 0 ]
check "an edge host: no group imedge-web" not_logged "$dir" imedge-web
check "an edge host: /run/imedge-edge all the same" mode "$dir" run/imedge-edge 750
dir="$(new_case web-kept dnf)"
touch "$dir/web-user" "$dir/web-group"
echo imedge-check-web > "$dir/web-members"
check "a group that holds the user: install.sh passes" [ "$(run_install "$dir" --web-user imedge-check-web)" = 0 ]
check "a group that holds the user: no group made" not_logged "$dir" groupadd
check "a group that holds the user: no usermod" not_logged "$dir" usermod
dir="$(new_case web-imedge dnf)"
check "the edge's user as the web user: exit 1" [ "$(run_install "$dir" --web-user imedge)" = 1 ]
check "the edge's user as the web user: named" said "$dir" "the edge's user imedge must never be a member of imedge-web"
check "the edge's user as the web user: nothing installed" absent "$dir" usr/bin/imedge
dir="$(new_case web-unknown zypper)"
check "an unknown web user: exit 1" [ "$(run_install "$dir" --web-user imedge-check-web)" = 1 ]
check "an unknown web user: named" said "$dir" "no user imedge-check-web"
dir="$(new_case web-other apt-get)"
touch "$dir/web-user" "$dir/web-group"
echo imedge > "$dir/web-members"
check "a group with another member: exit 1" [ "$(run_install "$dir" --web-user imedge-check-web)" = 1 ]
check "a group with another member: named" said "$dir" "holds the member imedge besides the web server's user"
check "a group with another member: nothing installed" absent "$dir" usr/bin/imedge
dir="$(new_case web-user-missing apt-get)"
check "--web-user without a value: exit 2" [ "$(run_install "$dir" --web-user)" = 2 ]

# The operator's socket unit of the hub's local socket, by the values systemd takes: none is
# checked where none is installed; one with the owner, the group, and the mode of §5 passes, with
# the mode written 660 too; a group imedge, whose member the edge's user is, or a mode open to
# every user fails, also by a later line or a drop-in; a drop-in of /etc hides one of the same
# name in /usr/lib; where systemd runs, systemctl show decides.
dir="$(new_case hub-unit-none dnf)"
check "no hub socket unit: the check passes" [ "$(run_check "$dir")" = 0 ]
check "no hub socket unit: said" said "$dir" "none installed"
check "no hub socket unit: the check says so by its key" keyed "$dir" install/check:passed
# hub_unit <case> <group> <mode> [more lines] — an operator's unit in <case>'s /etc.
hub_unit() {
  mkdir -p "$1/dest/etc/systemd/system"
  printf '[Socket]\nListenStream=/run/imedge/node.sock\nFileDescriptorName=compat\nSocketUser=imedge-hub\nSocketGroup=%s\nSocketMode = %s\n%s' \
    "$2" "$3" "${4:-}" > "$1/dest/etc/systemd/system/imedge-hub.socket"
}
# drop_in <case> <directory below dest> <name> <lines>
drop_in() {
  mkdir -p "$1/dest/$2/imedge-hub.socket.d"
  printf '[Socket]\n%s' "$4" > "$1/dest/$2/imedge-hub.socket.d/$3"
}
dir="$(new_case hub-unit apt-get)"
hub_unit "$dir" imedge-web 0660
check "a hub socket unit of §5: the check passes" [ "$(run_check "$dir")" = 0 ]
check "a hub socket unit of §5: read from its files" said "$dir" "and its drop-ins"
dir="$(new_case hub-unit-660 dnf)"
hub_unit "$dir" imedge-web 660
check "a hub socket unit with SocketMode=660: the check passes" [ "$(run_check "$dir")" = 0 ]
dir="$(new_case hub-unit-group zypper)"
hub_unit "$dir" imedge 0660
check "a hub socket unit in the group imedge: exit 1" [ "$(run_check "$dir")" = 1 ]
check "a hub socket unit in the group imedge: named" said "$dir" "takes SocketGroup='imedge', not imedge-web"
check "a hub socket unit in the group imedge: its key" keyed "$dir" "install/hub-socket:setting @ SocketGroup @ imedge"
dir="$(new_case hub-unit-mode dnf)"
hub_unit "$dir" imedge-web 0666
check "a hub socket unit open to every user: exit 1" [ "$(run_check "$dir")" = 1 ]
check "a hub socket unit open to every user: named" said "$dir" "takes SocketMode=0666, not 0660"
check "a hub socket unit open to every user: its key" keyed "$dir" "install/hub-socket:mode @ 0666"
dir="$(new_case hub-unit-later apt-get)"
hub_unit "$dir" imedge-web 0660 $'SocketGroup=imedge\n'
check "a later line of the group imedge: exit 1" [ "$(run_check "$dir")" = 1 ]
check "a later line of the group imedge: its key" keyed "$dir" "install/hub-socket:setting @ SocketGroup @ imedge"
dir="$(new_case hub-unit-dropin dnf)"
hub_unit "$dir" imedge-web 0660
drop_in "$dir" etc/systemd/system override.conf $'SocketGroup=imedge\n'
check "a drop-in of the group imedge: exit 1" [ "$(run_check "$dir")" = 1 ]
check "a drop-in of the group imedge: its key" keyed "$dir" "install/hub-socket:setting @ SocketGroup @ imedge"
dir="$(new_case hub-unit-dropin-fixes zypper)"
hub_unit "$dir" imedge 0666
drop_in "$dir" usr/lib/systemd/system 10-socket.conf $'SocketGroup=imedge-web\n'
drop_in "$dir" etc/systemd/system 20-mode.conf $'SocketMode=0660\n'
check "drop-ins that set §5 over the unit: the check passes" [ "$(run_check "$dir")" = 0 ]
dir="$(new_case hub-unit-dropin-hidden apt-get)"
hub_unit "$dir" imedge-web 0660
drop_in "$dir" usr/lib/systemd/system override.conf $'SocketGroup=imedge\n'
drop_in "$dir" etc/systemd/system override.conf $'SocketUser=imedge-hub\n'
check "a drop-in of /etc hides one of /usr/lib: the check passes" [ "$(run_check "$dir")" = 0 ]
dir="$(new_case hub-unit-listen dnf)"
hub_unit "$dir" imedge-web 0660 $'ListenStream=@imedge\n'
check "a second ListenStream: exit 1" [ "$(run_check "$dir")" = 1 ]
check "a second ListenStream: its key" keyed "$dir" "install/hub-socket:listen @ @imedge"
dir="$(new_case hub-unit-listen-reset zypper)"
hub_unit "$dir" imedge-web 0660 $'ListenStream=\nListenStream=/run/imedge/node.sock\n'
check "a ListenStream list emptied and set again: the check passes" [ "$(run_check "$dir")" = 0 ]
dir="$(new_case hub-unit-systemd dnf)"
hub_unit "$dir" imedge 0666
mkdir -p "$dir/dest/run/systemd/system"
stand_in "$dir/bin" systemctl 'case "$*" in show*) printf "Listen=/run/imedge/node.sock (Stream)\nFileDescriptorName=compat\nSocketUser=imedge-hub\nSocketGroup=imedge-web\nSocketMode=0660\n" ;; esac'
check "where systemd runs, systemctl show decides: the check passes" [ "$(run_check "$dir")" = 0 ]
check "where systemd runs: systemctl show asked" logged_like "$dir" 'systemctl show imedge-hub.socket .*-p SocketGroup.*'
dir="$(new_case hub-unit-systemd-group apt-get)"
hub_unit "$dir" imedge-web 0660
mkdir -p "$dir/dest/run/systemd/system"
stand_in "$dir/bin" systemctl 'case "$*" in show*) printf "Listen=/run/imedge/node.sock (Stream)\nFileDescriptorName=compat\nSocketUser=imedge-hub\nSocketGroup=imedge\nSocketMode=0660\n" ;; esac'
check "systemctl show of the group imedge: exit 1" [ "$(run_check "$dir")" = 1 ]
check "systemctl show of the group imedge: its key" keyed "$dir" "install/hub-socket:setting @ SocketGroup @ imedge"

# The hub of a hub host: a socket unit of the hub that the installation ships, or a link that
# enables one without an operator's unit, fails; a hub that binds no admin socket fails and is
# named; a unit of the hub that runs it as another user fails.
dir="$(new_case hub-shipped-socket dnf)"
mkdir -p "$dir/dest/usr/lib/systemd/system"
printf '[Socket]\nListenStream=/run/imedge/node.sock\nFileDescriptorName=compat\nSocketUser=imedge-hub\nSocketGroup=imedge-web\nSocketMode=0660\n' \
  > "$dir/dest/usr/lib/systemd/system/imedge-hub.socket"
check "a shipped socket unit of the hub: exit 1" [ "$(run_check "$dir")" = 1 ]
check "a shipped socket unit of the hub: named" said "$dir" "the installation ships imedge-hub.socket"
check "a shipped socket unit of the hub: its key" keyed "$dir" "install/hub-socket:shipped @ imedge-hub.socket"
dir="$(new_case hub-enabled-socket apt-get)"
mkdir -p "$dir/dest/etc/systemd/system/sockets.target.wants"
touch "$dir/dest/etc/systemd/system/sockets.target.wants/imedge-hub.socket"
check "an enabled socket unit of the hub without a unit: exit 1" [ "$(run_check "$dir")" = 1 ]
check "an enabled socket unit of the hub without a unit: named" said "$dir" "imedge-hub.socket is enabled"
check "an enabled socket unit of the hub without a unit: its key" keyed "$dir" "install/hub-socket:enabled @ imedge-hub.socket"
dir="$(new_case hub-before-hub apt-get)"
mkdir -p "$dir/dest/usr/bin" && touch "$dir/dest/usr/bin/imedge-hub"
check "a hub's program after an install without --hub: exit 1" [ "$(run_check "$dir")" = 1 ]
check "a hub's program after an install without --hub: named" said "$dir" "without --hub installed /usr/bin/imedge-hub"
check "a hub's program after an install without --hub: its key" keyed "$dir" "install/edge-only:file @ /usr/bin/imedge-hub"
dir="$(new_case hub-no-admin zypper)"
stand_in "$dir/release" imedge-hub 'case "$1" in --version) echo "imedge-hub 0.1.0" ;; run) echo "the hub refuses" >&2; exit 1 ;; esac'
check "a hub that binds no admin socket: exit 1" [ "$(run_check "$dir")" = 1 ]
check "a hub that binds no admin socket: its key" keyed "$dir" install/hub-run:bind
check "a hub that binds no admin socket: its log after the key" said "$dir" "  the hub refuses"
dir="$(new_case hub-no-mysql dnf)"
stand_in "$dir/release" imedge-hub 'case "$1" in --version) echo "imedge-hub 0.1.0" ;; compare) echo "needs imedge-hub built with the Cargo feature mysql" >&2; exit 1 ;; esac'
check "a hub without the feature mysql: exit 1" [ "$(run_check "$dir")" = 1 ]
check "a hub without the feature mysql: named" said "$dir" "not the build with the feature mysql"
check "a hub without the feature mysql: its key" keyed "$dir" install/hub-build:mysql
check "a hub without the feature mysql: the hub's answer after the key" said "$dir" "  needs imedge-hub built"

# packaging/install.sh alone, which applies its sysctl file, with each range it may meet.
dir="$(new_case range-empty apt-get)"
check "an empty range: install.sh passes" [ "$(run_install "$dir")" = 0 ]
check "an empty range: the gid alone" ping_range "$dir" "990 990"
check "an empty range: the file applied" logged "$dir" "sysctl -p $dir/dest/$PING_CONF"
dir="$(new_case range-covers dnf)"
echo "0 2147483647" > "$dir/range"
check "a range that admits the gid: install.sh passes" [ "$(run_install "$dir")" = 0 ]
check "a range that admits the gid: no sysctl file" absent "$dir" "$PING_CONF"
check "a range that admits the gid: nothing applied" not_logged "$dir" "sysctl -p"
check "a range that admits the gid: said" said "$dir" "admits the group imedge (990)"
dir="$(new_case range-below zypper)"
echo "0 0" > "$dir/range"
check "a range below the gid: install.sh passes" [ "$(run_install "$dir")" = 0 ]
check "a range below the gid: widened up to it, root's group kept" ping_range "$dir" "0 990"
check "a range below the gid: the file applied" logged "$dir" "sysctl -p $dir/dest/$PING_CONF"
dir="$(new_case range-above apt-get)"
echo "1000 2000" > "$dir/range"
check "a range above the gid: install.sh passes" [ "$(run_install "$dir")" = 0 ]
check "a range above the gid: widened down to it" ping_range "$dir" "990 2000"
# The real sysctl -n separates the numbers of the range by a tab, not a blank.
dir="$(new_case range-empty-tab apt-get)"
printf '1\t0\n' > "$dir/range"
check "an empty range with a tab: install.sh passes" [ "$(run_install "$dir")" = 0 ]
check "an empty range with a tab: the gid alone" ping_range "$dir" "990 990"
dir="$(new_case range-covers-tab dnf)"
printf '0\t2147483647\n' > "$dir/range"
check "a range with a tab that admits the gid: install.sh passes" [ "$(run_install "$dir")" = 0 ]
check "a range with a tab that admits the gid: no sysctl file" absent "$dir" "$PING_CONF"
dir="$(new_case range-below-tab zypper)"
printf '0\t0\n' > "$dir/range"
check "a range with a tab below the gid: install.sh passes" [ "$(run_install "$dir")" = 0 ]
check "a range with a tab below the gid: widened up to it" ping_range "$dir" "0 990"
dir="$(new_case range-above-tab apt-get)"
printf '1000\t2000\n' > "$dir/range"
check "a range with a tab above the gid: install.sh passes" [ "$(run_install "$dir")" = 0 ]
check "a range with a tab above the gid: widened down to it" ping_range "$dir" "990 2000"
dir="$(new_case range-garbled apt-get)"
echo "x" > "$dir/range"
check "a range that is no two numbers: install.sh fails" [ "$(run_install "$dir")" = 1 ]
check "a range that is no two numbers: named" said "$dir" "not two numbers"

# Without --in-container or --image the check changes nothing.
dir="$(new_case skipped dnf)"
CASE="$dir" PATH="$dir/bin" "$dir/bin/bash" "$CHECK" > "$dir/out" 2>&1
check "without --in-container: exit 0" [ $? = 0 ]
check "without --in-container: it says it skipped" said "$dir" "skipped"
check "without --in-container: its key" keyed "$dir" install/check:skipped
check "without --in-container: nothing runs" [ ! -e "$dir/log" ]
CASE="$dir" PATH="$dir/bin" "$dir/bin/bash" "$CHECK" --verbose > "$dir/out" 2>&1
check "an unknown argument: exit 2" [ $? = 2 ]
CASE="$dir" PATH="$dir/bin" "$dir/bin/bash" "$CHECK" --image > "$dir/out" 2>&1
check "--image without a value: exit 2" [ $? = 2 ]

# --image: the container of the install job.
dir="$(new_case image dnf)"
CASE="$dir" PATH="$dir/bin" "$dir/bin/bash" "$CHECK" --image debian:12 --release "$dir/release" > "$dir/out" 2>&1
check "--image: exit 0" [ $? = 0 ]
check "--image: its key" keyed "$dir" "install/image:passed @ debian:12"
check "--image: the container" logged "$dir" "docker run --rm --sysctl net.ipv4.ping_group_range=1 0 -v $ROOT:/src:ro -v $dir/release:/release:ro -w /src debian:12 bash scripts/check-install.sh --in-container --release /release"
check "--image: nothing installed on the runner" not_logged "$dir" "dnf"
stand_in "$dir/bin" docker 'exit 1'
CASE="$dir" PATH="$dir/bin" "$dir/bin/bash" "$CHECK" --image debian:12 --release "$dir/release" > "$dir/out" 2>&1
check "--image: a failed container fails" [ $? = 1 ]
check "--image: a failed container, its key" keyed "$dir" "install/image:failed @ debian:12"

# The failures.
dir="$(new_case php-package dnf)"
stand_in "$dir/bin" rpm 'exit 0'
check "the PHP node's package installed: exit 1" [ "$(run_check "$dir")" = 1 ]
check "the PHP node's package installed: named" said "$dir" "the PHP node's package imedge-node is installed"
check "the PHP node's package installed: the check's key" keyed "$dir" install/script:edge
check "the PHP node's package installed: no package installed" not_logged "$dir" "dnf -y install rrdtool"
check "the PHP node's package installed: nothing installed" absent "$dir" usr/bin/imedge

# The PHP hub's host: imedge-node installed, its user, home, program, unit, and tmpfiles entry in
# place, systemd running. install.sh --hub installs the hub alone and leaves the PHP node's files as
# they are and writes none of the edge's; without --hub it refuses as before.
# php_hub_host <case> — the PHP node's package and files in <case>.
php_hub_host() {
  stand_in "$1/bin" rpm 'case "$*" in "-q imedge-node") exit 0 ;; esac; exit 1'
  touch "$1/user" "$1/group" "$1/web-user"
  mkdir -p "$1/dest/var/lib/imedge" "$1/dest/usr/bin" "$1/dest/usr/lib/systemd/system" \
    "$1/dest/usr/lib/tmpfiles.d" "$1/dest/run/systemd/system"
  chmod 0700 "$1/dest/var/lib/imedge"
  for file in "${PHP_FILES[@]}"; do
    printf 'the PHP node: %s\n' "$file" > "$1/dest/$file"
  done
  php_files "$1" > "$1/php-files"
}
# php_files <case> — the path, mode, and content of each of the PHP node's files, and its home.
php_files() {
  (cd "$1/dest" && stat -c '%n %a' "${PHP_FILES[@]}" var/lib/imedge && sha256sum "${PHP_FILES[@]}")
}
PHP_FILES=(usr/bin/imedge usr/bin/imedge-worker usr/lib/systemd/system/imedge.service usr/lib/tmpfiles.d/imedge.conf)
# The edge's files, of steps 2 to 7 of install.sh, none of which the hub alone writes.
EDGE_FILES=(var/lib/imedge/pki etc/imedge usr/bin/imedge-shadow-compare usr/sbin/imedge-rollback-php
  usr/lib/systemd/system/imedge-traps.socket usr/lib/tmpfiles.d/imedge-edge.conf run/imedge
  run/imedge-edge "$PING_CONF")
# shellcheck disable=SC2317,SC2329 # run by check
php_untouched() { [[ "$(php_files "$1")" == "$(< "$1/php-files")" ]]; }
dir="$(new_case php-hub dnf)"
php_hub_host "$dir"
check "the PHP hub's host, --hub: install.sh passes" [ "$(run_install "$dir" --hub --web-user imedge-check-web)" = 0 ]
check "the PHP hub's host, --hub: the hub alone, said" said "$dir" "the hub alone, beside the PHP hub"
check "the PHP hub's host, --hub: the PHP node's package looked for" logged "$dir" "rpm -q imedge-node"
check "the PHP hub's host, --hub: rrdtool and rrdcached" logged "$dir" "dnf -y install rrdtool"
check "the PHP hub's host, --hub: the PHP node's files untouched" php_untouched "$dir"
check "the PHP hub's host, --hub: no user imedge made" no_line_like "$dir" "useradd .* imedge"
check "the PHP hub's host, --hub: no group imedge made" no_line_like "$dir" "groupadd -r imedge"
check "the PHP hub's host, --hub: nothing given to imedge" no_line_like "$dir" "chown imedge:.*"
check "the PHP hub's host, --hub: nothing run as imedge" not_logged "$dir" "runuser -u imedge "
for file in "${EDGE_FILES[@]}"; do
  check "the PHP hub's host, --hub: no edge file /$file" absent "$dir" "$file"
done
check "the PHP hub's host, --hub: no tmpfiles entry of the edge applied" no_line_like "$dir" "systemd-tmpfiles .*--prefix /run/imedge(-edge)?"
check "the PHP hub's host, --hub: no sysctl" not_logged "$dir" "sysctl"
check "the PHP hub's host, --hub: the licence" copied "$dir" LICENSE usr/share/doc/imedge/LICENSE
check "the PHP hub's host, --hub: the third-party notices" copied "$dir" THIRD-PARTY-NOTICES.md usr/share/doc/imedge/THIRD-PARTY-NOTICES.md
check "the PHP hub's host, --hub: the hub's service user" logged_like "$dir" 'useradd -r -U -d /var/lib/imedge-hub -s (/usr)?/sbin/nologin imedge-hub'
check "the PHP hub's host, --hub: the hub's home, mode 0700" mode "$dir" var/lib/imedge-hub 700
check "the PHP hub's host, --hub: the hub's home given to it" logged "$dir" "chown imedge-hub:imedge-hub $dir/dest/var/lib/imedge-hub"
check "the PHP hub's host, --hub: /etc/imedge-hub, mode 0750" mode "$dir" etc/imedge-hub 750
check "the PHP hub's host, --hub: /etc/imedge-hub of the group imedge-hub" logged "$dir" "chown root:imedge-hub $dir/dest/etc/imedge-hub"
check "the PHP hub's host, --hub: the hub's program" mode "$dir" usr/bin/imedge-hub 755
check "the PHP hub's host, --hub: the hub's rollback" same "$dir" imedge-hub-rollback.sh usr/sbin/imedge-hub-rollback
for hub_unit in imedge-hub.service imedge-hub-compare.service imedge-hub-compare.timer; do
  check "the PHP hub's host, --hub: the hub's unit $hub_unit" same "$dir" "$hub_unit" "usr/lib/systemd/system/$hub_unit"
done
check "the PHP hub's host, --hub: no socket unit of the hub" absent "$dir" usr/lib/systemd/system/imedge-hub.socket
check "the PHP hub's host, --hub: the hub's tmpfiles entry" same "$dir" imedge-hub.tmpfiles usr/lib/tmpfiles.d/imedge-hub.conf
check "the PHP hub's host, --hub: that entry applied" logged "$dir" "systemd-tmpfiles --root $dir/dest --create --prefix /run/imedge-hub"
check "the PHP hub's host, --hub: /run/imedge-hub, mode 0700" mode "$dir" run/imedge-hub 700
check "the PHP hub's host, --hub: a daemon-reload" logged "$dir" "systemctl daemon-reload"
check "the PHP hub's host, --hub: the group imedge-web" logged "$dir" "groupadd -r imedge-web"
check "the PHP hub's host, --hub: the web server's user in it" logged "$dir" "usermod -a -G imedge-web imedge-check-web"
check "the PHP hub's host, --hub: the edge not said installed" not_said "$dir" "the node is installed"
check "the PHP hub's host, --hub: the hub said installed" said "$dir" "the hub is installed"
# The edge's release binaries are not needed there.
dir="$(new_case php-hub-no-edge dnf)"
php_hub_host "$dir"
rm "$dir/release/imedge" "$dir/release/imedge-shadow-compare"
check "the PHP hub's host, --hub, no edge binaries: install.sh passes" [ "$(run_install "$dir" --hub)" = 0 ]
check "the PHP hub's host, --hub, no edge binaries: the hub's program" mode "$dir" usr/bin/imedge-hub 755
check "the PHP hub's host, --hub, no edge binaries: the PHP node's files untouched" php_untouched "$dir"
# Without --hub the refusal stays, before anything is installed.
dir="$(new_case php-hub-no-flag dnf)"
php_hub_host "$dir"
check "the PHP hub's host without --hub: exit 1" [ "$(run_install "$dir" --web-user imedge-check-web)" = 1 ]
check "the PHP hub's host without --hub: named" said "$dir" "the PHP node's package imedge-node is installed"
check "the PHP hub's host without --hub: no package installed" not_logged "$dir" "dnf -y install rrdtool"
check "the PHP hub's host without --hub: the PHP node's files untouched" php_untouched "$dir"
for file in "${EDGE_FILES[@]}" usr/share/doc/imedge/LICENSE usr/bin/imedge-hub var/lib/imedge-hub; do
  check "the PHP hub's host without --hub: nothing at /$file" absent "$dir" "$file"
done
check "the PHP hub's host without --hub: no user made" not_logged "$dir" "useradd"
check "the PHP hub's host without --hub: no group imedge-web made" not_logged "$dir" "groupadd"
check "the PHP hub's host without --hub: no member added" not_logged "$dir" "usermod"

dir="$(new_case no-manager dnf)"
rm "$dir/bin/dnf"
check "no package manager: exit 1" [ "$(run_check "$dir")" = 1 ]
check "no package manager: named" said "$dir" "found neither dnf, apt-get, nor zypper"
check "no package manager: its key" keyed "$dir" install/prerequisites:manager

dir="$(new_case no-rrdcached zypper)"
stand_in "$dir/bin" zypper 'case "$*" in *rrdtool*) printf "#!/bin/sh\n" > "$CASE/bin/rrdtool"; chmod 0755 "$CASE/bin/rrdtool" ;; esac'
check "a package without rrdcached: exit 1" [ "$(run_check "$dir")" = 1 ]
check "a package without rrdcached: named" said "$dir" "the packages of zypper put no rrdcached on the PATH"
check "a package without rrdcached: the check's key" keyed "$dir" install/script:edge
check "a package without rrdcached: nothing installed" absent "$dir" usr/bin/imedge

dir="$(new_case unit-refused apt-get)"
stand_in "$dir/bin" systemd-analyze 'exit 1'
check "a unit systemd-analyze refuses: exit 1" [ "$(run_check "$dir")" = 1 ]
check "a unit systemd-analyze refuses: named" said "$dir" "systemd-analyze verify refuses the unit"
check "a unit systemd-analyze refuses: its key" keyed "$dir" "install/units:refused @ imedge.service"

dir="$(new_case tmpfiles-refused apt-get)"
stand_in "$dir/bin" systemd-tmpfiles 'exit 65'
check "an entry systemd-tmpfiles refuses: exit 1" [ "$(run_check "$dir")" = 1 ]
check "an entry systemd-tmpfiles refuses: named" said "$dir" "packaging/install.sh without --hub failed"
check "an entry systemd-tmpfiles refuses: its key" keyed "$dir" install/script:edge

# A directory pki that exists stays as it is, and the check refuses it where the service user
# cannot write to it, as one of mode 0700 here; that it is the service user's, the stat of the
# check decides in the container, since every file of a case is the case's user's.
dir="$(new_case pki-kept apt-get)"
mkdir -p "$dir/dest/var/lib/imedge/pki"
chmod 0700 "$dir/dest/var/lib/imedge/pki"
check "a directory pki of mode 0700: exit 1" [ "$(run_check "$dir")" = 1 ]
check "a directory pki of mode 0700: named" said "$dir" "/var/lib/imedge/pki has the owner and mode"
check "a directory pki of mode 0700: its key" keyed "$dir" "install/directories:mode @ /var/lib/imedge/pki"
check "a directory pki of mode 0700: kept" mode "$dir" var/lib/imedge/pki 700
check "a directory pki of mode 0700: not made again" not_logged "$dir" "runuser -u imedge -- install -d -m 0750 $dir/dest/var/lib/imedge/pki"

# The home is imedge's, which could put a link in place of pki while install.sh runs as root: a
# link there, to a directory or to nothing, is refused and nothing is made or given through it.
for target in directory nothing; do
  dir="$(new_case "pki-link-$target" dnf)"
  mkdir -p "$dir/dest/var/lib/imedge"
  [[ "$target" == directory ]] && mkdir -m 0700 "$dir/elsewhere"
  ln -s "$dir/elsewhere" "$dir/dest/var/lib/imedge/pki"
  check "a pki that links to $target: exit 1" [ "$(run_install "$dir")" = 1 ]
  check "a pki that links to $target: named" said "$dir" "/var/lib/imedge/pki is a symbolic link"
  check "a pki that links to $target: nothing made through it" not_logged "$dir" "runuser -u imedge -- install -d -m 0750 $dir/dest/var/lib/imedge/pki"
  check "a pki that links to $target: nothing given through it" no_line_like "$dir" "chown .*pki"
  check "a pki that links to $target: nothing installed after it" absent "$dir" usr/bin/imedge
done
elsewhere_mode="$(stat -c %a "$work/pki-link-directory/elsewhere")"
check "a pki that links to a directory: its mode untouched" [ "$elsewhere_mode" = 700 ]
check "a pki that links to nothing: nothing made there" [ ! -e "$work/pki-link-nothing/elsewhere" ]

dir="$(new_case init-fails dnf)"
# runuser fails for the init alone, since install.sh makes pki through it too.
stand_in "$dir/bin" runuser 'case "$*" in *" init "*) exit 1 ;; esac; shift 3; exec "$@"'
check "an imedge init that fails: exit 1" [ "$(run_check "$dir")" = 1 ]
check "an imedge init that fails: named" said "$dir" "imedge init as the service user failed"
check "an imedge init that fails: its key" keyed "$dir" install/init:failed

summary "Install check self-test"
