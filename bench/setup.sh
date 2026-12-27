#!/usr/bin/env bash
# Mirrors im-edge/node@65f829b: the readiness line of Redis 6 the node waits for
# Mirrors im-edge/metrics-feature@46e7280: the rrdtool paths of the metrics feature's package
#
# Prepares the Dev Container for the PHP node: the baseline benchmark, the contract tests that
# start the node (crates/imedge-contract-tests/php-node.py and php-mesh.py), and
# bench/icingaweb2.sh, which adds what Icinga Web 2 needs beyond it. lab/imedge/Containerfile
# repeats its PHP, ev, rrdtool, and Redis steps for the lab.
# The postCreateCommand runs it once; running it again changes nothing.
#
# It installs from the Debian archive what the PHP node needs beyond the test services of
# OPS-devcontainer-carries-arm64-musl-headers §2: PHP with the extensions the node and its
# features require, Composer, and Redis, and it builds the PHP extension ev from PECL, which
# Debian does not package: the node asks for ev or event "for better performance", and without
# either its discovery crashes on the stream_select loop of Revolt. It also adjusts three things
# the PHP node takes for granted:
#   - snmpsim 1.2 from pipx lacks its dependency pysmi, without which it does not start;
#   - the metrics feature runs /opt/rrdtool/bin/rrdcached and rrdtool, the paths of its RPM;
#   - the node waits for the readiness line of Redis 6, which Redis 8 no longer prints, so
#     /usr/bin/redis-server is diverted and bench/redis-server-shim adds that line.
# The services run as processes inside the container, never as containers of the host
# (OPS-devcontainer-carries-arm64-musl-headers §6).
#
# Usage: bash bench/setup.sh

set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

# The postCreateCommand fetched the package lists just before; a run by hand on older lists
# fetches them again.
if [[ -z "$(find /var/lib/apt/lists -maxdepth 1 -name '*_Packages' -mmin -1440 -print -quit \
  2> /dev/null)" ]]; then
  sudo apt-get update -q
fi
sudo apt-get install -y -q --no-install-recommends \
  php-cli php-curl php-gmp php-mbstring php-mysql php-redis php-xml php-zip \
  composer redis-server unzip php-dev php-pear make gcc

if ! grep -qx ev <<< "$(php -m)"; then
  { yes '' || true; } | sudo pecl install ev
  php_version="$(php -r 'echo PHP_MAJOR_VERSION . "." . PHP_MINOR_VERSION;')"
  echo "extension=ev.so" | sudo tee "/etc/php/$php_version/mods-available/ev.ini" > /dev/null
  sudo phpenmod -s cli ev
fi

if ! "$HOME/.local/share/pipx/venvs/snmpsim/bin/python" -c 'import pysmi' 2>/dev/null; then
  pipx inject snmpsim pysmi
fi

sudo install -d /opt/rrdtool/bin
sudo ln -sfn /usr/bin/rrdcached /opt/rrdtool/bin/rrdcached
sudo ln -sfn /usr/bin/rrdtool /opt/rrdtool/bin/rrdtool

if [[ ! -e /usr/bin/redis-server.distrib ]]; then
  sudo dpkg-divert --local --rename --divert /usr/bin/redis-server.distrib --add /usr/bin/redis-server
fi
sudo install -m 0755 "$here/redis-server-shim" /usr/bin/redis-server

# Debian starts a system Redis and MariaDB on installation; the benchmark runs its own.
sudo service redis-server stop >/dev/null 2>&1 || true
sudo service mariadb stop >/dev/null 2>&1 || true
echo "bench/setup.sh: the container is ready for scripts/bench-baseline.sh"
