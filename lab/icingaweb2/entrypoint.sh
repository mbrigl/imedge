#!/usr/bin/env bash
# Configures Icinga Web 2 for the lab (lab/README.md) and runs Apache in the foreground.
#
# On every start it writes /etc/icingaweb2 from the environment: the database ICINGAWEB_DB for
# Icinga Web 2's own configuration and users, the hub's database IMEDGE_DB for the IMEdge module,
# and the modules incubator and imedge enabled. Once, it loads Icinga Web 2's schema and creates
# the user ICINGAWEB_ADMIN with ICINGAWEB_ADMIN_PASSWORD, whose role holds the permission "*".
# The module reaches the hub's control socket at /run/imedge/node.sock, a volume of the hub.

set -euo pipefail

: "${DB_HOST:=db}" "${DB_PORT:=3306}" "${DB_USER:=imedge}"
: "${DB_PASSWORD:?set DB_PASSWORD}"
: "${ICINGAWEB_DB:=icingaweb2}" "${IMEDGE_DB:=imedge}"
: "${ICINGAWEB_ADMIN:=admin}"
: "${ICINGAWEB_ADMIN_PASSWORD:?set ICINGAWEB_ADMIN_PASSWORD}"

log() { echo "lab/icingaweb2: $*" >&2; }
export MYSQL_PWD="$DB_PASSWORD"
sql() { mariadb --skip-ssl -h "$DB_HOST" -P "$DB_PORT" -u "$DB_USER" -N -B "$ICINGAWEB_DB" "$@"; }

for ((i = 0; i < 120; i++)); do
  if sql -e 'SELECT 1' > /dev/null 2>&1; then break; fi
  sleep 1
done
sql -e 'SELECT 1' > /dev/null

if [[ -z "$(sql -e "SHOW TABLES LIKE 'icingaweb_user'")" ]]; then
  log "loading Icinga Web 2's schema into $ICINGAWEB_DB"
  sql < /usr/share/icingaweb2/schema/mysql.schema.sql
fi
if [[ -z "$(sql -e "SELECT name FROM icingaweb_user WHERE name = '${ICINGAWEB_ADMIN//\'/}'")" ]]; then
  log "creating the user $ICINGAWEB_ADMIN"
  hash="$(ICINGAWEB_ADMIN_PASSWORD="$ICINGAWEB_ADMIN_PASSWORD" \
    php -r 'echo password_hash(getenv("ICINGAWEB_ADMIN_PASSWORD"), PASSWORD_DEFAULT);')"
  sql -e "INSERT INTO icingaweb_user (name, active, password_hash, ctime)
    VALUES ('${ICINGAWEB_ADMIN//\'/}', 1, '$hash', NOW());"
fi

etc=/etc/icingaweb2
mkdir -p "$etc/enabledModules" "$etc/modules/imedge"
ln -sfn /usr/share/icingaweb2-modules/incubator "$etc/enabledModules/incubator"
ln -sfn /usr/share/icingaweb2-modules/imedge "$etc/enabledModules/imedge"
cat > "$etc/config.ini" << 'EOF'
[global]
module_path = "/usr/share/icingaweb2-modules"
config_backend = "db"
config_resource = "icingaweb_db"
show_stacktraces = "1"

[logging]
log = "php"
level = "WARNING"
EOF
printf '[icingaweb2]\nbackend = "db"\nresource = "icingaweb_db"\n' > "$etc/authentication.ini"
printf '[admins]\nusers = "%s"\npermissions = "*"\n' "$ICINGAWEB_ADMIN" > "$etc/roles.ini"
{
  for resource in "imedge_db $IMEDGE_DB" "icingaweb_db $ICINGAWEB_DB"; do
    read -r section database <<< "$resource"
    printf '[%s]\ntype = "db"\ndb = "mysql"\nhost = "%s"\nport = "%s"\ndbname = "%s"\n' \
      "$section" "$DB_HOST" "$DB_PORT" "$database"
    printf 'username = "%s"\npassword = "%s"\ncharset = "utf8mb4"\n\n' "$DB_USER" "$DB_PASSWORD"
  done
} > "$etc/resources.ini"
printf '[db]\nresource = "imedge_db"\n' > "$etc/modules/imedge/config.ini"
chown -R www-data:www-data "$etc"
chmod 0750 "$etc"
chmod 0640 "$etc/resources.ini"

log "serving http://localhost/icingaweb2/imedge/nodes in the container"
# Apache's own environment, as apache2ctl reads it; envvars expects unset variables to be empty.
set +u
# shellcheck source=/dev/null
source /etc/apache2/envvars
set -u
rm -f "$APACHE_PID_FILE"
exec apache2 -D FOREGROUND
