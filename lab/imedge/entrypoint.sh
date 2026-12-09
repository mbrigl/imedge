#!/usr/bin/env bash
# Mirrors im-edge/node@65f829b: the home directory layout, IMEDGE_SOCKET, and the node.* and ca.*
# methods
# Mirrors im-edge/metrics-feature@46e7280: metrics.createStore and the store named snmp
# Mirrors im-edge/snmp-feature@e264775: the metricStore setting, and its refusal of
# snmp_credential.tenant_uuid
# Mirrors im-edge/inventory-feature@5701d2b: the dsn setting, the central schema and its migration
# record, and the rows of datanode, snmp_credential, and snmp_agent
#
# Runs a PHP IMEdge node of the lab (lab/README.md) in one of two roles, IMEDGE_ROLE:
#
#   hub   the snmp, metrics, and inventory features. On its first start it loads the central
#         schema into the database, signs its own certificate with its CA, and listens for edge
#         nodes on HUB_LISTEN, persistently.
#   edge  the snmp and metrics features. On its first start it has the hub's CA sign its
#         certificate through the hub's control socket at HUB_SOCKET, enters itself into the
#         hub's table datanode, optionally the demo target LAB_DEMO_TARGET, and connects to the
#         hub at HUB_ADDRESS, persistently.
#
# The one-time steps follow php-mesh.py of crates/imedge-contract-tests, as does the order a PHP
# node needs: it creates its key when it first listens, so a node listens once before it hands
# out its certificate signing request. A marker in the node's home records that they are done.
# Started as root, it prepares the shared socket directory and runs the node as user imedge.

set -euo pipefail

: "${IMEDGE_ROLE:?set IMEDGE_ROLE to hub or edge}"
: "${IMEDGE_PHP:=/opt/imedge}"
: "${IMEDGE_SOCKET:=/run/imedge/node.sock}"
: "${DB_HOST:=db}" "${DB_PORT:=3306}" "${DB_NAME:=imedge}" "${DB_USER:=imedge}"
: "${DB_PASSWORD:?set DB_PASSWORD}"
: "${HUB_LISTEN:=0.0.0.0:5661}"
: "${HUB_ADDRESS:=hub:5661}"
: "${HUB_SOCKET:=/run/imedge-hub/node.sock}"
: "${EDGE_KEY_LISTEN:=127.0.0.1:5662}"
: "${LAB_DEMO_TARGET:=}"
export IMEDGE_SOCKET

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
run_dir="$(dirname "$IMEDGE_SOCKET")"

if [[ "$(id -u)" == 0 ]]; then
  # The socket directory is shared with Icinga Web 2, whose web server is in the group imedge.
  install -d -o imedge -g imedge -m 2770 "$run_dir"
  chown imedge:imedge "$HOME"
  umask 0007
  exec setpriv --reuid=imedge --regid=imedge --init-groups "$0" "$@"
fi

log() { echo "lab/imedge[$IMEDGE_ROLE]: $*" >&2; }
php_node="$IMEDGE_PHP/node/bin/imedge"
conf="$HOME/.imedge"
marker="$conf/lab-setup-done"
ready="$run_dir/lab-ready"

rpc_at() { php "$here/rpc.php" "$@"; }
rpc() { rpc_at "$IMEDGE_SOCKET" "$@"; }
# A JSON array of the given strings (jq's --args would take a PEM's leading dashes for options).
# shellcheck disable=SC2016 # PHP's $argv, not the shell's
params() { php -r 'echo json_encode(array_slice($argv, 1), JSON_UNESCAPED_SLASHES);' -- "$@"; }

# Retries a call while the node is still starting what answers it, up to two minutes.
rpc_retry() {
  local i
  for ((i = 0; i < 120; i++)); do
    if rpc "$@" 2> /dev/null; then return 0; fi
    sleep 1
  done
  rpc "$@"
}

export MYSQL_PWD="$DB_PASSWORD"
sql() { mariadb --skip-ssl -h "$DB_HOST" -P "$DB_PORT" -u "$DB_USER" -N -B "$DB_NAME" "$@"; }
hex() { tr -d '-' <<< "$1"; }

node=""
start_node() {
  rm -f "$ready"
  _="$php_node" "$php_node" daemon &
  node=$!
  local i
  for ((i = 0; i < 120; i++)); do
    kill -0 "$node" 2> /dev/null || { log "the node exited while starting"; exit 1; }
    if rpc node.getUuid > /dev/null 2>&1; then return 0; fi
    sleep 1
  done
  log "the node did not answer on $IMEDGE_SOCKET"
  exit 1
}
stop_node() {
  kill -TERM "$node" 2> /dev/null || true
  wait "$node" || true
  node=""
}
trap 'stop_node; exit 0' TERM INT

enable_features() {
  local name
  mkdir -p "$conf/features-enabled" "$conf/feature"
  for name in "$@"; do
    ln -sfn "$IMEDGE_PHP/$name-feature" "$conf/features-enabled/$name"
  done
}

wait_for_db() {
  local i
  for ((i = 0; i < 120; i++)); do
    if sql -e 'SELECT 1' > /dev/null 2>&1; then return 0; fi
    sleep 1
  done
  sql -e 'SELECT 1'
}

# The central schema, once. mysql.sql holds the column of migration 15 but records version 14,
# and the snmp feature refuses that column, snmp_credential.tenant_uuid, as php-mesh.py drops it.
load_schema() {
  if [[ -n "$(sql -e "SHOW TABLES LIKE 'datanode'")" ]]; then return 0; fi
  log "loading the central schema into $DB_NAME"
  sql < "$IMEDGE_PHP/inventory-feature/schema/mysql.sql"
  sql -e "INSERT IGNORE INTO schema_migration VALUES (15, 'inventory', NOW());
    ALTER TABLE snmp_credential DROP COLUMN tenant_uuid;"
}

# The metric store, once: the first start creates it, and the snmp feature reads its path at start.
create_store() {
  if [[ -f "$conf/feature/snmp.json" ]]; then return 0; fi
  log "creating the metric store"
  start_node
  rpc_retry metrics.createStore "$(params snmp "$HOME/metrics")" > /dev/null
  stop_node
  jq -n --arg store "$HOME/metrics" '{metricStore: $store}' > "$conf/feature/snmp.json"
}

# Has the CA behind `sign_socket` sign this node's certificate, and trusts that CA.
enroll() {
  local sign_socket="$1" key_listen="$2" csr cert ca
  rpc_retry node.listen "$(jq -cn --arg a "$key_listen" '[$a, false]')" > /dev/null
  rpc node.stopListening "$(jq -cn --arg a "$key_listen" '[$a, false]')" > /dev/null
  csr="$(rpc node.getCsr)"
  cert="$(rpc_at "$sign_socket" ca.sign "$(params "$csr")")"
  rpc node.setSignedCertificate "$(params "$cert")" > /dev/null
  ca="$(rpc_at "$sign_socket" ca.getCaCertificate)"
  rpc node.addTrustedCa "$(params "$ca")" > /dev/null
}

setup_hub() {
  log "signing the hub's certificate and listening on $HUB_LISTEN"
  enroll "$IMEDGE_SOCKET" "$HUB_LISTEN"
  rpc node.listen "$(jq -cn --arg a "$HUB_LISTEN" '[$a, true]')" > /dev/null
}

setup_edge() {
  local i uuid name ip
  log "waiting for the hub at $HUB_SOCKET"
  for ((i = 0; i < 600; i++)); do
    [[ -e "$(dirname "$HUB_SOCKET")/lab-ready" ]] && break
    sleep 1
  done
  [[ -e "$(dirname "$HUB_SOCKET")/lab-ready" ]] || { log "the hub never got ready"; exit 1; }
  log "having the hub's CA sign the edge node's certificate"
  enroll "$HUB_SOCKET" "$EDGE_KEY_LISTEN"
  uuid="$(rpc node.getUuid)"
  name="$(rpc node.getName)"
  log "entering $name ($uuid) into the hub's database"
  # A plain INSERT: the label is unique, and a second node of the same name must fail here.
  if [[ -z "$(sql -e "SELECT 1 FROM datanode WHERE uuid = 0x$(hex "$uuid")")" ]]; then
    sql -e "INSERT INTO datanode (uuid, label, db_stream_position)
      VALUES (0x$(hex "$uuid"), '${name//\'/}', '0-0');"
  fi
  if [[ -n "$LAB_DEMO_TARGET" ]]; then
    IFS=. read -r a b c d <<< "$LAB_DEMO_TARGET"
    ip="$(printf '%02x%02x%02x%02x' "$a" "$b" "$c" "$d")"
    log "entering the demo target $LAB_DEMO_TARGET (SNMPv2c, community public)"
    # Fixed UUIDs of the demo; the lifecycle "Business as usual" and the environment
    # "Production" of the central schema.
    sql -e "INSERT IGNORE INTO snmp_credential (credential_uuid, credential_name, snmp_version,
        security_name, security_level) VALUES
        (0x1ab0c0de000040008000000000000001, 'public', '2c', 'public', 'noAuthNoPriv');
      INSERT IGNORE INTO snmp_agent (agent_uuid, credential_uuid, datanode_uuid, lifecycle_uuid,
        environment_uuid, ip_address, ip_protocol, snmp_port, label) VALUES
        (0x1ab0c0de000040008000000000000002, 0x1ab0c0de000040008000000000000001,
         0x$(hex "$uuid"), 0xd71539b650f25ccf804f2980b8d8217b, 0xb8ac93707916500d8d5f49a769f51ad4,
         0x$ip, 'ipv4', 161, 'snmpsim');"
  fi
  log "connecting to the hub at $HUB_ADDRESS"
  rpc node.connect "$(jq -cn --arg a "$HUB_ADDRESS" '[$a, true]')" > /dev/null
}

case "$IMEDGE_ROLE" in
  hub)
    wait_for_db
    load_schema
    enable_features snmp metrics inventory
    jq -n --arg dsn "mysql:host=$DB_HOST;port=$DB_PORT;dbname=$DB_NAME" \
      --arg user "$DB_USER" --arg password "$DB_PASSWORD" \
      '{dsn: $dsn, username: $user, password: $password}' > "$conf/feature/inventory.json"
    ;;
  edge)
    wait_for_db
    enable_features snmp metrics
    ;;
  *)
    log "unknown role $IMEDGE_ROLE"
    exit 2
    ;;
esac

create_store
start_node
if [[ ! -e "$marker" ]]; then
  "setup_$IMEDGE_ROLE"
  touch "$marker"
fi
touch "$ready"
log "ready: $(rpc node.getName) $(rpc node.getUuid)"
wait "$node"
