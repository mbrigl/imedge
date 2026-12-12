#!/usr/bin/env bash
#
# The check of the installation: packaging/install.sh, the installation of the README's
# "Installing the node", run in a throwaway container of a distribution the specification names,
# with the release binary, and the node checked there:
#   1. the container gets what a host has and its image may lack: systemd, util-linux (runuser),
#      the tools of useradd, and procps (sysctl), from the distribution's packages; on Debian and
#      Ubuntu a policy-rc.d keeps the packages from starting daemons;
#   2. packaging/install.sh runs and succeeds, first as on an edge host, without --hub, which
#      installs no part of the hub, then again as on a hub host, with --hub; the tmpfiles entries
#      with it, whose 'systemd-tmpfiles --create' fails on an entry systemd refuses; with
#      --no-sysctl-apply, since the container's /proc/sys is read-only, and with --web-user
#      imedge-check-web, a system user the check makes first as the web server's user;
#   3. 'systemd-analyze verify' accepts the unit, its hardening included, and the socket unit
#      imedge-traps.socket; the unit grants no capability, and the socket unit passes the trap
#      port to it;
#   4. /run/imedge is a directory of the service user imedge, mode 0755, and
#      /usr/lib/tmpfiles.d/imedge.conf holds its entry alone; /run/imedge-edge, of the entry
#      /usr/lib/tmpfiles.d/imedge-edge.conf, is a directory of imedge, mode 0750
#      (API-mysql-hub-serves-local-socket §5, §6); /var/lib/imedge/pki is a directory of imedge,
#      mode 0750, into which the node renews its certificate of the hub link
#      (API-node-renews-over-hub-link);
#   5. net.ipv4.ping_group_range admits the gid of the group imedge: the range of
#      /etc/sysctl.d/60-imedge-ping.conf where install.sh wrote it, the kernel's otherwise; the
#      container starts with the empty range '1 0' of Debian and Ubuntu, so that install.sh
#      writes the file on each distribution;
#   6. 'imedge --version' runs;
#   7. 'imedge init' as the service user writes a configuration, into its home;
#   8. the licence and the third-party notices lie beside the programs, in /usr/share/doc/imedge,
#      as the repository holds them, mode 0644;
#   9. the group imedge-web exists and holds the web server's user alone, and so not the edge's
#      user imedge (API-mysql-hub-serves-local-socket §5);
#  10. where the operator installed the socket unit imedge-hub.socket, in /etc, /run, or
#      /usr/lib of systemd/system, the values systemd takes (systemctl show where systemd runs,
#      else the unit and its drop-ins, the last assignment winning) pass /run/imedge/node.sock
#      alone as compat, owned by imedge-hub:imedge-web with mode 0660, and a socket at that path
#      has that owner and mode (API-mysql-hub-serves-local-socket §5); the hub's package ships no
#      such unit yet;
#  11. the hub of a hub host, installed by --hub (API-mysql-hub-serves-local-socket §1, §4, §7):
#      the service user imedge-hub, its home /var/lib/imedge-hub and /run/imedge-hub of its
#      tmpfiles entry, both of imedge-hub with mode 0700, and /etc/imedge-hub of root and the
#      group imedge-hub with mode 0750; 'imedge-hub --version' runs, and the program is the build
#      with the feature mysql, which carries the comparison; the unit imedge-hub.service starts
#      /usr/bin/imedge-hub as imedge-hub with the state directory imedge-hub; the timer
#      imedge-hub-compare.timer runs imedge-hub-compare.service, which runs 'imedge-hub compare',
#      once a day; the installation ships no imedge-hub.socket and enables none; and the hub,
#      started as imedge-hub on a configuration of the check in /etc/imedge-hub, writes its state
#      into its home, binds its admin socket in /run/imedge-hub with mode 0600, and stops on
#      SIGTERM.
#
# Each finding is one line that ends in its key, '[install/<rule>:<reason>]'; what a program
# printed for it, such as the hub's log, follows on lines of its own, indented. So do the notes a
# case of scripts/fixtures/check-install.txt reads: the two runs of install.sh, and how step 10
# read the socket unit. The rules, by the steps above:
#
#   install/image          --image: no release binaries (release), the container failed (failed)
#   install/prerequisites  1: no package manager (manager), its install failed (failed), no
#                          policy-rc.d (policy); the note that zypper skipped a repository it
#                          could not refresh (skipped)
#   install/run            2: the note of the run without --hub (edge) and with it (hub)
#   install/script         2: install.sh failed without --hub (edge) or with it (hub), no web
#                          server's user of the check (user)
#   install/edge-only      2: the run without --hub installed a file of the hub (file) or made its
#                          user (user)
#   install/units          3: refused by systemd-analyze (refused), a capability (capability), no
#                          imedge.service behind the trap socket (traps)
#   install/accounts       4, 5, 9, 11: no user (user) or group (group) of that name
#   install/directories    4, 11: a directory missing (absent) or of another owner or mode (mode)
#   install/tmpfiles       4: imedge.conf holds more than its entry (entries)
#   install/ping-range     5: the range unread (unread) or leaving the group out (excluded)
#   install/version        6, 11: --version failed (failed) or printed another program (printed)
#   install/init           7: failed (failed), no section [node] (section), not imedge's (owner)
#   install/licence        8: a file not as the repository holds it (copy) or not 0644 (mode)
#   install/web-group      9: imedge-web holds others than the web server's user (members)
#   install/hub-socket     10, 11: the operator's unit listens elsewhere (listen), takes another
#                          setting (setting) or mode (mode), its socket another owner (owner); the
#                          installation ships the unit (shipped) or enables it (enabled); the
#                          notes of no unit (none), of systemctl show (shown), and of the unit's
#                          files (files)
#   install/hub-units      11: a unit of the hub lacks a setting (setting), its program (exec), its
#                          user (user), its schedule (schedule), or the service it runs (unit)
#   install/hub-build      11: imedge-hub without the feature mysql (mysql)
#   install/hub-run        11: the hub started as imedge-hub: its configuration (config), admin
#                          socket (bind, mode), pid (pid), stop (stop), state (state, owner), and
#                          the cleanup after it (cleanup)
#   install/check          the check passed (passed) or skipped itself (skipped); --image passed
#                          is install/image:passed
#
# It changes the system it runs on, so it runs only where it is told to:
#   --image <image>  on the runner of the install job of CI: starts a container of that image
#                    with docker, net.ipv4.ping_group_range '1 0', and runs this script there with
#                    --in-container, the repository and the release binaries mounted read-only
#   --in-container   inside such a container: runs the steps above against /
# Without either it skips itself with a notice, as scripts/check-all.sh runs it; the install job
# of .github/workflows/checks.yml decides it. scripts/test-check-install.sh runs it with --dest
# and stand-ins for the package manager and systemd's programs.
#
# Usage:
#     scripts/check-install.sh [--root <dir>] [--image <image>] [--in-container]
#                              [--release <dir>] [--dest <dir>]
#
#   --release  the directory of the release binaries imedge, imedge-shadow-compare, and
#              imedge-hub, the last built with the feature mysql
#              (target/<arch>-unknown-linux-musl/release, <arch> of uname -m)
#   --dest     passed on to packaging/install.sh: the files go below it instead of /
#
# Exit code 0 when every step passes or the check skips itself, 1 when a step fails, 2 on an
# unknown argument.

set -uo pipefail

# shellcheck source-path=SCRIPTDIR source=lib/bash.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/bash.sh"
# shellcheck source-path=SCRIPTDIR source=lib/root.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/root.sh"
usage="scripts/check-install.sh [--root <dir>] [--image <image>] [--in-container] [--release <dir>] [--dest <dir>]"
enter_root "${BASH_SOURCE[0]}" "$usage" "$@"
set -- "${ARGS[@]}"

image="" in_container=0 release="target/$(uname -m)-unknown-linux-musl/release" dest=""
# value <option> <count of arguments left> — exits 2 where the option has no value after it.
value() { (($2 >= 2)) || { echo "check-install.sh: '$1' needs a value — usage: $usage" >&2; exit 2; }; }
while (($#)); do
  case "$1" in
    --image) value "$1" $#; image="$2"; shift 2 ;;
    --release) value "$1" $#; release="$2"; shift 2 ;;
    --dest) value "$1" $#; dest="$2"; shift 2 ;;
    --in-container) in_container=1; shift ;;
    *) break ;;
  esac
done
rest_args "${BASH_SOURCE[0]}" "$usage" 0 "$@"

# fail <message> [<detail>] — the finding, one line that ends in its key, then what a program
# printed for it, each of its lines indented by two blanks; exits 1.
fail() {
  echo "check-install: $1" >&2
  local line
  [[ -z "${2:-}" ]] || while IFS= read -r line; do printf '  %s\n' "$line"; done <<< "$2" >&2
  exit 1
}

if [[ -n "$image" ]]; then
  [[ -d "$release" ]] || fail "no directory of release binaries $release [install/image:release]"
  release="$(cd "$release" && pwd)"
  echo "==> a container of $image"
  docker run --rm --sysctl "net.ipv4.ping_group_range=1 0" \
    -v "$ROOT:/src:ro" -v "$release:/release:ro" -w /src "$image" \
    bash scripts/check-install.sh --in-container --release /release \
    || fail "the installation in a container of $image failed [install/image:failed]"
  echo "The installation passed in a container of $image. [install/image:passed]"
  exit 0
fi
if ((!in_container)); then
  echo "check-install: skipped — it installs into the system it runs on; the install job of CI runs it in a container of each distribution (--image) [install/check:skipped]"
  exit 0
fi

# 1. What a host has and a container image may lack.
echo "==> the container's prerequisites"
if command -v dnf > /dev/null; then
  dnf -y install systemd util-linux shadow-utils procps-ng || fail "dnf could not install the prerequisites [install/prerequisites:failed]"
elif command -v apt-get > /dev/null; then
  { mkdir -p "$dest/usr/sbin" && printf '#!/bin/sh\nexit 101\n' > "$dest/usr/sbin/policy-rc.d" \
    && chmod 0755 "$dest/usr/sbin/policy-rc.d"; } || fail "cannot write policy-rc.d [install/prerequisites:policy]"
  { apt-get update -q \
    && DEBIAN_FRONTEND=noninteractive apt-get install -y -q --no-install-recommends systemd util-linux passwd procps; } \
    || fail "apt-get could not install the prerequisites [install/prerequisites:failed]"
elif command -v zypper > /dev/null; then
  # zypper exits 106 where it skipped a repository it could not refresh and installed the packages
  # from the others; a package it found in none, it refuses with another code.
  zypper --non-interactive install systemd util-linux shadow procps
  case $? in
    0) ;;
    106) echo "check-install: zypper skipped a repository it could not refresh and installed the prerequisites from the others [install/prerequisites:skipped]" ;;
    *) fail "zypper could not install the prerequisites [install/prerequisites:failed]" ;;
  esac
else
  fail "found neither dnf, apt-get, nor zypper [install/prerequisites:manager]"
fi

# 2. The installation of the README, first as on an edge host, then as on a hub host, whose web
# server's user the check makes.
echo "==> packaging/install.sh without --hub [install/run:edge]"
web_user=imedge-check-web
id "$web_user" > /dev/null 2>&1 || useradd -r -M "$web_user" || fail "cannot make the user $web_user [install/script:user]"
bash "$ROOT/packaging/install.sh" --release "$release" ${dest:+--dest "$dest"} --no-sysctl-apply \
  --web-user "$web_user" || fail "packaging/install.sh without --hub failed [install/script:edge]"
for hub_part in usr/bin/imedge-hub usr/sbin/imedge-hub-rollback etc/imedge-hub var/lib/imedge-hub usr/lib/tmpfiles.d/imedge-hub.conf \
  usr/lib/systemd/system/imedge-hub.service usr/lib/systemd/system/imedge-hub-compare.service \
  usr/lib/systemd/system/imedge-hub-compare.timer; do
  [[ ! -e "$dest/$hub_part" ]] || fail "packaging/install.sh without --hub installed /$hub_part [install/edge-only:file]"
done
! id imedge-hub > /dev/null 2>&1 || fail "packaging/install.sh without --hub made the user imedge-hub [install/edge-only:user]"
echo "==> packaging/install.sh --hub [install/run:hub]"
bash "$ROOT/packaging/install.sh" --release "$release" ${dest:+--dest "$dest"} --no-sysctl-apply \
  --web-user "$web_user" --hub || fail "packaging/install.sh --hub failed [install/script:hub]"

# 3. The units: the service holds no capability, and the socket unit passes it the trap port.
echo "==> systemd-analyze verify"
unit="$dest/usr/lib/systemd/system/imedge.service"
socket_unit="$dest/usr/lib/systemd/system/imedge-traps.socket"
units="$dest/usr/lib/systemd/system"
systemd-analyze verify "$unit" "$socket_unit" "$units/imedge-hub.service" \
  "$units/imedge-hub-compare.service" "$units/imedge-hub-compare.timer" \
  || fail "systemd-analyze verify refuses the unit imedge.service, imedge-traps.socket, or a unit of the hub [install/units:refused]"
if grep -Eq '^(AmbientCapabilities|CapabilityBoundingSet)=' "$unit"; then
  fail "the unit imedge.service grants a capability [install/units:capability]"
fi
grep -qx 'Service=imedge.service' "$socket_unit" \
  || fail "the unit imedge-traps.socket passes its socket to no imedge.service [install/units:traps]"

# 4. The socket directory of the tmpfiles entry.
echo "==> /run/imedge"
uid="$(id -u imedge)" || fail "no service user imedge [install/accounts:user]"
[[ -d "$dest/run/imedge" ]] || fail "systemd-tmpfiles made no directory /run/imedge [install/directories:absent]"
got="$(stat -c '%u %a' "$dest/run/imedge")"
[[ "$got" == "$uid 755" ]] || fail "/run/imedge has the owner and mode '$got', not '$uid 755' of imedge [install/directories:mode]"
entries="$(grep -Ev '^[[:space:]]*(#|$)' "$dest/usr/lib/tmpfiles.d/imedge.conf")"
[[ "$entries" == "d /run/imedge 0755 imedge imedge -" ]] \
  || fail "/usr/lib/tmpfiles.d/imedge.conf holds more than the entry of /run/imedge [install/tmpfiles:entries]" \
    "$entries"
echo "==> /run/imedge-edge"
[[ -d "$dest/run/imedge-edge" ]] || fail "systemd-tmpfiles made no directory /run/imedge-edge [install/directories:absent]"
got="$(stat -c '%u %a' "$dest/run/imedge-edge")"
[[ "$got" == "$uid 750" ]] || fail "/run/imedge-edge has the owner and mode '$got', not '$uid 750' of imedge [install/directories:mode]"
echo "==> /var/lib/imedge/pki"
[[ -d "$dest/var/lib/imedge/pki" ]] || fail "packaging/install.sh made no directory /var/lib/imedge/pki [install/directories:absent]"
got="$(stat -c '%u %a' "$dest/var/lib/imedge/pki")"
[[ "$got" == "$uid 750" ]] || fail "/var/lib/imedge/pki has the owner and mode '$got', not '$uid 750' of imedge [install/directories:mode]"

# 5. ICMP without a capability.
echo "==> net.ipv4.ping_group_range"
gid="$(getent group imedge | cut -d: -f3)"
[[ -n "$gid" ]] || fail "no group imedge [install/accounts:group]"
ping_file="$dest/etc/sysctl.d/60-imedge-ping.conf"
if [[ -f "$ping_file" ]]; then
  range="$(sed -n 's/^net\.ipv4\.ping_group_range = //p' "$ping_file")"
else
  range="$(sysctl -n net.ipv4.ping_group_range)" || fail "cannot read net.ipv4.ping_group_range [install/ping-range:unread]"
fi
read -r low high <<< "$range"
if ! [[ "$low" =~ ^[0-9]+$ && "$high" =~ ^[0-9]+$ ]] || ((low > gid || gid > high)); then
  fail "net.ipv4.ping_group_range '$range' leaves the group imedge ($gid) out [install/ping-range:excluded]"
fi
echo "$range"

# 6. The program runs.
echo "==> imedge --version"
version="$("$dest/usr/bin/imedge" --version)" || fail "imedge --version failed [install/version:failed]"
[[ "$version" == "imedge "* ]] || fail "imedge --version printed '$version' [install/version:printed]"
echo "$version"

# 7. A configuration written as the service user.
echo "==> imedge init as imedge"
config="$dest/var/lib/imedge/check-install.toml"
rm -f "$config"
runuser -u imedge -- "$dest/usr/bin/imedge" init --output "$config" \
  || fail "imedge init as the service user failed [install/init:failed]"
grep -qx '\[node\]' "$config" || fail "imedge init wrote no section [node] to $config [install/init:section]"
[[ "$(stat -c '%u' "$config")" == "$uid" ]] || fail "$config is not the service user's [install/init:owner]"
rm -f "$config"

# 8. The licence that comes with the programs.
echo "==> /usr/share/doc/imedge"
for file in LICENSE THIRD-PARTY-NOTICES.md; do
  installed="$dest/usr/share/doc/imedge/$file"
  # Compared by bash, since cmp of diffutils is not in every image.
  [[ -f "$installed" && "$(< "$installed")" == "$(< "$ROOT/$file")" ]] \
    || fail "install.sh did not install $file as $installed [install/licence:copy]"
  [[ "$(stat -c '%a' "$installed")" == 644 ]] || fail "$installed is not of mode 0644 [install/licence:mode]"
done

# 9. The group of the hub's local socket.
echo "==> the group imedge-web"
group="$(getent group imedge-web)" || fail "no group imedge-web [install/accounts:group]"
members="$(cut -d: -f4 <<< "$group")"
[[ "$members" == "$web_user" ]] \
  || fail "the group imedge-web holds '$members', not the web server's user $web_user alone [install/web-group:members]"

# 10. The socket unit of the hub's local socket, where the operator installed one: the values
# systemd takes, by systemctl show where systemd runs, else from the unit and its drop-ins, the
# last assignment of each setting winning.
echo "==> imedge-hub.socket"
unit_dirs=("$dest/etc/systemd/system" "$dest/run/systemd/system" "$dest/usr/lib/systemd/system")
hub_unit=""
for dir in "${unit_dirs[@]}"; do
  if [[ -f "$dir/imedge-hub.socket" ]]; then
    hub_unit="$dir/imedge-hub.socket"
    break
  fi
done
declare -A effective=()
# take_unit_file <file> — the assignments of <file> over those before it: the last one of a
# setting wins, and an empty ListenStream= empties the list before it.
take_unit_file() {
  local line key value
  while IFS= read -r line || [[ -n "$line" ]]; do
    [[ "$line" =~ ^[[:space:]]*([A-Za-z]+)[[:space:]]*=[[:space:]]*(.*[^[:space:]])?[[:space:]]*$ ]] || continue
    key="${BASH_REMATCH[1]}" value="${BASH_REMATCH[2]}"
    if [[ "$key" == ListenStream ]]; then
      if [[ -z "$value" ]]; then effective[Listen]=""; else effective[Listen]+="$value;"; fi
    else
      effective[$key]="$value"
    fi
  done < "$1"
}
if [[ -z "$hub_unit" ]]; then
  echo "none installed [install/hub-socket:none]"
else
  if [[ -d "$dest/run/systemd/system" ]] && shown="$(systemctl show imedge-hub.socket \
    -p Listen -p FileDescriptorName -p SocketUser -p SocketGroup -p SocketMode)"; then
    while IFS='=' read -r key value; do
      if [[ "$key" == Listen ]]; then
        effective[Listen]="${value% (Stream)};"
      else
        effective[$key]="$value"
      fi
    done <<< "$shown"
    echo "the values systemctl show gives [install/hub-socket:shown]"
  else
    take_unit_file "$hub_unit"
    # The drop-ins of every unit directory, by their names; a name in an earlier directory hides
    # the same name in a later one.
    declare -A dropin=()
    for ((i = ${#unit_dirs[@]} - 1; i >= 0; i--)); do
      for file in "${unit_dirs[$i]}"/imedge-hub.socket.d/*.conf; do
        [[ -f "$file" ]] && dropin["${file##*/}"]="$file"
      done
    done
    if ((${#dropin[@]} > 0)); then
      while IFS= read -r name; do
        take_unit_file "${dropin[$name]}"
      done < <(printf '%s\n' "${!dropin[@]}" | LC_ALL=C sort)
    fi
    echo "the values of $hub_unit and its drop-ins [install/hub-socket:files]"
  fi
  [[ "${effective[Listen]:-}" == "/run/imedge/node.sock;" ]] \
    || fail "imedge-hub.socket listens on '${effective[Listen]:-}', not /run/imedge/node.sock alone (API-mysql-hub-serves-local-socket §4) [install/hub-socket:listen]"
  for setting in FileDescriptorName=compat SocketUser=imedge-hub SocketGroup=imedge-web; do
    key="${setting%%=*}"
    [[ "${effective[$key]:-}" == "${setting#*=}" ]] \
      || fail "imedge-hub.socket takes $key='${effective[$key]:-}', not ${setting#*=} (API-mysql-hub-serves-local-socket §5) [install/hub-socket:setting]"
  done
  socket_mode="${effective[SocketMode]:-0666}"
  if ! [[ "$socket_mode" =~ ^[0-7]+$ ]] || ((8#$socket_mode != 8#660)); then
    fail "imedge-hub.socket takes SocketMode=$socket_mode, not 0660 (API-mysql-hub-serves-local-socket §5) [install/hub-socket:mode]"
  fi
  if [[ -S "$dest/run/imedge/node.sock" ]]; then
    got="$(stat -c '%U:%G %a' "$dest/run/imedge/node.sock")"
    [[ "$got" == "imedge-hub:imedge-web 660" ]] \
      || fail "/run/imedge/node.sock has the owner and mode '$got', not 'imedge-hub:imedge-web 660' [install/hub-socket:owner]"
  fi
fi

# 11. The hub of a hub host.
echo "==> the hub"
hub_uid="$(id -u imedge-hub)" || fail "no service user imedge-hub [install/accounts:user]"
for dir_mode in "var/lib/imedge-hub $hub_uid 700" "run/imedge-hub $hub_uid 700"; do
  read -r path owner want <<< "$dir_mode"
  [[ -d "$dest/$path" ]] || fail "no directory /$path [install/directories:absent]"
  got="$(stat -c '%u %a' "$dest/$path")"
  [[ "$got" == "$owner $want" ]] || fail "/$path has the owner and mode '$got', not '$owner $want' of imedge-hub [install/directories:mode]"
done
[[ "$(stat -c '%a' "$dest/etc/imedge-hub")" == 750 ]] || fail "/etc/imedge-hub is not of mode 0750 [install/directories:mode]"
hub="$dest/usr/bin/imedge-hub"
version="$("$hub" --version)" || fail "imedge-hub --version failed [install/version:failed]"
[[ "$version" == "imedge-hub "* ]] || fail "imedge-hub --version printed '$version' [install/version:printed]"
echo "$version"
hub_unit_file="$units/imedge-hub.service"
for setting in "User=imedge-hub" "StateDirectory=imedge-hub" "Type=notify"; do
  grep -qx "$setting" "$hub_unit_file" || fail "imedge-hub.service sets no $setting [install/hub-units:setting]"
done
grep -Eqx 'ExecStart=/usr/bin/imedge-hub run( .*)?' "$hub_unit_file" \
  || fail "imedge-hub.service does not start /usr/bin/imedge-hub run [install/hub-units:exec]"
grep -qx 'OnCalendar=daily' "$units/imedge-hub-compare.timer" \
  || fail "imedge-hub-compare.timer runs not once a day [install/hub-units:schedule]"
grep -qx 'Unit=imedge-hub-compare.service' "$units/imedge-hub-compare.timer" \
  || fail "imedge-hub-compare.timer runs no imedge-hub-compare.service [install/hub-units:unit]"
grep -Eqx 'ExecStart=/usr/bin/imedge-hub compare .*' "$units/imedge-hub-compare.service" \
  || fail "imedge-hub-compare.service runs no imedge-hub compare [install/hub-units:exec]"
grep -qx 'User=imedge-hub' "$units/imedge-hub-compare.service" \
  || fail "imedge-hub-compare.service runs not as imedge-hub [install/hub-units:user]"
# The installation ships no imedge-hub.socket and enables none; an operator's unit of step 10,
# which the switch enables, is checked there.
[[ ! -e "$units/imedge-hub.socket" ]] \
  || fail "the installation ships imedge-hub.socket; the hub in shadow operation must bind no /run/imedge/node.sock (API-mysql-hub-serves-local-socket §4, §7) [install/hub-socket:shipped]"
if [[ -z "$hub_unit" ]]; then
  for dir in "${unit_dirs[@]}"; do
    [[ ! -e "$dir/sockets.target.wants/imedge-hub.socket" ]] \
      || fail "imedge-hub.socket is enabled in $dir without a unit of the operator (API-mysql-hub-serves-local-socket §7) [install/hub-socket:enabled]"
  done
fi
compared="$("$hub" compare --config /nonexistent --php-store 00000000-0000-0000-0000-000000000001 /nonexistent 2>&1)"
[[ "$compared" != *"Cargo feature mysql"* ]] \
  || fail "imedge-hub is not the build with the feature mysql [install/hub-build:mysql]" "$compared"
hub_config="$dest/etc/imedge-hub/check-install.toml"
printf '[node]\nuuid = "0a4e255a-3b49-4f9c-9458-1bda73ade4cf"\nname = "check-install"\nrole = "hub"\n[hub]\nstate_directory = "%s"\nadmin_socket = "%s"\n' \
  "$dest/var/lib/imedge-hub" "$dest/run/imedge-hub/admin.sock" > "$hub_config" \
  || fail "cannot write $hub_config [install/hub-run:config]"
{ chown root:imedge-hub "$hub_config" && chmod 0640 "$hub_config"; } \
  || fail "cannot give $hub_config to imedge-hub [install/hub-run:config]"
# runuser forks the hub and, on SIGTERM, kills it and then itself with that signal, so the check
# signals the hub, whose pid the shell it replaces writes into the hub's own /run/imedge-hub.
hub_pidfile="$dest/run/imedge-hub/check-install.pid"
# shellcheck disable=SC2016 # expanded by the shell runuser starts
runuser -u imedge-hub -- sh -c 'echo "$$" > "$1" && shift && exec "$@"' sh "$hub_pidfile" \
  "$hub" run --config "$hub_config" > "$dest/var/lib/imedge-hub/check-install.log" 2>&1 &
hub_pid=$!
admin="$dest/run/imedge-hub/admin.sock"
for ((i = 0; i < 300; i++)); do
  [[ -e "$admin" ]] && break
  kill -0 "$hub_pid" 2> /dev/null || break
  sleep 0.1
done
if [[ ! -e "$admin" ]]; then
  kill "$hub_pid" 2> /dev/null
  wait "$hub_pid"
  fail "the hub started as imedge-hub bound no admin socket [install/hub-run:bind]" \
    "$(cat "$dest/var/lib/imedge-hub/check-install.log")"
fi
got="$(stat -c '%u %a' "$admin")"
kill -TERM "$(cat "$hub_pidfile")" || fail "cannot read the hub's pid from $hub_pidfile [install/hub-run:pid]"
wait "$hub_pid" || fail "the hub did not stop on SIGTERM [install/hub-run:stop]" \
  "$(cat "$dest/var/lib/imedge-hub/check-install.log")"
[[ "$got" == "$hub_uid 600" ]] || fail "the admin socket has the owner and mode '$got', not '$hub_uid 600' [install/hub-run:mode]"
[[ -e "$dest/var/lib/imedge-hub/inventory.db" ]] || fail "the hub wrote no state into /var/lib/imedge-hub [install/hub-run:state]"
[[ "$(stat -c '%u' "$dest/var/lib/imedge-hub/inventory.db")" == "$hub_uid" ]] \
  || fail "the hub's state is not imedge-hub's [install/hub-run:owner]"
rm -rf "$hub_config" "$hub_pidfile" "$dest/var/lib/imedge-hub/"* || fail "cannot remove the hub's state of the check [install/hub-run:cleanup]"

echo "The installation passed: the unit, the tmpfiles entries, the ICMP range, imedge --version, imedge init as imedge, the licence, the group imedge-web, the hub's socket unit where one is installed, and the hub as imedge-hub. [install/check:passed]"
