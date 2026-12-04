#!/usr/bin/env bash
#
# Takes one switched edge node back to its PHP node (OPS-edges-switch-one-by-one §3): fetches the
# PHP node's packages, stops and disables the Rust node and its socket unit of traps, installs the
# PHP node's packages again over the Rust node's program files, moves the Rust node's own files
# and that socket unit aside, and starts the PHP node with its data. The migration
# (`imedge migrate-php`) reads the PHP node's files and never writes them, so the PHP node finds
# its configuration, certificate, Redis dumps, and metric stores as it left them; the RRD files
# hold the measurements of the Rust node as well. The script touches neither the PHP hub nor its
# database (§4).
#
# Usage, as root on the edge node:
#     imedge-rollback-php.sh [--config FILE] [--home DIR] [--state DIR] [--aside DIR]
#         [--packages FILE] [--owner UID] [--socket-unit FILE] [--fetch COMMAND]
#         [--stop COMMAND] [--swap COMMAND] [--start COMMAND]
#
#   --config   the Rust node's configuration (/etc/imedge/node.toml)
#   --home     the home directory of the service user (/var/lib/imedge), where the migration put
#              the state store and the directory pki
#   --state    the rollback's own directory, which root created with mode 0700 in step 5 of the
#              README's switch (/var/lib/imedge-rollback); it holds the package list, the list of
#              the metric stores, and the Rust node's files once moved aside
#   --aside    where the Rust node's files go (<state>/rolled-back-<date and time>)
#   --packages the PHP node's packages, one name a line, which step 5 of the README's switch
#              wrote before it removed them (<state>/php-packages); without it, or without
#              imedge-node in it, the script refuses before it changes anything
#   --owner    the uid that must own the state directory, the package list, and the list's
#              directory (0); a test that runs as another user passes its own
#   --socket-unit
#              the Rust node's socket unit of traps (/usr/lib/systemd/system/imedge-traps.socket),
#              which no package of the PHP node owns; it goes aside with the Rust node's files, so
#              that no trap starts the PHP node's service imedge.service by it
#   --fetch    downloads those packages before anything changes, so that a repository out of
#              reach leaves the Rust node as it was (dnf -y install --downloadonly <packages>)
#   --stop     stops the Rust node and removes its enable link, the socket unit of traps first
#              where it is installed, since a trap on its port starts imedge.service again
#              (systemctl disable --now imedge-traps.socket && systemctl disable --now imedge)
#   --swap     installs the PHP node's packages, whose files take the places of the Rust node's
#              program, service, and tmpfiles entry of the README's "Installing the node"
#              (dnf -y install <packages> && systemctl daemon-reload)
#   --start    starts the PHP node, once systemd has forgotten the socket unit that went aside
#              (systemctl daemon-reload && systemctl enable --now imedge)
#
# Root installs what the package list names, so the list must not pass through anything the
# service user imedge controls, such as its home: the script refuses a state directory or a
# list's directory that is a symlink, is not owned by --owner, or that group or others may write,
# and a list that is no regular file of that owner or that group or others may write. A line of
# the list must be a name imedge-<lower-case letters, digits, and hyphens>: no version, which dnf
# would install as an up- or downgrade, no local .rpm file, no option, and no other package. The
# default commands run dnf from /, so that no name resolves to a file of the current directory.
#
# Each COMMAND runs through bash -c. The defaults fit a host with systemd and dnf; a test or a
# host without them passes its own, as crates/imedge-contract-tests/switch-edge.py does.
#
# Exit code 0 once the PHP node's start command succeeded, 1 when a step fails (the steps before
# stay done; the script says "failed: <step>"), 2 on an unknown argument. The swap comes before
# the move: a swap that fails leaves the Rust node's program and files in place, and
# `systemctl enable --now imedge` starts it again, `systemctl enable --now imedge-traps.socket`
# its port of traps. A rerun after a failed run goes on where that
# run stopped: dnf installs nothing that is installed already, the stores' inventories move
# before the configuration, and the list of the stores stays in <state>/stores and the list of
# the packages in place until the rollback is done; then the package list goes aside with the
# Rust node's files.

# errtrace: the trap reports a step that fails inside a function, such as a move, too.
set -Eeuo pipefail

config=/etc/imedge/node.toml
home=/var/lib/imedge
state=/var/lib/imedge-rollback
aside=""
packages=""
owner=0
socket_unit=/usr/lib/systemd/system/imedge-traps.socket
fetch=""
stop=""
swap=""
start="systemctl daemon-reload && systemctl enable --now imedge"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --config | --home | --state | --aside | --packages | --owner | --socket-unit | --fetch | \
      --stop | --swap | --start)
      if [[ $# -lt 2 ]]; then
        echo "imedge-rollback-php: $1 needs a value" >&2
        exit 2
      fi
      case "$1" in
        --config) config="$2" ;;
        --home) home="$2" ;;
        --state) state="$2" ;;
        --aside) aside="$2" ;;
        --packages) packages="$2" ;;
        --owner) owner="$2" ;;
        --socket-unit) socket_unit="$2" ;;
        --fetch) fetch="$2" ;;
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
if [[ ! "$owner" =~ ^[0-9]+$ ]]; then
  echo "imedge-rollback-php: --owner needs a numeric uid" >&2
  exit 2
fi
aside="${aside:-$state/rolled-back-$(date +%Y%m%d-%H%M%S)}"
packages="${packages:-$state/php-packages}"
# The list of the metric stores, kept until the rollback is done, so that a rerun after a
# partial run still finds the stores' inventories once the configuration has gone aside.
list="$state/stores"

current="start"
trap 'echo "imedge-rollback-php: failed: $current" >&2; exit 1' ERR

step() {
  current="$1"
  echo "imedge-rollback-php: $1" >&2
  bash -c "$2"
}

refuse() {
  trap - ERR
  echo "imedge-rollback-php: $1; nothing changed" >&2
  exit 1
}

# Refuses a path that is a symlink, is not owned by --owner, or that group or others may write.
owned() {
  local what="$1" path="$2" uid mode
  if [[ -L "$path" ]]; then
    refuse "$what $path is a symlink"
  fi
  read -r uid mode < <(stat -c '%u %a' -- "$path")
  if [[ "$uid" != "$owner" ]]; then
    refuse "$what $path is owned by uid $uid, not $owner"
  fi
  if ((8#$mode & 8#022)); then
    refuse "$what $path may be written by group or others (mode $mode)"
  fi
}

if [[ -L "$aside" ]]; then
  refuse "$aside is a symlink"
fi

# The PHP node's packages: `dnf remove imedge-node` of the switch took its features with it, so
# the rollback installs again exactly what the switch recorded, or refuses.
names=()
if [[ ! -e "$packages" && ! -L "$packages" ]]; then
  refuse "no list of the PHP node's packages at $packages (step 5 of the switch writes it with \
rpm -qa --qf '%{NAME}\n' 'imedge-*'); write it, one package a line, or pass --packages"
fi
owned "the package list" "$packages"
owned "the directory of the package list" "$(dirname -- "$packages")"
if [[ ! -f "$packages" ]]; then
  refuse "the package list $packages is no regular file"
fi
if [[ ! -d "$state" && ! -L "$state" ]]; then
  refuse "no directory $state (step 5 of the switch creates it with install -d -m 0700 -o root \
-g root); create it, or pass --state"
fi
owned "the state directory" "$state"
while IFS= read -r line || [[ -n "$line" ]]; do
  line="${line//[[:space:]]/}"
  [[ -z "$line" ]] && continue
  if [[ ! "$line" =~ ^imedge-[a-z0-9-]+$ ]]; then
    refuse "$packages: '$line' is no package name"
  fi
  names+=("$line")
done <"$packages"
if [[ " ${names[*]} " != *" imedge-node "* ]]; then
  refuse "$packages names no imedge-node"
fi
fetch="${fetch:-cd / && dnf -y install --downloadonly ${names[*]}}"
swap="${swap:-cd / && dnf -y install ${names[*]} && systemctl daemon-reload}"
# While the socket unit of traps listens, a trap on its port starts imedge.service again, the PHP
# node's service of the same name too; so the socket unit stops first, and is disabled for good.
if [[ -z "$stop" ]]; then
  stop="systemctl disable --now imedge"
  if [[ -e "$socket_unit" ]]; then
    stop="systemctl disable --now imedge-traps.socket && $stop"
  fi
fi
step "fetch the PHP node's packages (${names[*]})" "$fetch" ||
  refuse "the PHP node's packages cannot be fetched"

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
current="put the PHP node's packages back; an rpm transaction that got part way may have \
replaced some of the Rust node's files already: where rpm -qf /usr/bin/imedge names no package \
and dnf history info names no install of this run, the Rust node's program and files are in \
place and systemctl enable --now imedge starts it again (and systemctl enable --now \
imedge-traps.socket its port of traps); otherwise a rerun of this script \
completes the install"
echo "imedge-rollback-php: put the PHP node's packages back" >&2
bash -c "$swap"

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
move "$socket_unit" "imedge-traps.socket"
move "$config" "node.toml"
echo "imedge-rollback-php: moved $moved files" >&2

step "start the PHP node" "$start"
current="remove $list and move $packages aside"
rm -f "$list"
mv "$packages" "$aside/php-packages"
trap - ERR
echo "imedge-rollback-php: the PHP node runs again; the Rust node's files are in $aside" >&2
