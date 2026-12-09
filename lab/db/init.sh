#!/usr/bin/env bash
# Runs once, when the MariaDB container initializes an empty data directory (the image's
# /docker-entrypoint-initdb.d). The image itself creates the database MARIADB_DATABASE, the hub's
# central database, and the user MARIADB_USER; this adds Icinga Web 2's database for that user.
# The hub loads the central schema itself (lab/imedge/entrypoint.sh).

set -euo pipefail

mariadb --protocol=socket -uroot -p"$MARIADB_ROOT_PASSWORD" << EOF
CREATE DATABASE IF NOT EXISTS icingaweb2 CHARACTER SET utf8mb4;
GRANT ALL ON icingaweb2.* TO '$MARIADB_USER'@'%';
EOF
