#!/usr/bin/env bash
#
# Takes the hub back to the PHP hub after `imedge-hub switch`, until the operator accepts the Rust
# hub (docs/plan/hub/22-switch-and-rollback-of-the-hub.md): stops the Rust hub and its socket
# unit imedge-hub.socket, moves that unit and the tmpfiles override of /run/imedge aside, applies
# the node's tmpfiles entry again, which gives /run/imedge back to imedge, gives the PHP hub's
# metric store back to imedge, and starts the PHP hub. In MySQL mode the PHP hub starts on the same
# database, which holds every row the Rust hub wrote (DAT-hub-optionally-on-php-mysql §7); in
# SQLite mode it starts on its own database, which the import left unchanged, so every write over
# REST since the switch is lost. The script leaves the Rust hub's state directory as it is, its
# token file and ca.fingerprint among it, and the PHP hub's directory CA as well. It reaches no
# edge host (API-hub-node-protocol §12): the runbook then runs `imedge hub follow <PHP hub UUID>`
# on every edge host.
#
# Usage, as root on the hub host:
#     imedge-hub-rollback.sh [--config FILE] [--tmpfiles FILE] [--socket-unit FILE] [--store DIR]
#         [--aside DIR]
#         [--stop-hub COMMAND] [--apply-tmpfiles COMMAND] [--give-store COMMAND]
#         [--start-php COMMAND]
#
#   --config          the hub's configuration the switch wrote (/etc/imedge-hub/hub.toml), whose
#                     [icinga] metric_store names the PHP hub's metric store where --store is not
#                     given
#   --tmpfiles        the override the switch wrote in MySQL mode (/etc/tmpfiles.d/imedge.conf);
#                     the script refuses one the switch did not write
#   --socket-unit     the socket unit the switch wrote in MySQL mode
#                     (/etc/systemd/system/imedge-hub.socket)
#   --store           the PHP hub's metric store of Icinga performance data, which the switch gave
#                     to imedge-hub; by default the metric_store of [icinga] of --config, none
#                     where it names none
#   --aside           where the override and the socket unit go
#                     (/var/lib/imedge-hub/rolled-back-<date and time>)
#   --stop-hub        stops the Rust hub and removes its enable links, the socket unit first where
#                     it is installed (systemctl disable --now imedge-hub.socket &&
#                     systemctl disable --now imedge-hub)
#   --apply-tmpfiles  applies the node's tmpfiles entry once the override is gone (systemctl
#                     daemon-reload && systemd-tmpfiles --create /usr/lib/tmpfiles.d/imedge.conf)
#   --give-store      gives the store, in $STORE, back to the PHP hub's user
#                     (chown -R imedge:imedge -- "$STORE")
#   --start-php       starts the PHP hub (systemctl enable --now imedge)
#
# Each COMMAND runs through bash -c. The defaults fit a host with systemd; a test passes its own,
# as crates/imedge-hub/tests/switch.rs and crates/imedge-contract-tests/switch-hub.py do.
#
# Exit code 0 once the PHP hub's start command succeeded, 1 when a step fails (the steps before
# stay done; the script says "failed: <step>"), 2 on an unknown argument. A rerun after a failed
# run goes on: each step does nothing where its work is done.

set -Eeuo pipefail

config=/etc/imedge-hub/hub.toml
tmpfiles=/etc/tmpfiles.d/imedge.conf
socket_unit=/etc/systemd/system/imedge-hub.socket
store=""
aside=""
stop=""
apply="systemctl daemon-reload && systemd-tmpfiles --create /usr/lib/tmpfiles.d/imedge.conf"
# shellcheck disable=SC2016 # $STORE expands in the step's own bash, not here
give='chown -R imedge:imedge -- "$STORE"'
start="systemctl enable --now imedge"
# The first line of each file the switch writes, by which the script knows them.
marker="# Written by imedge-hub switch:"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --config | --tmpfiles | --socket-unit | --store | --aside | --stop-hub | --apply-tmpfiles | \
      --give-store | --start-php)
      if [[ $# -lt 2 ]]; then
        echo "imedge-hub-rollback: $1 needs a value" >&2
        exit 2
      fi
      case "$1" in
        --config) config="$2" ;;
        --tmpfiles) tmpfiles="$2" ;;
        --socket-unit) socket_unit="$2" ;;
        --store) store="$2" ;;
        --aside) aside="$2" ;;
        --stop-hub) stop="$2" ;;
        --apply-tmpfiles) apply="$2" ;;
        --give-store) give="$2" ;;
        --start-php) start="$2" ;;
      esac
      shift 2
      ;;
    *)
      echo "imedge-hub-rollback: unknown argument '$1'" >&2
      exit 2
      ;;
  esac
done
# The PHP hub's metric store, by default from [icinga] metric_store of the switched configuration.
if [[ -z "$store" && -f "$config" ]]; then
  store="$(awk '
    /^[[:space:]]*\[/ { section = $0; gsub(/[[:space:]"]/, "", section) }
    section == "[icinga]" && /^[[:space:]]*metric_store[[:space:]]*=/ {
      sub(/^[^=]*=[[:space:]]*"/, ""); sub(/"[[:space:]]*(#.*)?$/, ""); print; exit
    }' "$config")"
fi
aside="${aside:-/var/lib/imedge-hub/rolled-back-$(date +%Y%m%d-%H%M%S)}"

current="start"
trap 'echo "imedge-hub-rollback: failed: $current" >&2; exit 1' ERR

step() {
  current="$1"
  echo "imedge-hub-rollback: $1" >&2
  STORE="$store" bash -c "$2"
}

refuse() {
  trap - ERR
  echo "imedge-hub-rollback: $1; nothing changed" >&2
  exit 1
}

# Whether the file $1 is one the switch wrote.
ours() {
  [[ -f "$1" && ! -L "$1" ]] && [[ "$(head -n 1 -- "$1")" == "$marker"* ]]
}

for file in "$tmpfiles" "$socket_unit"; do
  if [[ -e "$file" || -L "$file" ]] && ! ours "$file"; then
    refuse "$file was not written by imedge-hub switch; move it away by hand where it is the \
switch's"
  fi
done
if [[ -n "$store" && ! -d "$store" ]]; then
  refuse "no directory $store of --store"
fi
if [[ -z "$stop" ]]; then
  stop="systemctl disable --now imedge-hub"
  if [[ -e "$socket_unit" ]]; then
    stop="systemctl disable --now imedge-hub.socket && $stop"
  fi
fi

step "stop the Rust hub" "$stop"
current="move the switch's files to $aside"
mkdir -p -- "$(dirname -- "$aside")"
mkdir -m 0700 -- "$aside" 2> /dev/null || [[ -d "$aside" ]]
for file in "$socket_unit" "$tmpfiles"; do
  if [[ -e "$file" ]]; then
    echo "imedge-hub-rollback: move $file to $aside" >&2
    mv -- "$file" "$aside/$(basename -- "$file")"
  fi
done
step "apply the node's tmpfiles entry, which gives /run/imedge back to imedge" "$apply"
if [[ -n "$store" ]]; then
  step "give the PHP hub's metric store $store back to imedge" "$give"
fi
step "start the PHP hub" "$start"
trap - ERR
echo "imedge-hub-rollback: the PHP hub runs again; run 'imedge hub follow <PHP hub UUID>' on \
every edge host" >&2
