#!/usr/bin/env bash
#
# Takes one switched edge node back to its PHP node (OPS-edges-switch-one-by-one §3): stops the
# Rust node, moves its own files aside, puts the PHP node's package back, and starts the PHP node
# again with its data. The migration (`imedge migrate-php`) reads the PHP node's files and never
# writes them, so the PHP node finds its configuration, certificate, Redis dumps, and metric
# stores as it left them; the RRD files hold the measurements of the Rust node as well. The
# script touches neither the PHP hub nor its database (§4).
#
# Usage, as root on the edge node:
#     imedge-rollback-php.sh [--config FILE] [--home DIR] [--aside DIR]
#         [--stop COMMAND] [--swap COMMAND] [--start COMMAND]
#
#   --config   the Rust node's configuration (/etc/imedge/node.toml)
#   --home     the home directory of the service user (/var/lib/imedge), where the migration put
#              the state store and the directory pki
#   --aside    where the Rust node's files go (<home>/rolled-back-<date and time>)
#   --stop     stops the Rust node (systemctl stop imedge)
#   --swap     replaces the Rust node's package by the PHP node's
#              (dnf -y swap imedge-node-rust imedge-node)
#   --start    starts the PHP node (systemctl enable --now imedge)
#
# Each COMMAND runs through bash -c. The defaults fit a host with systemd and dnf; a test or a
# host without them passes its own, as crates/imedge-contract-tests/switch-edge.py does.
#
# Exit code 0 once the PHP node's start command succeeded, 1 when a step fails (the steps before
# stay done; the script says "failed: <step>"), 2 on an unknown argument. A rerun after a failed
# run goes on where that run stopped: the stores' inventories move before the configuration, and
# the list of the stores stays in <home>/.imedge-rollback-stores until the rollback is done.

# errtrace: the trap reports a step that fails inside a function, such as a move, too.
set -Eeuo pipefail

config=/etc/imedge/node.toml
home=/var/lib/imedge
aside=""
stop="systemctl stop imedge"
swap="dnf -y swap imedge-node-rust imedge-node"
start="systemctl enable --now imedge"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --config | --home | --aside | --stop | --swap | --start)
      if [[ $# -lt 2 ]]; then
        echo "imedge-rollback-php: $1 needs a value" >&2
        exit 2
      fi
      case "$1" in
        --config) config="$2" ;;
        --home) home="$2" ;;
        --aside) aside="$2" ;;
        --stop) stop="$2" ;;
        --swap) swap="$2" ;;
        --start) start="$2" ;;
      esac
      shift 2
      ;;
    *)
      echo "imedge-rollback-php: unknown argument '$1'" >&2
      exit 2
      ;;
  esac
done
aside="${aside:-$home/rolled-back-$(date +%Y%m%d-%H%M%S)}"
# The list of the metric stores, kept until the rollback is done, so that a rerun after a
# partial run still finds the stores' inventories once the configuration has gone aside.
list="$home/.imedge-rollback-stores"

current="start"
trap 'echo "imedge-rollback-php: failed: $current" >&2; exit 1' ERR

step() {
  current="$1"
  echo "imedge-rollback-php: $1" >&2
  bash -c "$2"
}

# The directories of the metric stores: the keys of the tables [metric-stores."<directory>"]
# or [metric-stores.'<directory>'] of the configuration, with blanks and a comment after them,
# read before anything moves; without the configuration, the list of an earlier run.
current="read the metric stores"
stores=()
if [[ -f "$config" ]]; then
  pattern='^[[:space:]]*\[[[:space:]]*metric-stores\.("([^"]*)"|'"'"'([^'"'"']*)'"'"')[[:space:]]*\][[:space:]]*(#.*)?$'
  while IFS= read -r line || [[ -n "$line" ]]; do
    if [[ "$line" =~ $pattern ]]; then
      stores+=("${BASH_REMATCH[2]}${BASH_REMATCH[3]}")
    fi
  done <"$config"
  printf '%s\n' "${stores[@]}" >"$list"
elif [[ -f "$list" ]]; then
  while IFS= read -r line; do
    [[ -n "$line" ]] && stores+=("$line")
  done <"$list"
fi

step "stop the Rust node" "$stop"

current="move the Rust node's files to $aside"
echo "imedge-rollback-php: $current" >&2
mkdir -p "$aside"
moved=0
move() {
  current="move $1 to $aside/$2"
  if [[ -e "$1" ]]; then
    mkdir -p "$aside/$(dirname "$2")"
    mv "$1" "$aside/$2"
    moved=$((moved + 1))
  fi
}
# The configuration goes last, so that a rerun after a failed move still reads the stores.
for index in "${!stores[@]}"; do
  move "${stores[$index]}/imedge-rrd-inventory.jsonl" "stores/$index/imedge-rrd-inventory.jsonl"
  if [[ -e "$aside/stores/$index" ]]; then
    printf '%s\n' "${stores[$index]}" >"$aside/stores/$index/directory"
  fi
done
move "$home/state.redb" "state.redb"
move "$home/pki" "pki"
move "$config" "node.toml"
echo "imedge-rollback-php: moved $moved files" >&2

step "put the PHP node's package back" "$swap"
step "start the PHP node" "$start"
current="remove $list"
rm -f "$list"
trap - ERR
echo "imedge-rollback-php: the PHP node runs again; the Rust node's files are in $aside" >&2
