#!/usr/bin/env bash
#
# Stands up Icinga Web 2 with the IMEdge module inside the Dev Container, beside the PHP hub of
# crates/imedge-contract-tests/php-mesh.py, for the manual checks of the README's runbook
# (Switching an edge node from PHP to Rust, step 3: web-grapher, node views, discovery views).
# It is for the Dev Container alone: it links paths under /run and logs everyone in as an admin.
#
# Usage:
#   bash bench/icingaweb2.sh install [DIR]
#   bash bench/icingaweb2.sh serve DIR NAME PORT NODE_SOCKET DB_SOCKET
#   bash bench/icingaweb2.sh responders DIR SNMPREC ADDRESS...
#
# install fetches the pinned releases below into DIR (default .scratch/icingaweb2), checks their
# SHA-256, and unpacks them: Icinga Web 2, its two PHP libraries, the module incubator, and the
# IMEdge module from its RPM, whose vendor directory holds the imedge/web-* packages. The
# incubator's Composer dependencies come from its composer.lock, which pins each by the commit
# reference of its source, not by a SHA-256; Composer runs without scripts and plugins. install
# also installs from the Debian archive what this needs beyond bench/setup.sh: php-gd and
# php-intl, libarchive-tools (bsdtar) for the RPM, chromium with fonts-dejavu-core and
# fonts-liberation as the headless browser, and socat for responders. Nothing of it enters the
# repository: DIR lies under the ignored .scratch/.
#
# serve runs one instance, NAME (lower-case letters, digits, and _), on 127.0.0.1:PORT with
# PHP's built-in web server. The external backend logs every request in as "admin" (REMOTE_USER),
# whose role holds the permission "*"; that suits a bench alone. The first serve of a NAME writes
# its configuration under DIR/etc-NAME and creates in the MariaDB at DB_SOCKET, as the current
# user, the database icingaweb2_NAME and the user icingaweb that Icinga Web 2 and the module log
# in as; the module reads the hub's database imedge, or the database IMEDGE_DATABASE names in the
# environment of that first serve, such as that of a Rust hub in MySQL mode beside the PHP hub's
# on the same server. The module talks to the node at the fixed
# path /run/imedge/node.sock, so serve links that path to NODE_SOCKET, and
# /run/mysqld/mysqld.sock to DB_SOCKET, with sudo; two instances with different nodes therefore
# run one after the other, not at once.
#
# responders serves the SNMP walk SNMPREC (such as <php-mesh workdir>/hub/sim/data/public.snmprec)
# at UDP port 161 of each ADDRESS (such as 127.0.0.2 127.0.0.3), for the discovery views, whose
# discovery asks port 161 alone. snmpsim answers on high ports as the current user, and socat
# binds port 161 as root and forwards to them as nobody. Each ADDRESS must be a loopback
# address 127.x.y.z. It runs until it is interrupted.
#
# Two quirks of this setup, both outside the node:
#   - PHP's built-in server takes Icinga Web 2's webrouter.php as its router, as
#     `icingacli web serve` does; public/index.php as router serves no static file.
#   - react/async 4 of icinga-php-thirdparty runs the event loop to its end when a request ends,
#     and the module's RPC client never closes its connection to the node, so every request that
#     asked the node would hang. A file prepended to each request stops the loop at shutdown.
#
# A screenshot of a view: chromium --headless --no-sandbox --window-size=1600,1000 \
#   --virtual-time-budget=8000 --screenshot=OUT.png http://127.0.0.1:PORT/imedge/nodes

set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo="$(dirname "$here")"

# Pinned releases: name, URL, SHA-256.
releases=(
  "icingaweb2-v2.13.2.tar.gz
https://github.com/Icinga/icingaweb2/archive/refs/tags/v2.13.2.tar.gz
647a7cf164e78c6418faa3d6a01823b475b1b355fa61f1e70fe4df07853eb6b9"
  "icinga-php-library-v0.19.3.tar.gz
https://github.com/Icinga/icinga-php-library/archive/refs/tags/v0.19.3.tar.gz
c85b6d41d4654e6e963cd688d682e22cdb00ffddbe2f2bafbb7f03c29ec89ae4"
  "icinga-php-thirdparty-v0.15.4.tar.gz
https://github.com/Icinga/icinga-php-thirdparty/archive/refs/tags/v0.15.4.tar.gz
3601071920347d5c50b81ec373dff984929adc700fa87be020c6f9dd3af43d9e"
  "icingaweb2-module-incubator-v0.23.0.tar.gz
https://github.com/Icinga/icingaweb2-module-incubator/archive/refs/tags/v0.23.0.tar.gz
3180e0e6af0d32d5c1478f36a011afcdc1d1540fd2c784fed1c4584f4058f603"
  "icingaweb2-module-imedge-0.20.0+rc8-1.noarch.rpm
https://github.com/im-edge/icingaweb2-module-imedge/releases/download/v0.20.0-rc8/icingaweb2-module-imedge-0.20.0+rc8-1.noarch.rpm
ddd4553c39fed39f0fe4bb07435f7935c861301fdeb8c8b00a14a0cb4b57c5d0"
)

usage() {
  sed -n '8,11p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,3\}//' >&2
  exit 2
}

fetch() {
  local dl="$1" entry name url sum
  mkdir -p "$dl"
  for entry in "${releases[@]}"; do
    { read -r name; read -r url; read -r sum; } <<< "$entry"
    if [[ ! -f "$dl/$name" ]]; then
      curl -fsSL -o "$dl/$name.part" "$url"
      mv "$dl/$name.part" "$dl/$name"
    fi
    echo "$sum  $dl/$name" | sha256sum --check --quiet
  done
}

unpack() {
  local dir="$1" archive="$2" into="$3"
  rm -rf "${dir:?}/$into"
  mkdir -p "$dir/$into"
  tar -xzf "$dir/dl/$archive" -C "$dir/$into" --strip-components=1
}

install() {
  local dir="$1" rpm
  sudo apt-get install -y -q --no-install-recommends php-gd php-intl libarchive-tools chromium \
    fonts-dejavu-core fonts-liberation socat
  fetch "$dir/dl"
  unpack "$dir" icingaweb2-v2.13.2.tar.gz icingaweb2
  unpack "$dir" icinga-php-library-v0.19.3.tar.gz lib/icinga-php/ipl
  unpack "$dir" icinga-php-thirdparty-v0.15.4.tar.gz lib/icinga-php/vendor
  unpack "$dir" icingaweb2-module-incubator-v0.23.0.tar.gz modules/incubator
  composer install --no-dev --no-interaction --no-scripts --no-plugins --quiet \
    --working-dir="$dir/modules/incubator"
  rpm="$dir/rpm"
  rm -rf "$rpm" "$dir/modules/imedge"
  mkdir -p "$rpm"
  bsdtar -xf "$dir/dl/icingaweb2-module-imedge-0.20.0+rc8-1.noarch.rpm" -C "$rpm"
  mv "$rpm/usr/share/icingaweb2/modules/imedge" "$dir/modules/imedge"
  rm -rf "$rpm"
  cat > "$dir/stop-loop.php" <<'EOF'
<?php
// Stops the ReactPHP event loop when a request ends (see bench/icingaweb2.sh).
register_shutdown_function(static function (): void {
    if (class_exists('React\EventLoop\Loop', false)) {
        \React\EventLoop\Loop::stop();
    }
});
EOF
  echo "bench/icingaweb2.sh: installed into $dir"
}

configure() {
  local dir="$1" name="$2" db_socket="$3" etc="$1/etc-$2" imedge="${IMEDGE_DATABASE:-imedge}"
  if [[ ! "$imedge" =~ ^[a-z0-9_]+$ ]]; then
    echo "bench/icingaweb2.sh: $imedge is no database name" >&2
    exit 2
  fi
  local -a sql=(mariadb --no-defaults -S "$db_socket" -u "$(id -un)")
  mkdir -p "$etc/enabledModules" "$etc/modules/imedge" "$dir/storage-$name" "$dir/log"
  ln -sfn "$dir/modules/imedge" "$etc/enabledModules/imedge"
  ln -sfn "$dir/modules/incubator" "$etc/enabledModules/incubator"
  "${sql[@]}" -e "CREATE DATABASE IF NOT EXISTS icingaweb2_$name CHARACTER SET utf8mb4;
    CREATE USER IF NOT EXISTS 'icingaweb'@'localhost' IDENTIFIED BY 'icingaweb';
    GRANT ALL ON $imedge.* TO 'icingaweb'@'localhost';
    GRANT ALL ON icingaweb2_$name.* TO 'icingaweb'@'localhost';"
  if [[ -z "$("${sql[@]}" -N -e "SHOW TABLES FROM icingaweb2_$name")" ]]; then
    "${sql[@]}" "icingaweb2_$name" < "$dir/icingaweb2/schema/mysql.schema.sql"
  fi
  cat > "$etc/config.ini" <<EOF
[global]
module_path = "$dir/modules"
config_backend = "db"
config_resource = "icingaweb_db"
show_stacktraces = "1"

[logging]
log = "file"
file = "$dir/log/$name.log"
level = "DEBUG"
EOF
  printf '[autologin]\nbackend = "external"\n' > "$etc/authentication.ini"
  printf '[admins]\nusers = "admin"\npermissions = "*"\n' > "$etc/roles.ini"
  {
    for resource in "imedge_db $imedge" "icingaweb_db icingaweb2_$name"; do
      read -r section database <<< "$resource"
      printf '[%s]\ntype = "db"\ndb = "mysql"\nhost = "localhost"\ndbname = "%s"\n' \
        "$section" "$database"
      printf 'username = "icingaweb"\npassword = "icingaweb"\ncharset = "utf8mb4"\n\n'
    done
  } > "$etc/resources.ini"
  printf '[db]\nresource = "imedge_db"\n' > "$etc/modules/imedge/config.ini"
}

serve() {
  local dir="$1" name="$2" port="$3" node_socket="$4" db_socket="$5"
  [[ -f "$dir/stop-loop.php" ]] || { echo "run: bash bench/icingaweb2.sh install $dir" >&2; exit 1; }
  [[ -f "$dir/etc-$name/config.ini" ]] || configure "$dir" "$name" "$db_socket"
  sudo mkdir -p /run/imedge /run/mysqld
  sudo ln -sfn "$node_socket" /run/imedge/node.sock
  sudo ln -sfn "$db_socket" /run/mysqld/mysqld.sock
  echo "bench/icingaweb2.sh: $name on http://127.0.0.1:$port/imedge/nodes, node $node_socket"
  cd "$dir/icingaweb2"
  PHP_CLI_SERVER_WORKERS=4 ICINGAWEB_CONFIGDIR="$dir/etc-$name" \
    ICINGAWEB_STORAGEDIR="$dir/storage-$name" ICINGAWEB_LIBDIR="$dir/lib/icinga-php" \
    REMOTE_USER=admin exec php -d auto_prepend_file="$dir/stop-loop.php" \
    -S "127.0.0.1:$port" -t "$dir/icingaweb2/public" \
    "$dir/icingaweb2/library/Icinga/Application/webrouter.php"
}

responders() {
  local dir="$1" snmprec="$2" python port=26400
  shift 2
  local work="$dir/responders" variation address
  local -a endpoints=() forwards=()
  # Only loopback addresses, checked before anything runs as root.
  for address in "$@"; do
    if [[ ! "$address" =~ ^127\.([0-9]{1,3})\.([0-9]{1,3})\.([0-9]{1,3})$ ]] \
      || ((BASH_REMATCH[1] > 255 || BASH_REMATCH[2] > 255 || BASH_REMATCH[3] > 255)); then
      echo "bench/icingaweb2.sh: $address is no address 127.x.y.z" >&2
      exit 2
    fi
  done
  python="$HOME/.local/share/pipx/venvs/snmpsim/bin/python"
  variation="$("$python" -I -c 'import os, snmpsim; print(os.path.dirname(snmpsim.__file__))')"
  variation="$variation/variation"
  rm -rf "$work"
  mkdir -p "$work/data" "$work/cache"
  cp "$snmprec" "$work/data/public.snmprec"
  # sudo passes the signal on to its socat.
  trap 'if ((${#forwards[@]})); then sudo -n kill "${forwards[@]}" 2>/dev/null || true; fi' EXIT
  trap 'exit 130' INT
  for address in "$@"; do
    endpoints+=("--agent-udpv4-endpoint=$address:$port")
    # socat binds port 161 as root; each forked child serves as nobody.
    sudo -n socat "UDP4-RECVFROM:161,bind=$address,fork,su=nobody" "UDP4:$address:$port" &
    forwards+=("$!")
    port=$((port + 1))
  done
  echo "bench/icingaweb2.sh: SNMP responders at port 161 of $*"
  "$(command -v snmpsim-command-responder)" --data-dir="$work/data" --cache-dir="$work/cache" \
    --variation-modules-dir="$variation" --variation-modules-dir="$here/snmpsim" \
    --log-level=error --logging-method=stderr "${endpoints[@]}"
}

absolute() {
  mkdir -p "$1"
  (cd "$1" && pwd)
}

case "${1:-}" in
  install)
    [[ $# -le 2 ]] || usage
    install "$(absolute "${2:-$repo/.scratch/icingaweb2}")"
    ;;
  serve)
    [[ $# -eq 6 && "$3" =~ ^[a-z0-9_]+$ ]] || usage
    serve "$(absolute "$2")" "$3" "$4" "$5" "$6"
    ;;
  responders)
    [[ $# -ge 4 ]] || usage
    responders "$(absolute "$2")" "$3" "${@:4}"
    ;;
  *)
    usage
    ;;
esac
