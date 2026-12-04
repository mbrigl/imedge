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
# sysctl file that admits the group; a host of a PHP node, whose user and home exist and stay as
# they are; a group imedge without the user, and the user without the group; the daemon-reload
# where systemd runs; packaging/install.sh alone with the ranges it meets, empty, covering the gid,
# and leaving it out below or above, each also with the tab between its numbers that the real
# sysctl -n prints, and the sysctl file it then applies; a check that skips
# itself without --in-container or --image; the container that --image starts; and the failures:
# the PHP node's package still installed, no package manager, a package without rrdcached, a unit
# that systemd-analyze refuses, a tmpfiles entry that systemd-tmpfiles refuses, and an imedge
# init that fails. Whether the real distributions accept the installation, the install job of CI
# decides.
#
# Inputs: scripts/check-install.sh packaging/install.sh packaging/imedge.service packaging/imedge-traps.socket packaging/imedge.tmpfiles packaging/imedge-rollback-php.sh LICENSE THIRD-PARTY-NOTICES.md scripts/lib/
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
SYSTEM=(bash sh env cat chmod cut dirname grep install mkdir printf rm sed stat touch uname)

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
  stand_in "$dir/bin" useradd 'touch "$CASE/user"; case "$*" in *-U*) touch "$CASE/group" ;; esac'
  stand_in "$dir/bin" groupadd 'touch "$CASE/group"'
  stand_in "$dir/bin" getent '[ "$1 $2" = "group imedge" ] && [ -e "$CASE/group" ] || exit 2; echo imedge:x:990:'
  stand_in "$dir/bin" sysctl '[ "$1" = -n ] && cat "$CASE/range"; exit 0'
  echo "1 0" > "$dir/range"
  # id imedge: whether the user exists; id -u imedge: the uid of this user, which owns what the
  # case makes.
  printf '#!/bin/sh\n[ -e "$CASE/user" ] || exit 1\n[ "$1" = -u ] && exec %s -u\nexit 0\n' \
    "$(command -v id)" > "$dir/bin/id"
  chmod 0755 "$dir/bin/id"
  stand_in "$dir/bin" chown ''
  stand_in "$dir/bin" systemd-tmpfiles 'mkdir -p "$CASE/dest/run/imedge" && chmod 0755 "$CASE/dest/run/imedge"'
  stand_in "$dir/bin" systemd-analyze ''
  stand_in "$dir/bin" systemctl ''
  stand_in "$dir/bin" runuser '[ "$1 $2 $3" = "-u imedge --" ] || exit 1; shift 3; exec "$@"'
  stand_in "$dir/bin" docker ''
  stand_in "$dir/release" imedge \
    'case "$1" in --version) echo "imedge 0.1.0" ;; init) printf "[node]\nuuid = \"x\"\n" > "$3" ;; esac'
  stand_in "$dir/release" imedge-shadow-compare ''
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
said() { grep -qF -- "$2" "$1/out"; }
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
  check "$manager: the prerequisites of a container" logged "$dir" "${prerequisites[$manager]}"
  check "$manager: rrdtool and rrdcached" logged "$dir" "${packages[$manager]}"
  check "$manager: the service user" logged_like "$dir" "$NEW_USER"
  check "$manager: no group of its own" not_logged "$dir" groupadd
  check "$manager: its home, mode 0750" mode "$dir" var/lib/imedge 750
  check "$manager: the home given to it" logged "$dir" "chown imedge:imedge $dir/dest/var/lib/imedge"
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
  check "$manager: the empty range widened to the group" ping_range "$dir" "990 990"
  check "$manager: the sysctl file's mode" mode "$dir" "$PING_CONF" 644
  check "$manager: the sysctl file not applied in a container" not_logged "$dir" "sysctl -p"
  check "$manager: the units verified" logged "$dir" "systemd-analyze verify $dir/dest/usr/lib/systemd/system/imedge.service $dir/dest/usr/lib/systemd/system/imedge-traps.socket"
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
check "a PHP node's host: no new user" not_logged "$dir" useradd
check "a PHP node's host: the home untouched" mode "$dir" var/lib/imedge 700
check "a PHP node's host: the home's owner untouched" not_logged "$dir" chown
check "where systemd runs: a daemon-reload" logged "$dir" "systemctl daemon-reload"

# A group imedge without the user, and the user without the group: the missing one is made.
dir="$(new_case group-alone apt-get)"
touch "$dir/group"
check "a group without the user: the check passes" [ "$(run_check "$dir")" = 0 ]
check "a group without the user: the user in that group" logged_like "$dir" 'useradd -r -g imedge -d /var/lib/imedge -s (/usr)?/sbin/nologin imedge'
check "a group without the user: no group made" not_logged "$dir" "-U"
dir="$(new_case user-alone zypper)"
touch "$dir/user"
check "a user without the group: the check passes" [ "$(run_check "$dir")" = 0 ]
check "a user without the group: the group" logged "$dir" "groupadd -r imedge"
check "a user without the group: no user made" not_logged "$dir" useradd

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
check "without --in-container: nothing runs" [ ! -e "$dir/log" ]
CASE="$dir" PATH="$dir/bin" "$dir/bin/bash" "$CHECK" --verbose > "$dir/out" 2>&1
check "an unknown argument: exit 2" [ $? = 2 ]
CASE="$dir" PATH="$dir/bin" "$dir/bin/bash" "$CHECK" --image > "$dir/out" 2>&1
check "--image without a value: exit 2" [ $? = 2 ]

# --image: the container of the install job.
dir="$(new_case image dnf)"
CASE="$dir" PATH="$dir/bin" "$dir/bin/bash" "$CHECK" --image debian:12 --release "$dir/release" > "$dir/out" 2>&1
check "--image: exit 0" [ $? = 0 ]
check "--image: the container" logged "$dir" "docker run --rm --sysctl net.ipv4.ping_group_range=1 0 -v $ROOT:/src:ro -v $dir/release:/release:ro -w /src debian:12 bash scripts/check-install.sh --in-container --release /release"
check "--image: nothing installed on the runner" not_logged "$dir" "dnf"
stand_in "$dir/bin" docker 'exit 1'
CASE="$dir" PATH="$dir/bin" "$dir/bin/bash" "$CHECK" --image debian:12 --release "$dir/release" > "$dir/out" 2>&1
check "--image: a failed container fails" [ $? = 1 ]

# The failures.
dir="$(new_case php-package dnf)"
stand_in "$dir/bin" rpm 'exit 0'
check "the PHP node's package installed: exit 1" [ "$(run_check "$dir")" = 1 ]
check "the PHP node's package installed: named" said "$dir" "the PHP node's package imedge-node is installed"
check "the PHP node's package installed: no package installed" not_logged "$dir" "dnf -y install rrdtool"
check "the PHP node's package installed: nothing installed" absent "$dir" usr/bin/imedge

dir="$(new_case no-manager dnf)"
rm "$dir/bin/dnf"
check "no package manager: exit 1" [ "$(run_check "$dir")" = 1 ]
check "no package manager: named" said "$dir" "found neither dnf, apt-get, nor zypper"

dir="$(new_case no-rrdcached zypper)"
stand_in "$dir/bin" zypper 'case "$*" in *rrdtool*) printf "#!/bin/sh\n" > "$CASE/bin/rrdtool"; chmod 0755 "$CASE/bin/rrdtool" ;; esac'
check "a package without rrdcached: exit 1" [ "$(run_check "$dir")" = 1 ]
check "a package without rrdcached: named" said "$dir" "the packages of zypper put no rrdcached on the PATH"
check "a package without rrdcached: nothing installed" absent "$dir" usr/bin/imedge

dir="$(new_case unit-refused apt-get)"
stand_in "$dir/bin" systemd-analyze 'exit 1'
check "a unit systemd-analyze refuses: exit 1" [ "$(run_check "$dir")" = 1 ]
check "a unit systemd-analyze refuses: named" said "$dir" "systemd-analyze verify refuses the unit"

dir="$(new_case tmpfiles-refused apt-get)"
stand_in "$dir/bin" systemd-tmpfiles 'exit 65'
check "an entry systemd-tmpfiles refuses: exit 1" [ "$(run_check "$dir")" = 1 ]
check "an entry systemd-tmpfiles refuses: named" said "$dir" "packaging/install.sh failed"

dir="$(new_case init-fails dnf)"
stand_in "$dir/bin" runuser 'exit 1'
check "an imedge init that fails: exit 1" [ "$(run_check "$dir")" = 1 ]
check "an imedge init that fails: named" said "$dir" "imedge init as the service user failed"

summary "Install check self-test"
