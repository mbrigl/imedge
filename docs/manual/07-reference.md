# 7. Reference

[Manual](README.md) · previous: [Parallel operation](06-parallel-operation.md) · next:
[An enterprise number](08-enterprise-number.md)

Taken from the command line definitions (`crates/imedge-node/src/main.rs`,
`crates/imedge-hub/src/main.rs`), the configuration structures and their defaults
(`crates/imedge-node/src/config.rs`, `crates/imedge-hub/src/config.rs`), and `packaging/`. Each
command prints its full help with `--help`.

## Commands

### imedge

`imedge <command> [options]`; `--config` defaults to `/etc/imedge/node.toml` wherever it exists.

| Command | Options | What it does |
| --- | --- | --- |
| `run` | `--config` | Runs the node until SIGTERM or SIGINT, reporting readiness to systemd |
| `init` | `--name` (host name), `--role` (`edge`), `--output`, `--group` (`imedge`) | Writes the configuration of a new node with a new UUID; standard output without `--output`; never replaces a file; mode 0640 with the group; follows no link to `--output` |
| `import-php` | `--home` (`/var/lib/imedge`), `--env-file` (repeatable; `/etc/default/imedge`, `/etc/sysconfig/imedge`), `--role`, `--beside-hub`, `--output`, `--group` | Translates a PHP node's configuration; refuses a field it has no place for and a PHP node with the inventory feature; follows no link to `--output` or an `--env-file`, and run as root refuses a directory there that others may replace files in |
| `migrate-php` | as `import-php`, and `--peer ADDRESS=UUID` (repeatable), `--pki` (`<home>/pki`), `--redis-server` (`redis-server`), `--hub-position <ms>-<seq>`, `--hub-mysql`, `--hub-mysql-option` (repeatable), `--hub-database` (`imedge`), `--force`, `--owner` (`imedge`) | Switches a stopped PHP edge node to this node ([chapter 6](06-parallel-operation.md#switching-an-edge-node)); checks `--output` and `--env-file` as `import-php` does, trusting `--owner`, before it writes anything |
| `csr` | `--hub-link`, `--config` | Prints the node's certificate signing request, making the key first; of the peer links, or of `[hub-link]`; with `--hub-link` run as root, gives the key, and its directory where it made it, to `imedge`, as `enroll` does; reads `--config` as `enroll` does, with or without `--hub-link`; with `--hub-link` run as root, refuses where the user `imedge` does not exist; without `--hub-link`, refuses to run as root (`runuser -u imedge -- imedge csr`) |
| `certificate` | `--cert <PEM>`, `--hub-link`, `--config` | Stores the signed certificate; with `--hub-link` run as root, gives it, and its directory where it made it, to `imedge`, as `enroll` does; reads `--config` as `enroll` does; with `--hub-link` run as root, refuses where the user `imedge` does not exist; without `--hub-link`, refuses to run as root (`runuser -u imedge --`) |
| `trust` | `--ca-cert <PEM>`, `--hub-link`, `--config` | Trusts a CA certificate and prints the SHA-256 fingerprint of each; with `--hub-link`, trusts the one CA of the hub link and, run as root, gives it, and its directory where it made it, to `imedge`, as `enroll` does; reads `--config` as `enroll` does; with `--hub-link` run as root, refuses where the user `imedge` does not exist; without `--hub-link`, refuses to run as root (`runuser -u imedge --`) |
| `enroll` | `--address host:port`, `--pki` (`/var/lib/imedge/pki`), `--config` | Enrolls at the Rust hub with the token on standard input ([Constellation C](04-constellation-c.md#enrollment)); reads and changes `--config` through a walk that refuses a link at it or on the way, a `..`, a second hard link, and a file of more than 1 MiB, keeping the file's owner, group, and mode; run as root, refuses a directory there that others may replace files in |
| `hub follow <UUID>` | `--config` | Follows the Rust hub of `[hub-link]` or the PHP hub of `[mesh.peers]`; writes `followed-hub`; a running node takes it at once; refuses a link at `--config` or on the way |
| `hub accept` | `--config` | Accepts the followed Rust hub; writes `accepted-hub`; refused while the node follows the PHP hub; refuses a link at `--config` or on the way |
| `rpc` | `--command <method>`, `--target <node UUID>`, `--params <JSON>`, `--socket`, `--config` | Calls a method over the local socket, or through it of another node; without `--socket`, reads `--config` as `enroll` does, and run as root refuses where the user `imedge` does not exist; with `--socket`, reads no configuration |

### imedge-hub

`imedge-hub <command> [options]`; `--config` defaults to `/etc/imedge-hub/hub.toml`. Commands
marked *admin socket* reach the running hub and run as root or `imedge-hub`; commands marked
*mysql* need the build with the Cargo feature `mysql`.

| Command | Options | What it does |
| --- | --- | --- |
| `run` | `--config` | Runs the hub until SIGTERM or SIGINT, reporting readiness to systemd |
| `stream <node>` | `--clear` | *Admin socket.* How far the hub wrote the node's change stream, and the error that stopped it; `--clear` clears it, and the hub reads on within 12 s |
| `tenant list` / `create <name>` / `rename <tenant> <name>` / `delete <tenant>` | | *Admin socket.* Tenants; `rename` and `delete` take a UUID only; delete only one without objects and tokens |
| `token issue <tenant> <read\|admin>` / `list` / `revoke <id>` | `--expires` (none: no expiry), such as `90d` | *Admin socket.* API tokens, shown once |
| `enrollment issue` / `list` / `revoke <id>` | `--tenant`, `--roles`, `--node`, `--expires` (24 h, at most 7 days) | *Admin socket.* One-time enrollment tokens; without `[hub] switched`, only with `--node` |
| `lifecycle list` / `create <name>` / `change <id>` | `--enabled`, `--alarming`, `--monitoring`, `--discovery` (`true`/`false`; create: `true`, `false`, `false`, `false`), `--name` | *Admin socket.* Shared lifecycles |
| `environment list` / `create <name>` / `change <id>` | `--enabled`, `--name` | *Admin socket.* Shared environments |
| `node move <node> <tenant>` | | *Admin socket.* Moves a node to a tenant |
| `backup <directory>` | | Copies `inventory.db`, `api-tokens`, `ca.fingerprint`, `issued/`; through the hub, or from the database while none runs; prints the credential key id. Refused in MySQL mode |
| `ca fingerprint` | | The SHA-256 fingerprint of `keys/ca.pem` |
| `ca sign [request]` | `--roles` | *Admin socket.* Issues a node certificate from a request (standard input by default) |
| `certificates` | | *Admin socket.* The overview of node certificates and the PHP certificates still without UUID and roles |
| `import <source>` | one of `--php-store <UUID>`, `--no-php-store`, `--ends-mysql-mode` (required) | *mysql.* Imports the PHP hub's database that `[store.mysql]` of `source` names into an empty store; `--php-store` leaves the PHP hub's own metric store out, `--no-php-store` says it has none; `--ends-mysql-mode` reads the configuration in MySQL mode, refuses it without `[hub] switched`, and writes `[hub] switched` into `--config` |
| `switch <php.toml>` | see below | *mysql.* Switches the PHP hub to this hub |
| `migrate-php` | `--home`, `--env-file`, `--output` (`/etc/imedge-hub/hub.toml`), `--php-output` (`/etc/imedge-hub/php.toml`), `--shadow-database` (`imedge_shadow`), `--edge-output` (`/etc/imedge/node.toml`), `--password-file` (`/etc/imedge-hub/mysql.password`), `--edge-program` (`/usr/bin/imedge`), `--state-directory`, `--admin-socket` | *mysql.* Splits an all-in-one PHP node |
| `compare <php.toml>` | `--php-store` (required), `--rrd`, `--settle-window` (`2h`), `--catch-up` (`5m`), `--period` (`1d`), `--end`, `--relative` (0.01), `--absolute` (0), `--reports` (`reports/` of the state directory), `--node` (repeatable) | *mysql.* The comparison of the shadow operation |
| `credential-key rotate` | | With the hub stopped: seals every secret with a new key, deletes the old one |

Options of `switch`, each `COMMAND` run through `bash -c`:

| Option | Default |
| --- | --- |
| `--config` | `/etc/imedge-hub/hub.toml` |
| `--php-home` | `/var/lib/imedge` |
| `--edge-config` | `/etc/imedge/node.toml` |
| `--tmpfiles` | `/etc/tmpfiles.d/imedge.conf` |
| `--socket-unit` | `/etc/systemd/system/imedge-hub.socket` |
| `--stop-php` | `systemctl disable --now imedge` |
| `--start-php` | `systemctl enable --now imedge` |
| `--stop-hub` | `systemctl stop imedge-hub` |
| `--start-hub` | `systemctl enable --now imedge-hub` |
| `--apply-tmpfiles` | `systemd-tmpfiles --create /etc/tmpfiles.d/imedge.conf` |
| `--enable-socket` | `systemctl daemon-reload && systemctl enable --now imedge-hub.socket` |
| `--take-store` | `chown -R imedge-hub:imedge-hub -- "$STORE"` |
| `--give-store` | `chown -R imedge:imedge -- "$STORE"` |
| `--disable-socket` | `systemctl disable --now imedge-hub.socket` |
| `--restore-tmpfiles` | `systemctl daemon-reload && systemd-tmpfiles --create /usr/lib/tmpfiles.d/imedge.conf` |
| `--php-listener` | none; repeatable, besides the `listeners` of the PHP node's `node.json` |
| `--stopped-within` | 75 (seconds; a record not refreshed for 60 s counts as stopped) |

### Other programs

| Program | Options | What it does |
| --- | --- | --- |
| `imedge-shadow-compare` | `--php-node`, `--rust-node`, `--mysql` (program), `--mysql-option` (repeatable), `--database`, `--rrd STORE-UUID=DATA-DIRECTORY` (repeatable), `--rrdtool`, `--period` (86400), `--end`, `--resolution` (300), `--tolerance` (0.01), `--absolute-tolerance`, `--markdown`, `--json` | The comparison of an edge node; exit 0, 1 with differences, 2 when it cannot run |
| `imedge-rollback-php` | `--config`, `--home`, `--state` (`/var/lib/imedge-rollback`), `--aside`, `--packages`, `--owner`, `--socket-unit`, `--fetch`, `--stop`, `--swap`, `--start` | The rollback of an edge node |
| `imedge-hub-rollback` | `--config`, `--tmpfiles`, `--socket-unit`, `--store`, `--aside`, `--stop-hub`, `--apply-tmpfiles`, `--give-store`, `--start-php` | The rollback of the hub's switch; a rerun after a failure goes on |
| `packaging/install.sh` | `--release <dir>` (`bin` of an archive; by default `target/<arch>-unknown-linux-musl/release`), `--dest <dir>`, `--no-sysctl-apply`, `--web-user <user>`, `--hub` (the hub alone) | The installation of the edge node, or with `--hub` of the hub alone; exit 0, 1 when a step fails, 2 on an unknown argument |
| `packaging/release.sh` | `--binaries <dir>`, then `<tag>` (`node-v<version>` or `hub-v<version>`), `<target>`, `<out-dir>` | Builds and packs the release archives of a tag in a copy of the repository; reads `IMEDGE_ROLES_OID_BASE`; exit 0, 1 when the build or the version check fails, 2 on a wrong argument |

## node.toml

Unknown keys are refused. Paths are absolute.

| Key | Default | Meaning |
| --- | --- | --- |
| `[node] uuid`, `name` | required | The node's identity |
| `[node] role` | required | `edge`; `hub` and `all-in-one` are refused |
| `[node] socket` | `/run/imedge/node.sock` | The local socket of the compat RPC, mode 0660 |
| `[node] state` | `/var/lib/imedge/state.redb` | The state store |
| `[node] listeners` | none | Addresses of peer link listeners |
| `[node] connections` | none | Addresses of peers to connect to |
| `[node] followed-hub` | unset: the PHP hub of `[mesh.peers]`, else the hub of `[hub-link]` | The hub whose assignment the node applies |
| `[node] accepted-hub` | unset | The accepted Rust hub; the node then leaves out the PHP mesh |
| `[features.<name>] enabled`, `settings` | none | A PHP feature's settings, kept by the import; `features.snmp.settings.metricStore` chooses the metric store |
| `[metric-stores."<dir>"] name`, `uuid` | required per store | A metric store; other keys of a PHP store are kept |
| `[[scenarios]] name`, `protocol` (`tcp`, `icmp`), `interval` (seconds), `targets` | none | Scenarios of TCP and ICMP with targets of their own; SNMP targets come from the hub |
| `[rrd] rrdcached` | `/usr/bin/rrdcached` | |
| `[rrd] rrdtool` | `/usr/bin/rrdtool` | Gets no address of an rrdcached; the node flushes the files of a command's `DEF`s first and refuses a `DEF` other than `DEF:<vname>=<file>:<ds>:<CF>` with `step=`, `start=`, `end=`, `reduce=`, and a file whose name holds a `\` |
| `[rrd] locale` | `C.UTF-8` | `LC_ALL` of rrdtool |
| `[rrd] timezone` | the node's | `TZ` of rrdtool |
| `[mesh] ca` | `/var/lib/imedge/pki/ca.pem` | CAs of the peer links |
| `[mesh] certificate` | `/var/lib/imedge/pki/node.pem` | |
| `[mesh] key` | `/var/lib/imedge/pki/node.key` | |
| `[mesh] transition-mode` | unset: on until the acceptance | Accept a certificate without UUID as the role peer |
| `[mesh] transition-ca` | the only CA of `ca` | The PHP hub's CA, where `ca` holds several |
| `[mesh.peers] "<address>"` | none | The node UUID each connection must present |
| `[hub-link] address`, `uuid` | required in the section | The Rust hub |
| `[hub-link] ca` | `/var/lib/imedge/pki/hub-ca.pem` | |
| `[hub-link] certificate` | `/var/lib/imedge/pki/hub-node.pem` | |
| `[hub-link] key` | `/var/lib/imedge/pki/hub-node.key` | |
| `[snmp] php-scenarios` | `false` | Poll the PHP node's scenarios alone |
| `[snmp] allowed-networks` | unset: every address | Prefixes for credentials, at most 1,024; empty allows none |
| `[traps] listen` | required in the section | UDP address bound where systemd passes no socket |
| `[traps] per-target` | 1000 | Traps kept per target |

## hub.toml

Unknown keys are refused.

| Key | Default | Meaning |
| --- | --- | --- |
| `[node] uuid`, `name` | required | The hub's identity |
| `[node] role` | required | `hub` |
| `[hub] state_directory` | `/var/lib/imedge-hub` | |
| `[hub] admin_socket` | `/run/imedge-hub/admin.sock` | |
| `[hub] socket` | none | MySQL mode only: a local socket the hub binds itself where systemd passes none; refused inside `/run/imedge` |
| `[hub] switched` | `false` | The mark of the switch: without it the hub refuses an enrollment token without `--node`. The switch and `import --ends-mysql-mode` write it; set it by hand on a new installation alone ([SEC-tokens-name-node-until-switch §10](../adr/SEC-tokens-name-node-until-switch.md)) |
| `[hub-link] listen` | none: no hub link | `host:port` |
| `[rest] listen` | none: no REST | SQLite mode only; plain HTTP on a loopback address alone |
| `[rest] certificate`, `key` | none | Both or neither |
| `[store] backend` | `sqlite` | `sqlite` or `mysql` |
| `[store.mysql] socket` or `host` | one of them | The server |
| `[store.mysql] port` | 3306 | With `host` alone |
| `[store.mysql] database`, `user` | required | |
| `[store.mysql] password_file` | none: socket authentication | Mode 0600 or 0400, the hub's user's |
| `[store.mysql] ca` | the system's trust store | TLS to a host beyond the loopback |
| `[store.mysql] compare_interval` | 30 | Seconds, 1 to 86,400 |
| `[icinga] metric_store` | `metrics/icinga` of the state directory | The hub's own metric store |
| `[icinga] store_uuid` | derived from the hub's UUID | |
| `[icinga] spool_directory` | none | SQLite mode only |
| `[icinga] files_at_most` | 100000 | |
| `[icinga] rrdcached`, `rrdtool` | `/usr/bin/rrdcached`, `/usr/bin/rrdtool` | rrdtool gets no address of an rrdcached; as `[rrd] rrdtool`, the hub flushes the files of a command's `DEF`s first and refuses another form of `DEF` and a file whose name holds a `\` |
| `[icinga] locale` | `C` | |
| `[icinga] timezone` | the hub's | |
| `[icinga.api] url`, `user`, `password_file`, `ca` | required in the section | SQLite mode only; `https` |
| `[icinga.api] queue` | `imedge-hub` | |
| `[icinga.clickhouse] url`, `user`, `password_file` | required in the section | SQLite mode only |
| `[icinga.clickhouse] database`, `table` | `imedge`, `measurements` | |
| `[icinga.clickhouse] ca` | the system's trust store | |
| `[icinga.clickhouse] batch_rows`, `queue_batches` | 10000, 100 | |

The node's keys are written with hyphens (`followed-hub`), the hub's with underscores
(`state_directory`).

## Files and permissions

| Path | Owner, group, mode | Written by |
| --- | --- | --- |
| `/etc/imedge/node.toml` | the writer, `imedge`, 0640 | `imedge init`, `import-php`, `migrate-php`; `enroll`, `hub follow`, `hub accept` change it in place |
| `/var/lib/imedge` | `imedge`, 0750 | `install.sh` |
| `/var/lib/imedge/pki` | `imedge`, 0750 | `install.sh` (as `imedge`) |
| `/var/lib/imedge/pki/hub-node.key`, `.pending` | `imedge`, 0600 | `imedge enroll`, `imedge csr --hub-link` (the key), the renewal |
| `/var/lib/imedge/pki/hub-node.pem` | `imedge`, 0644 | `imedge enroll`, `imedge certificate --hub-link`, the renewal |
| `/var/lib/imedge/pki/hub-ca.pem` | `imedge`, 0644 | `imedge enroll`, `imedge trust --hub-link` |
| `/var/lib/imedge/pki/node.key` | `imedge`, 0600 | `imedge csr`, `migrate-php` |
| `/var/lib/imedge/state.redb` | `imedge` | the node |
| `/var/lib/imedge-rollback/` | root, 0700 | the operator, before `dnf remove`; the rollback |
| `/run/imedge` | `imedge`, 0755; root after a switch in MySQL mode | tmpfiles; `/etc/tmpfiles.d/imedge.conf` |
| `/run/imedge-edge` | `imedge`, 0750 | tmpfiles |
| `/run/imedge-hub` | `imedge-hub`, 0700 | tmpfiles |
| `/etc/sysctl.d/60-imedge-ping.conf` | root, 0644 | `install.sh` where needed |
| `/etc/imedge-hub` | root, `imedge-hub`, 0750 | `install.sh --hub` |
| `/etc/imedge-hub/hub.toml`, `php.toml`, `compare.env` | root, `imedge-hub`, 0640 | the operator; the switch, `migrate-php` |
| `/etc/imedge-hub/hub.toml.shadow-<date and time>` | | the switch |
| password files of MySQL and ClickHouse | `imedge-hub`, 0600 or 0400 | the operator |
| REST key, Icinga API password | `imedge-hub` 0600, or root with group `imedge-hub` 0640 | the operator |
| `/var/lib/imedge-hub` | `imedge-hub`, 0700 | `install.sh --hub`, systemd |
| `…/keys/` (`ca.key`, `ca.pem`, `node.key`, `node.pem`, `credential.key`) | `imedge-hub`, 0700, files 0600 | the hub at its first start |
| `…/ca.fingerprint` | `imedge-hub`, 0600 | the hub |
| `…/issued/` | `imedge-hub`, 0700, files 0600 | the CA |
| `…/api-tokens` | `imedge-hub`, 0600 | the admin socket |
| `…/inventory.db` (`-wal`, `-shm`), `inventory.lock` | `imedge-hub`, 0600 | SQLite mode |
| `…/metrics/icinga/` | `imedge-hub` | the Icinga ingest |
| `…/reports/compare-<UTC time>.md`, `.json` | `imedge-hub` | `imedge-hub compare` |
| `…/php-ca/`, `shadow-<date and time>/`, `rolled-back-<date and time>/` | | the switch, its rollback |
| `/etc/systemd/system/imedge-hub.socket`, `/etc/tmpfiles.d/imedge.conf` | root | the switch, MySQL mode |

The node refuses to start where its group or others may access the key of `[mesh]`, of
`[hub-link]`, or a pending key, and names the file and its mode.

## Units

| Unit | Installed | Enabled by |
| --- | --- | --- |
| `imedge.service` | `install.sh` | the operator; `Type=notify`, user `imedge`, `Restart=on-failure` after 30 s |
| `imedge-traps.socket` | `install.sh` | the operator; UDP 162, `FileDescriptorName=traps` |
| `imedge-hub.service` | `install.sh --hub` | the operator, or the switch; `Type=notify`, user `imedge-hub`, `StateDirectory=imedge-hub` |
| `imedge-hub-compare.service`, `.timer` | `install.sh --hub` | the operator; daily, `Persistent=true`, needs `/etc/imedge-hub/php.toml` and `compare.env` |
| `imedge-hub.socket` | the switch, under `/etc` | the switch; MySQL mode |

Every service runs with `NoNewPrivileges=yes`, `ProtectSystem=full`, `PrivateTmp=yes`, and
`KillMode=control-group`, which stops the rrdcached it started with it. Change a unit with
`systemctl edit`, whose drop-in under `/etc` outlives a new installation.

## Ports

| Port | Direction | Configured by |
| --- | --- | --- |
| UDP 161 (as a rule) | edge node to devices | the target's `port` |
| UDP 162 | devices to the edge node | `imedge-traps.socket` |
| TCP peer link, such as 5661 | edge node to PHP hub | `[node] connections`; PHP hub's listener |
| TCP hub link, such as 5670 | edge node to Rust hub | `[hub-link] listen` (hub), `[hub-link] address` (node) |
| TCP REST, such as 8443 | clients to the Rust hub | `[rest] listen` |
| TCP 3306 or a Unix socket | hub to MySQL or MariaDB | `[store.mysql]` |
| TCP Icinga API, such as 5665 | hub to Icinga 2 | `[icinga.api] url` |
| TCP ClickHouse HTTP(S) | hub to ClickHouse | `[icinga.clickhouse] url` |

## REST endpoints

Under `/api/v1`, each with `Authorization: Bearer <token>`; the full description is
`GET /api/v1/openapi.json`.

| Path | Methods | Role |
| --- | --- | --- |
| `/nodes`, `/inventory-records`, `/traps` (`?target=` required), `/metric-files` | GET | read |
| `/credentials`, `/targets`, `/lifecycles`, `/environments`, places, discovery rules and candidates | GET; POST, PATCH, DELETE | read; admin to write |
| `/measurements`, `/graphs` | GET | read |
| `/discovery-jobs`, `/discovery-jobs/{node}/{job}`, `…/stop` | GET, POST, DELETE | read; admin to change |
| `/metric-files/{id}/state`, `summaries`; `flush`, `forget`, `delete` | GET; POST | admin |
| `/targets/{id}/walk`, `/targets/{id}/scenarios/{scenario}`, `/targets/{id}/polls` | GET; POST | read; admin for `polls` |
| `/nodes/{node}/scenarios` | GET | read |
