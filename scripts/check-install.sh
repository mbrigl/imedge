#!/usr/bin/env bash
#
# The check of the installation: packaging/install.sh, the installation of the README's
# "Installing the node", run in a throwaway container of a distribution the specification names,
# with the release binary, and the node checked there:
#   1. the container gets what a host has and its image may lack: systemd, util-linux (runuser),
#      the tools of useradd, and procps (sysctl), from the distribution's packages; on Debian and
#      Ubuntu a policy-rc.d keeps the packages from starting daemons;
#   2. packaging/install.sh runs and succeeds, the tmpfiles entry with it, whose
#      'systemd-tmpfiles --create' fails on an entry systemd refuses; with --no-sysctl-apply,
#      since the container's /proc/sys is read-only;
#   3. 'systemd-analyze verify' accepts the unit, its hardening included, and the socket unit
#      imedge-traps.socket; the unit grants no capability, and the socket unit passes the trap
#      port to it;
#   4. /run/imedge is a directory of the service user imedge, mode 0755;
#   5. net.ipv4.ping_group_range admits the gid of the group imedge: the range of
#      /etc/sysctl.d/60-imedge-ping.conf where install.sh wrote it, the kernel's otherwise; the
#      container starts with the empty range '1 0' of Debian and Ubuntu, so that install.sh
#      writes the file on each distribution;
#   6. 'imedge --version' runs;
#   7. 'imedge init' as the service user writes a configuration, into its home;
#   8. the licence and the third-party notices lie beside the programs, in /usr/share/doc/imedge,
#      as the repository holds them, mode 0644.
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
#     scripts/check-install.sh [--root <dir>] [--image <image>] [--in-container] [--release <dir>] [--dest <dir>]
#
#   --release  the directory of the release binaries imedge and imedge-shadow-compare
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

fail() { echo "check-install: $*" >&2; exit 1; }

if [[ -n "$image" ]]; then
  [[ -d "$release" ]] || fail "no directory of release binaries $release"
  release="$(cd "$release" && pwd)"
  echo "==> a container of $image"
  docker run --rm --sysctl "net.ipv4.ping_group_range=1 0" \
    -v "$ROOT:/src:ro" -v "$release:/release:ro" -w /src "$image" \
    bash scripts/check-install.sh --in-container --release /release \
    || fail "the installation in a container of $image failed"
  echo "The installation passed in a container of $image."
  exit 0
fi
if ((!in_container)); then
  echo "check-install: skipped — it installs into the system it runs on; the install job of CI runs it in a container of each distribution (--image)"
  exit 0
fi

# 1. What a host has and a container image may lack.
echo "==> the container's prerequisites"
if command -v dnf > /dev/null; then
  dnf -y install systemd util-linux shadow-utils procps-ng || fail "dnf could not install the prerequisites"
elif command -v apt-get > /dev/null; then
  { mkdir -p "$dest/usr/sbin" && printf '#!/bin/sh\nexit 101\n' > "$dest/usr/sbin/policy-rc.d" \
    && chmod 0755 "$dest/usr/sbin/policy-rc.d"; } || fail "cannot write policy-rc.d"
  { apt-get update -q \
    && DEBIAN_FRONTEND=noninteractive apt-get install -y -q --no-install-recommends systemd util-linux passwd procps; } \
    || fail "apt-get could not install the prerequisites"
elif command -v zypper > /dev/null; then
  zypper --non-interactive install systemd util-linux shadow procps || fail "zypper could not install the prerequisites"
else
  fail "found neither dnf, apt-get, nor zypper"
fi

# 2. The installation of the README.
echo "==> packaging/install.sh"
bash "$ROOT/packaging/install.sh" --release "$release" ${dest:+--dest "$dest"} --no-sysctl-apply \
  || fail "packaging/install.sh failed"

# 3. The units: the service holds no capability, and the socket unit passes it the trap port.
echo "==> systemd-analyze verify"
unit="$dest/usr/lib/systemd/system/imedge.service"
socket_unit="$dest/usr/lib/systemd/system/imedge-traps.socket"
systemd-analyze verify "$unit" "$socket_unit" \
  || fail "systemd-analyze verify refuses the unit imedge.service or imedge-traps.socket"
if grep -Eq '^(AmbientCapabilities|CapabilityBoundingSet)=' "$unit"; then
  fail "the unit imedge.service grants a capability"
fi
grep -qx 'Service=imedge.service' "$socket_unit" \
  || fail "the unit imedge-traps.socket passes its socket to no imedge.service"

# 4. The socket directory of the tmpfiles entry.
echo "==> /run/imedge"
uid="$(id -u imedge)" || fail "no service user imedge"
[[ -d "$dest/run/imedge" ]] || fail "systemd-tmpfiles made no directory /run/imedge"
got="$(stat -c '%u %a' "$dest/run/imedge")"
[[ "$got" == "$uid 755" ]] || fail "/run/imedge has the owner and mode '$got', not '$uid 755' of imedge"

# 5. ICMP without a capability.
echo "==> net.ipv4.ping_group_range"
gid="$(getent group imedge | cut -d: -f3)"
[[ -n "$gid" ]] || fail "no group imedge"
ping_file="$dest/etc/sysctl.d/60-imedge-ping.conf"
if [[ -f "$ping_file" ]]; then
  range="$(sed -n 's/^net\.ipv4\.ping_group_range = //p' "$ping_file")"
else
  range="$(sysctl -n net.ipv4.ping_group_range)" || fail "cannot read net.ipv4.ping_group_range"
fi
read -r low high <<< "$range"
if ! [[ "$low" =~ ^[0-9]+$ && "$high" =~ ^[0-9]+$ ]] || ((low > gid || gid > high)); then
  fail "net.ipv4.ping_group_range '$range' leaves the group imedge ($gid) out"
fi
echo "$range"

# 6. The program runs.
echo "==> imedge --version"
version="$("$dest/usr/bin/imedge" --version)" || fail "imedge --version failed"
[[ "$version" == "imedge "* ]] || fail "imedge --version printed '$version'"
echo "$version"

# 7. A configuration written as the service user.
echo "==> imedge init as imedge"
config="$dest/var/lib/imedge/check-install.toml"
rm -f "$config"
runuser -u imedge -- "$dest/usr/bin/imedge" init --output "$config" \
  || fail "imedge init as the service user failed"
grep -qx '\[node\]' "$config" || fail "imedge init wrote no section [node] to $config"
[[ "$(stat -c '%u' "$config")" == "$uid" ]] || fail "$config is not the service user's"
rm -f "$config"

# 8. The licence that comes with the programs.
echo "==> /usr/share/doc/imedge"
for file in LICENSE THIRD-PARTY-NOTICES.md; do
  installed="$dest/usr/share/doc/imedge/$file"
  # Compared by bash, since cmp of diffutils is not in every image.
  [[ -f "$installed" && "$(< "$installed")" == "$(< "$ROOT/$file")" ]] \
    || fail "install.sh did not install $file as $installed"
  [[ "$(stat -c '%a' "$installed")" == 644 ]] || fail "$installed is not of mode 0644"
done

echo "The installation passed: the unit, the tmpfiles entry, the ICMP range, imedge --version, imedge init as imedge, and the licence."
