#!/usr/bin/env bash
#
# Installs the edge node, or with --hub the hub alone, on a host of one of the distributions the
# specification names: RHEL, Alma Linux, and Rocky Linux 8 and 9 (dnf), Debian 12 and Ubuntu 22.04
# and 24.04 (apt), and SUSE Linux Enterprise and openSUSE Leap 15 (zypper). The README's
# "Installing the node" runs it, and scripts/check-build.sh runs it in CI in a container of each
# (scripts/check-install.sh), so the README and the check cannot drift apart. Each release archive
# of the edge node and of the hub carries it (OPS-node-and-hub-released-apart), and a host that
# runs both installs each from its own archive.
#
# On the dnf family, without --hub, it first refuses a host where the PHP node's package
# imedge-node is installed ('rpm -q imedge-node'): its files have the same paths. The switch of the
# README removes the package in step 5 of 2. before it runs this script.
#
# With --hub it installs the hub alone (OPS-node-and-hub-released-apart §5): step 1, the licence of
# step 4, the hub's tmpfiles entry of step 6 and the daemon-reload, and steps 8 and 9. It leaves
# out steps 2, 3, 5, and 7 and the edge's programs of step 4, so that on the PHP hub's host the PHP
# node's user, home, program, unit, and tmpfiles entry stay as its package installed them, as the
# README's runbook "Shadow operation of the hub" needs, and no file of the edge is written; it says
# so there in a note. The edge's program, which 'imedge-hub migrate-php --edge-program' runs on a
# PHP node of the role all-in-one, stays in the directory of the edge's release archive, and the
# README's runbook makes /etc/imedge, into which that command writes; the switch and the hub's
# rollback run none of the edge's files. Once the package is removed, a run without --hub installs
# the edge.
#
# It puts in place, in this order:
#   1. rrdtool and rrdcached from the distribution's packages, which the node runs for its metric
#      stores: 'dnf install rrdtool', 'apt-get install rrdtool rrdcached', or
#      'zypper install rrdtool rrdtool-cached'; it fails when either program is not on the PATH
#      afterwards, and when the package manager fails, but for zypper's 106, a repository it
#      skipped;
#   2. the service user imedge with a group of its name and the home /var/lib/imedge, mode 0750,
#      where neither exists yet; a host of a PHP node has both, and keeps them as they are; a
#      group imedge without the user gets the user, and the user without the group gets the group;
#      in the home, the directory pki, mode 0750, which imedge makes itself where it does not
#      exist yet, into which the node renews its certificate of the hub link as imedge; a pki
#      that is a symbolic link is refused;
#   3. the directory /etc/imedge, where it does not exist yet;
#   4. the program /usr/bin/imedge; on the dnf family alone the comparison of the shadow operation
#      /usr/bin/imedge-shadow-compare and the rollback /usr/sbin/imedge-rollback-php, since the
#      switch from a PHP node, its rollback, and the comparison run there alone, where the PHP
#      node's packages exist; with them, on every family, the licence of the repository and its
#      third-party notices, /usr/share/doc/imedge/LICENSE and THIRD-PARTY-NOTICES.md, which the
#      MIT License asks to come with copies of the work; Debian and Ubuntu keep a program's
#      licence in /usr/share/doc/<name>, RHEL and SUSE under /usr/share/licenses, which Debian and
#      Ubuntu do not use, while all of them keep a program's documents under /usr/share/doc;
#      from a release archive also the licences of the crates its programs link, its licenses/,
#      into /usr/share/doc/imedge/node, or with --hub /usr/share/doc/imedge/hub;
#   5. the unit /usr/lib/systemd/system/imedge.service and the tmpfiles entry
#      /usr/lib/tmpfiles.d/imedge.conf, at the paths of the PHP node's package, and the entry
#      /usr/lib/tmpfiles.d/imedge-edge.conf of the socket directory of an edge node beside a hub
#      (API-mysql-hub-serves-local-socket §6), in a file of its own, which systemd
#      reads on every named distribution; an operator's change goes to /etc by 'systemctl edit
#      imedge' and outlives a new installation; beside the service the socket unit
#      imedge-traps.socket, which binds the port of SNMP traps and passes it to the service, left
#      disabled until the operator enables it (README, Traps);
#   6. the socket directories /run/imedge and /run/imedge-edge, by systemd-tmpfiles from those
#      entries, and a daemon-reload of systemd where systemd runs (/run/systemd/system exists);
#   7. ICMP without a capability: where net.ipv4.ping_group_range leaves the gid of the group
#      imedge out, the file /etc/sysctl.d/60-imedge-ping.conf with the range that covers both the
#      current one and the gid, or the gid alone where the current range is empty ('1 0', the
#      kernel's default, which Debian and Ubuntu keep), applied by 'sysctl -p <file>'. It never
#      narrows a range, and writes nothing where the range admits the gid already;
#   8. on a hub host alone, with --web-user: the group imedge-web, whose only member is the web
#      server's user that Icinga Web 2 runs as, so that it alone opens the hub's local socket
#      (API-mysql-hub-serves-local-socket §5). It refuses the edge's user imedge, a user that does
#      not exist, and a group imedge-web that holds another member already. A web server that
#      runs takes up the group once it restarts, which the script tells and leaves to the
#      operator;
#   9. with --hub, the hub beside the PHP hub or on a host of its own
#      (API-mysql-hub-serves-local-socket §1): the service user imedge-hub with a group of its
#      name and the home /var/lib/imedge-hub, mode 0700, where neither exists yet; the directory
#      /etc/imedge-hub, mode 0750, of root and the group imedge-hub, since its configuration
#      holds credentials the edge's user must not read; the program /usr/bin/imedge-hub of
#      --release, from the archive imedge-hub (SQLite mode alone) or imedge-hub-mysql (both
#      modes), the latter's command compare the comparison of the shadow operation runs and its
#      command switch the switch from the PHP hub; the rollback of that switch
#      /usr/sbin/imedge-hub-rollback; the units /usr/lib/systemd/system/imedge-hub.service,
#      imedge-hub-compare.service, and imedge-hub-compare.timer, which runs the comparison once a
#      day; and the tmpfiles entry /usr/lib/tmpfiles.d/imedge-hub.conf of /run/imedge-hub, the
#      directory of the admin socket, created with the others in step 6. It enables no unit and
#      ships no imedge-hub.socket: in shadow operation the PHP node serves /run/imedge/node.sock
#      (§4, §7); the README's runbook enables the hub and its timer, and the switch writes that
#      unit into /etc.
#
# Each refusal, and each note of what it did, is one line that ends in a key,
# '[packaging/<rule>:<reason>]', as the findings of the checks do, so that the cases of
# scripts/fixtures/check-install.txt expect it by its key and its data, never by its wording:
#
#   packaging/web-group   8: the edge's user (edge), no such user (unknown), another member
#                         (member); the note to restart the web server (restart)
#   packaging/php-node    the PHP node's package installed, without --hub (installed); the note of
#                         the hub alone beside it (hub)
#   packaging/release     4, 9: no release binary (absent)
#   packaging/packages    1: no package manager (manager), a program not on the PATH (missing);
#                         the note of a repository zypper skipped (skipped)
#   packaging/pki         2: pki is a symbolic link (link), imedge cannot make it (make)
#   packaging/ping-range  7: no gid of imedge (group), the range unread (unread) or not two
#                         numbers (garbled); the notes of a range that admits the group (admitted)
#                         and of the file written (written)
#   packaging/install     the notes of the node (edge) and of the hub (hub) installed
#
# Usage, as root, from a release archive or a copy of this repository:
#     packaging/install.sh [--release <dir>] [--dest <dir>] [--no-sysctl-apply]
#                          [--web-user <user>] [--hub]
#
#   --release          the directory of the release binaries: bin of a release archive, or
#                      target/<arch>-unknown-linux-musl/release of a build, <arch> of uname -m,
#                      the default
#   --dest             the directory the files go below instead of /, for
#                      scripts/test-check-install.sh; systemd-tmpfiles gets it as --root; the
#                      package manager, rpm, useradd, groupadd, chown, sysctl, and systemctl still
#                      run as found on the PATH, where that test puts stand-ins
#   --no-sysctl-apply  writes the sysctl file of step 7 but applies it not, for a container,
#                      whose /proc/sys is read-only (scripts/check-install.sh)
#   --web-user         a hub host: the web server's user, the only member of the group
#                      imedge-web of step 8, such as apache, www-data, or wwwrun
#
# Exit code 0 once everything is in place, 1 when a step fails, 2 on an unknown argument.

set -euo pipefail

usage="packaging/install.sh [--release <dir>] [--dest <dir>] [--no-sysctl-apply] [--web-user <user>] [--hub]"
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
release="$here/../target/$(uname -m)-unknown-linux-musl/release"
dest="" apply_sysctl=1 web_user="" hub=0
while (($#)); do
  case "$1" in
    --release) (($# >= 2)) || { echo "install.sh: '--release' needs a directory — usage: $usage" >&2; exit 2; }
      release="$2"; shift 2 ;;
    --dest) (($# >= 2)) || { echo "install.sh: '--dest' needs a directory — usage: $usage" >&2; exit 2; }
      dest="$2"; shift 2 ;;
    --no-sysctl-apply) apply_sysctl=0; shift ;;
    --hub) hub=1; shift ;;
    --web-user) (($# >= 2)) || { echo "install.sh: '--web-user' needs a user — usage: $usage" >&2; exit 2; }
      web_user="$2"; shift 2 ;;
    *) echo "install.sh: unknown argument '$1' — usage: $usage" >&2; exit 2 ;;
  esac
done

fail() { echo "install.sh: $*" >&2; exit 1; }

# The group of the hub's local socket is checked before anything is installed.
if [[ -n "$web_user" ]]; then
  [[ "$web_user" != imedge ]] \
    || fail "the edge's user imedge must never be a member of imedge-web (API-mysql-hub-serves-local-socket §5) [packaging/web-group:edge]"
  id "$web_user" > /dev/null 2>&1 || fail "no user $web_user, the web server's user of --web-user [packaging/web-group:unknown]"
  members="$(getent group imedge-web | cut -d: -f4)" || members=""
  for member in ${members//,/ }; do
    [[ "$member" == "$web_user" ]] \
      || fail "the group imedge-web holds the member $member besides the web server's user $web_user; it must hold no other (API-mysql-hub-serves-local-socket §5) [packaging/web-group:member]"
  done
fi

# The edge without --hub, the hub alone with it (OPS-node-and-hub-released-apart §5). The PHP
# node's package, on the dnf family alone: without --hub a refusal, with --hub a note, before
# anything is installed.
edge=$((!hub))
if command -v dnf > /dev/null && rpm -q imedge-node > /dev/null 2>&1; then
  ((hub)) || fail "the PHP node's package imedge-node is installed, whose files have the same paths; remove it first (README, Switching an edge node from PHP to Rust, 2., step 5), or install the hub alone beside the PHP hub with --hub [packaging/php-node:installed]"
  echo "install.sh: the PHP node's package imedge-node is installed: the hub alone, beside the PHP hub; no file of the edge, and the PHP node's files untouched [packaging/php-node:hub]"
fi

bins=()
if ((edge)); then bins+=(imedge imedge-shadow-compare); fi
if ((hub)); then bins+=(imedge-hub); fi
for bin in "${bins[@]}"; do
  [[ -f "$release/$bin" ]] || fail "no release binary $release/$bin — build it first (README, Build, Test & Run) [packaging/release:absent]"
done

# 1. rrdtool and rrdcached.
if command -v dnf > /dev/null; then
  family=dnf
  dnf -y install rrdtool
elif command -v apt-get > /dev/null; then
  family=apt
  apt-get update -q
  DEBIAN_FRONTEND=noninteractive apt-get install -y -q --no-install-recommends rrdtool rrdcached
elif command -v zypper > /dev/null; then
  family=zypper
  # zypper exits 106 where it skipped a repository it could not refresh and installed the packages
  # from the others; whether the programs are there, the check below decides.
  zypper --non-interactive install rrdtool rrdtool-cached || {
    code=$?
    ((code == 106)) || exit "$code"
    echo "install.sh: zypper skipped a repository it could not refresh [packaging/packages:skipped]"
  }
else
  fail "found neither dnf, apt-get, nor zypper; install rrdtool and rrdcached by hand and the rest as this script does [packaging/packages:manager]"
fi
for program in rrdtool rrdcached; do
  command -v "$program" > /dev/null || fail "the packages of $family put no $program on the PATH [packaging/packages:missing]"
done

# 2. to 5., the edge's parts, without --hub alone.
if ((edge)); then
  # 2. The service user and its home.
  if ! id imedge > /dev/null 2>&1; then
    nologin=/sbin/nologin
    [[ -x /usr/sbin/nologin ]] && nologin=/usr/sbin/nologin
    if getent group imedge > /dev/null; then
      useradd -r -g imedge -d /var/lib/imedge -s "$nologin" imedge
    else
      useradd -r -U -d /var/lib/imedge -s "$nologin" imedge
    fi
  elif ! getent group imedge > /dev/null; then
    groupadd -r imedge
  fi
  if [[ ! -d "$dest/var/lib/imedge" ]]; then
    install -d -m 0750 "$dest/var/lib/imedge"
    chown imedge:imedge "$dest/var/lib/imedge"
  fi
  # The node renews its certificate of the hub link into pki as imedge
  # (API-hub-link-protocol). The home is imedge's, which could put a link in place of pki
  # while this script runs as root; so imedge makes pki itself, and root follows no link there.
  pki="$dest/var/lib/imedge/pki"
  [[ ! -L "$pki" ]] || fail "$pki is a symbolic link; it must be a directory of imedge [packaging/pki:link]"
  if [[ ! -d "$pki" ]]; then
    runuser -u imedge -- install -d -m 0750 "$pki" || fail "imedge cannot make $pki [packaging/pki:make]"
  fi

  # 3. The directory of the configuration.
  [[ -d "$dest/etc/imedge" ]] || install -d -m 0755 "$dest/etc/imedge"

  # 4. The programs.
  install -D -m 0755 "$release/imedge" "$dest/usr/bin/imedge"
  if [[ "$family" == dnf ]]; then
    install -D -m 0755 "$release/imedge-shadow-compare" "$dest/usr/bin/imedge-shadow-compare"
    install -D -m 0755 "$here/imedge-rollback-php.sh" "$dest/usr/sbin/imedge-rollback-php"
  fi

  # 5. The units and the tmpfiles entry.
  install -D -m 0644 "$here/imedge.service" "$dest/usr/lib/systemd/system/imedge.service"
  install -D -m 0644 "$here/imedge-traps.socket" "$dest/usr/lib/systemd/system/imedge-traps.socket"
  install -D -m 0644 "$here/imedge.tmpfiles" "$dest/usr/lib/tmpfiles.d/imedge.conf"
  install -D -m 0644 "$here/imedge-edge.tmpfiles" "$dest/usr/lib/tmpfiles.d/imedge-edge.conf"
fi

# 4. The licence that comes with the programs, the hub's alone included; the PHP node's package
# owns no file below /usr/share/doc/imedge.
install -D -m 0644 "$here/../LICENSE" "$dest/usr/share/doc/imedge/LICENSE"
install -D -m 0644 "$here/../THIRD-PARTY-NOTICES.md" "$dest/usr/share/doc/imedge/THIRD-PARTY-NOTICES.md"
# The licences of what the programs link, which a release archive keeps in licenses/ beside bin;
# a build of the repository has none. The edge and the hub keep a directory each, so that the one
# archive leaves the other's alone, and a new installation takes away the files of the last.
licences="$release/../licenses"
if [[ -d "$licences" ]]; then
  role=node
  if ((hub)); then role=hub; fi
  rm -rf "$dest/usr/share/doc/imedge/$role"
  for file in "$licences"/*; do
    if [[ -f "$file" && ! -L "$file" ]]; then
      install -D -m 0644 "$file" "$dest/usr/share/doc/imedge/$role/${file##*/}"
    fi
  done
fi

if ((hub)); then
  # 9. The hub: its service user, home, configuration directory, program, units, and tmpfiles
  # entry, put in place before step 6 creates the entries' directories.
  if ! id imedge-hub > /dev/null 2>&1; then
    nologin=/sbin/nologin
    [[ -x /usr/sbin/nologin ]] && nologin=/usr/sbin/nologin
    if getent group imedge-hub > /dev/null; then
      useradd -r -g imedge-hub -d /var/lib/imedge-hub -s "$nologin" imedge-hub
    else
      useradd -r -U -d /var/lib/imedge-hub -s "$nologin" imedge-hub
    fi
  elif ! getent group imedge-hub > /dev/null; then
    groupadd -r imedge-hub
  fi
  if [[ ! -d "$dest/var/lib/imedge-hub" ]]; then
    install -d -m 0700 "$dest/var/lib/imedge-hub"
    chown imedge-hub:imedge-hub "$dest/var/lib/imedge-hub"
  fi
  if [[ ! -d "$dest/etc/imedge-hub" ]]; then
    install -d -m 0750 "$dest/etc/imedge-hub"
    chown root:imedge-hub "$dest/etc/imedge-hub"
  fi
  install -D -m 0755 "$release/imedge-hub" "$dest/usr/bin/imedge-hub"
  install -D -m 0755 "$here/imedge-hub-rollback.sh" "$dest/usr/sbin/imedge-hub-rollback"
  for unit in imedge-hub.service imedge-hub-compare.service imedge-hub-compare.timer; do
    install -D -m 0644 "$here/$unit" "$dest/usr/lib/systemd/system/$unit"
  done
  install -D -m 0644 "$here/imedge-hub.tmpfiles" "$dest/usr/lib/tmpfiles.d/imedge-hub.conf"
fi

# 6. The socket directories, and systemd told of the unit.
# The entries of the edge without --hub, and the hub's with it; each names the directory it
# creates.
entries=()
if ((edge)); then entries+=(imedge imedge-edge); fi
if ((hub)); then entries+=(imedge-hub); fi
for entry in "${entries[@]}"; do
  if [[ -n "$dest" ]]; then
    systemd-tmpfiles --root "$dest" --create --prefix "/run/$entry"
  else
    # By its bare name, so that an override in /etc/tmpfiles.d wins, as at boot: after the switch
    # of a hub in MySQL mode, /etc/tmpfiles.d/imedge.conf keeps /run/imedge the hub's, and a run
    # of this script by the full path would give it back to imedge while the hub serves node.sock
    # there (API-mysql-hub-serves-local-socket).
    systemd-tmpfiles --create "$entry.conf"
  fi
done
if [[ -d "$dest/run/systemd/system" ]]; then
  systemctl daemon-reload
fi

# 7. The group admitted to unprivileged ICMP sockets, for the edge's ICMP collector; not with
# --hub, which installs no edge.
if ((edge)); then
  gid="$(getent group imedge | cut -d: -f3)"
  [[ "$gid" =~ ^[0-9]+$ ]] || fail "found no gid of the group imedge [packaging/ping-range:group]"
  read -r low high < <(sysctl -n net.ipv4.ping_group_range) \
    || fail "cannot read net.ipv4.ping_group_range [packaging/ping-range:unread]"
  [[ "$low" =~ ^[0-9]+$ && "$high" =~ ^[0-9]+$ ]] \
    || fail "net.ipv4.ping_group_range is '$low $high', not two numbers [packaging/ping-range:garbled]"
  if ((low <= gid && gid <= high)); then
    echo "install.sh: net.ipv4.ping_group_range '$low $high' admits the group imedge ($gid) [packaging/ping-range:admitted]"
  else
    if ((low > high)); then
      low=$gid high=$gid
    else
      if ((gid < low)); then low=$gid; fi
      if ((gid > high)); then high=$gid; fi
    fi
    sysctl_file="$dest/etc/sysctl.d/60-imedge-ping.conf"
    install -d -m 0755 "$dest/etc/sysctl.d"
    printf '%s\n' "# Written by packaging/install.sh of the IMEdge node: admits the group imedge ($gid) to" \
      "# unprivileged ICMP sockets, keeping every group the range admitted before." \
      "net.ipv4.ping_group_range = $low $high" > "$sysctl_file"
    chmod 0644 "$sysctl_file"
    if ((apply_sysctl)); then
      sysctl -p "$sysctl_file"
    fi
    echo "install.sh: net.ipv4.ping_group_range '$low $high' from $sysctl_file [packaging/ping-range:written]"
  fi
fi

# 8. On a hub host, the group of the hub's local socket.
if [[ -n "$web_user" ]]; then
  getent group imedge-web > /dev/null || groupadd -r imedge-web
  if [[ ",$members," != *",$web_user,"* ]]; then
    usermod -a -G imedge-web "$web_user"
  fi
  echo "install.sh: the group imedge-web holds the web server's user $web_user alone; restart the web server, so that it takes the group up [packaging/web-group:restart]"
fi
if ((edge)); then
  echo "install.sh: the node is installed ($family); write its configuration with imedge init or imedge import-php [packaging/install:edge]"
fi
if ((hub)); then
  echo "install.sh: the hub is installed; write /etc/imedge-hub/hub.toml and follow the README's runbook, Shadow operation of the hub [packaging/install:hub]"
fi
