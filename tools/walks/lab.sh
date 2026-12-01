#!/usr/bin/env bash
#
# A lab of real SNMP agents inside the Dev Container, for tools/walks/walks.py and the tests that
# replay its captures: two net-snmp agents, each with an FRR bgpd attached over AgentX, and a BGP
# session between the two bgpd in the default VRF.
#
# Usage:
#   bash tools/walks/lab.sh install
#   bash tools/walks/lab.sh start [DIR]
#   bash tools/walks/lab.sh stop [DIR]
#
# install installs from the Debian archive what the lab needs beyond the postCreateCommand
# (OPS-devcontainer-carries-arm64-musl-headers §2, which brings the net-snmp tools): snmpd, frr,
# and frr-snmp, FRR's AgentX module, after it fetched the package lists. It starts nothing; the
# container runs no systemd.
#
# start writes the configuration under DIR (default .scratch/walks/lab, which git ignores) and
# starts, as the current user:
#   - snmpd on udp:127.0.0.2:16161 and on udp:127.0.0.3:16161, read-only community imedge-lab for
#     127.0.0.0/8, each the AgentX master of a socket under DIR;
#   - bgpd of AS 65001 on 127.0.0.2 and of AS 65002 on 127.0.0.3, both on TCP port 11179, each a
#     subagent of one snmpd, which serves its BGP4-MIB (1.3.6.1.2.1.15) and the BGP4V2-MIB draft
#     (1.3.6.1.3.5.1).
# The Dev Container lacks NET_ADMIN and KVM, so the lab uses no namespace, VRF, or container: the
# addresses are loopback addresses, which Linux answers on all of 127.0.0.0/8, and bgpd runs
# without zebra (-Z), installs no route (-n), and skips its change of user (-S). A VRF other than
# the default is therefore out of reach here. start waits until both sessions are established;
# where they are not, it stops what it started. It writes DIR/credentials.conf, of mode 0600, for
# walks.py. The community is the lab's alone and no secret.
#
# stop stops what start started, by the pid files under DIR, and waits until each has ended.
#
# To capture: python3 tools/walks/walks.py capture --profile linux-net-snmp --name NAME \
#   --credentials .scratch/walks/lab/credentials.conf -- 127.0.0.2:16161

# -E: the ERR trap of start fires inside the functions it calls too.
set -Eeuo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
lab_dir=""
community="imedge-lab"

usage() {
  sed -n '7,10p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,3\}//' >&2
  exit 2
}

install() {
  sudo apt-get update -q
  sudo apt-get install -y -q --no-install-recommends snmpd frr frr-snmp
}

# One router: snmpd and bgpd of the address, AS, and peer given.
router() {
  local dir="$1" name="$2" address="$3" as="$4" peer="$5" peer_as="$6"
  mkdir -p "$dir/$name/conf" "$dir/$name/run" "$dir/$name/persist"
  cat > "$dir/$name/snmpd.conf" << EOF
rocommunity $community 127.0.0.0/8
master agentx
agentXSocket unix:$dir/$name/agentx
agentXPerms 0660 0770
EOF
  # net-snmp's subagent in bgpd reads frr.conf in SNMPCONFPATH for the master's socket.
  echo "agentXSocket unix:$dir/$name/agentx" > "$dir/$name/conf/frr.conf"
  cat > "$dir/$name/bgpd.conf" << EOF
hostname $name
agentx
router bgp $as
 bgp router-id $address
 no bgp ebgp-requires-policy
 neighbor $peer remote-as $peer_as
 neighbor $peer port 11179
 neighbor $peer update-source $address
 neighbor $peer disable-connected-check
 neighbor $peer description peer of $name
EOF
  SNMP_PERSISTENT_DIR="$dir/$name/persist" snmpd -m '' -I -smux -C -c "$dir/$name/snmpd.conf" \
    -Lf "$dir/$name/snmpd.log" -p "$dir/$name/snmpd.pid" "udp:$address:16161"
  SNMPCONFPATH="$dir/$name/conf" nohup /usr/lib/frr/bgpd -S -Z -n -l "$address" -p 11179 \
    --limit-fds 1024 -f "$dir/$name/bgpd.conf" -i "$dir/$name/bgpd.pid" \
    --vty_socket "$dir/$name/run" -A 127.0.0.1 -P 0 -M snmp --log "file:$dir/$name/bgpd.log" \
    > "$dir/$name/bgpd.out" 2>&1 &
}

start() {
  local dir="$1" i address
  for command in snmpd /usr/lib/frr/bgpd; do
    command -v "$command" > /dev/null || {
      echo "lab.sh: $command is missing; run: bash tools/walks/lab.sh install" >&2
      exit 1
    }
  done
  mkdir -p "$dir"
  dir="$(cd "$dir" && pwd)"
  (umask 077 && printf 'defVersion 2c\ndefCommunity %s\n' "$community" > "$dir/credentials.conf")
  lab_dir="$dir"
  trap stop_lab ERR
  router "$dir" frr-a 127.0.0.2 65001 127.0.0.3 65002
  router "$dir" frr-b 127.0.0.3 65002 127.0.0.2 65001
  # bgpPeerState 6 is established.
  for address in 127.0.0.2 127.0.0.3; do
    for i in $(seq 60); do
      if grep -q 'INTEGER: 6$' <<< "$(snmpwalk -m '' -On -v 2c -c "$community" \
        "$address:16161" 1.3.6.1.2.1.15.3.1.2 2> /dev/null)"; then
        break
      fi
      if ((i == 60)); then
        echo "lab.sh: no established session on $address; see $dir" >&2
        stop "$dir"
        exit 1
      fi
      sleep 1
    done
  done
  trap - ERR
  echo "lab.sh: up; snmpd on 127.0.0.2:16161 and 127.0.0.3:16161, credentials in" \
    "$dir/credentials.conf"
}

# The ERR trap of start: it stops what start started, by the directory start set, so that no path
# is spliced into the trap's text.
stop_lab() {
  stop "$lab_dir"
}

stop() {
  local dir="$1" file pid i
  for file in "$dir"/*/bgpd.pid "$dir"/*/snmpd.pid; do
    [[ -f "$file" ]] || continue
    pid="$(cat "$file")"
    kill "$pid" 2> /dev/null || true
    for i in $(seq 50); do
      kill -0 "$pid" 2> /dev/null || break
      ((i < 50)) || kill -9 "$pid" 2> /dev/null || true
      sleep 0.1
    done
    rm -f "$file"
  done
}

case "${1:-}" in
  install) install ;;
  start) start "${2:-$repo/.scratch/walks/lab}" ;;
  stop) stop "${2:-$repo/.scratch/walks/lab}" ;;
  *) usage ;;
esac
