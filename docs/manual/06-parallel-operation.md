# 6. Parallel operation, switch, and rollback

[Manual](README.md) · previous: [IMEdge in PHP](05-php.md) · next: [Reference](07-reference.md)

The migration runs PHP and Rust side by side before each switch, compares them, switches one part
at a time, and keeps a rollback open until the operator accepts the Rust part
([specification, *Strategy*](../SPECIFICATION.md#strategy)). This chapter summarises the README's
runbooks and adds what an operator decides on; the runbooks hold every detail and every refusal:

- [Switching an edge node from PHP to Rust](../../README.md#switching-an-edge-node-from-php-to-rust)
- [Shadow operation of the hub](../../README.md#shadow-operation-of-the-hub)
- [Following the Rust hub and accepting it](../../README.md#following-the-rust-hub-and-accepting-it)
- [Importing a PHP hub's database](../../README.md#importing-a-php-hubs-database)
- [Switching the hub](../../README.md#switching-the-hub)

Every step here runs on RHEL, Alma Linux, or Rocky Linux 8 or 9, where the PHP packages exist.

```mermaid
sequenceDiagram
  autonumber
  participant Op as Operator
  participant PE as PHP edge node
  participant RE as Rust edge node
  participant PH as PHP hub
  participant RH as Rust hub
  Note over PE,PH: Step 1 — edge nodes, one at a time
  Op->>RE: install beside PE, imedge init, metric store, php-scenarios
  RE->>PH: peer link; PH assigns copies of PE's targets
  loop daily
    Op->>Op: imedge-shadow-compare PE vs RE (rows, RRD series within 1 %)
  end
  Op->>PE: SAVE Redis, systemctl stop, record packages, dnf remove
  Op->>RE: install.sh, imedge migrate-php, systemctl enable --now
  RE->>PH: change stream continues above the hub's position
  Note over RE,PH: rollback: imedge-rollback-php
  Note over RE,RH: Step 2 — the hub
  Op->>RH: install --hub, hub.toml, copy (MySQL) or import (SQLite)
  Op->>RE: imedge enroll, restart — still follows PH
  RE->>PH: change stream from PH's position
  RE->>RH: change stream from RH's position
  loop daily
    Op->>Op: imedge-hub compare (timer), report in reports/
  end
  Op->>RH: imedge-hub switch php.toml — stops PH, takes over
  Op->>RE: imedge hub follow RH-UUID
  Note over PH,RH: rollback: imedge-hub-rollback, imedge hub follow PH-UUID
  Op->>RE: imedge hub accept (within 7 days)
  Op->>PH: remove the PHP CA, uninstall the PHP hub
```

## Shadow operation of an edge node

A Rust edge node polls the devices of a PHP edge node beside it, into a metric store of its own,
and a daily comparison holds both against each other.

1. Install the Rust node on a host of its own ([Constellation A](02-constellation-a.md)), with a
   metric store and `[snmp] php-scenarios = true`, so that it polls the scenarios the PHP node
   polls. Sign its certificate by the PHP hub's CA and start it.
2. In Icinga Web 2, give the Rust node a target of its own for each target of the PHP node, at the
   same address and with the same credential. The comparison pairs targets by address.
3. Run the comparison daily on a host that reaches the hub's database and both nodes' metric
   stores, such as from a systemd timer of the operator's:

   ```console
   $ imedge-shadow-compare --php-node <PHP node UUID> --rust-node <Rust node UUID> \
       --mysql-option --defaults-file=/etc/imedge/compare.cnf \
       --rrd <PHP store UUID>=<PHP store>/rrdcached/data \
       --rrd <Rust store UUID>=<Rust store>/rrdcached/data \
       --markdown report.md --json report.json
   ```

   The defaults file holds a section `[client]` with `user`, `password`, and `socket` or `host`,
   readable by the comparison's user alone; the program passes no password on a command line.

**What is compared.** The rows the hub wrote for each pair of targets, in every table the hub
writes; and the series of their RRD files over the period, by default the last 86,400 s at a
resolution of 300 s (`--period`, `--end`, `--resolution`). Numbers agree within a relative
tolerance of 0.01 (`--tolerance`) and an absolute one (`--absolute-tolerance`). A file that cannot
be read, or two files of one instance, is a difference too.

**Reading the report.** The Markdown groups each difference by target, table, and column; the JSON
lists them flat with the same three keys. The exit code is 0 without a difference, 1 with one, 2
when the comparison cannot run, such as without the database.

**Acceptance of an edge node.** The node switches once the comparisons of several days show no
difference that its scenarios do not explain, such as a table a device profile reads and the PHP
node does not. The operator judges that; no tool decides it. Before the switch, remove the Rust
node's targets and data node at the hub.

## Switching an edge node

On the PHP edge node, as root
([README, *2. Switch one edge node*](../../README.md#switching-an-edge-node-from-php-to-rust)):

1. Note the hub's node UUID: `imedge rpc --command node.getUuid` on the hub.
2. Keep Redis installed for the migration: `dnf mark install redis` (dnf 4) or
   `dnf mark user redis` (dnf 5); on a system with `valkey`, mark that and pass
   `--redis-server /usr/bin/valkey-server` later. The program `--redis-server` names must serve
   in the process the migration starts; one that forks or daemonizes, such as a wrapper that does
   not `exec` the server, is refused.
3. Let the hub catch up: the PHP node's last position, `last-generated-id` of
   `redis-cli -s /var/lib/imedge/redis/redis.sock XINFO STREAM db-stream-<node UUID>`, equals the
   hub's `datanode.db_stream_position` of the node.
4. Save each Redis, `redis-cli -s /var/lib/imedge/redis/redis.sock SAVE` and
   `redis-cli -s <store>/redis/redis.sock SAVE`, then `systemctl stop imedge`.
5. Record the packages in a directory of root's alone, then replace them:

   ```console
   # install -d -m 0700 -o root -g root /var/lib/imedge-rollback
   # rpm -qa --qf '%{NAME}\n' 'imedge-*' > /var/lib/imedge-rollback/php-packages
   # systemctl disable imedge
   # dnf remove imedge-node
   # packaging/install.sh --release bin      # in the unpacked edge node archive
   ```

6. Migrate, with the hub's position read again now that the PHP node stopped:

   ```console
   # imedge migrate-php --peer <hub address>=<hub UUID> --hub-position <position> \
       --output /etc/imedge/node.toml
   ```

   One `--peer` per address the PHP node connects to. `--hub-mysql-option=--defaults-file=…`
   reads the position from the hub's database instead. The migration reads and checks everything
   before it writes anything; it refuses a hub position below the PHP node's last position unless
   `--force`, and a symbolic link anywhere on its paths (name real paths with `--home`, `--pki`).
   It writes the configuration, copies the certificate, key, and CA into `/var/lib/imedge/pki`,
   takes over the RRD files of each metric store and the rows the node wrote, and gives what it
   wrote to `imedge`. It changes none of the PHP node's files.
7. `systemctl enable --now imedge`.

**Check.** At the hub, `db_stream_position` of the node moves on and `db_stream_error` stays NULL;
`node.getConnections` on the hub lists the node. On the node, `rrdtool last` of an RRD file the PHP
node created moves on. In Icinga Web 2, a graph of the node's target renders past the switch, the
node's page lists its connections, metric stores, features, and change stream, and a small
discovery job runs, shows its results, stops, and is deleted.

### Rollback of an edge node

```console
# imedge-rollback-php
```

It reads `/var/lib/imedge-rollback/php-packages` and refuses before it changes anything: without
the list or without `imedge-node` in it; where the list or its directory is a link, not root's,
or writable by group or others; and where a line is not a name `imedge-<lower-case letters,
digits, hyphens>`. It downloads the packages first, then stops and disables the socket unit of
traps and the Rust node, installs the recorded packages, moves the Rust node's own files aside
into `/var/lib/imedge-rollback/rolled-back-<date>`, and starts the PHP node. It touches neither
the hub nor its database. Check as above that the hub reads the PHP node's stream again.

## Shadow operation of the hub

The Rust hub runs beside the PHP hub, fed by the same Rust edge nodes, and a daily comparison
holds the two against each other. The PHP hub stays the production hub: it alone writes to Icinga,
serves `/run/imedge/node.sock`, and takes Icinga Web 2's writes.

**Set up**, as root on the PHP hub's host ([README](../../README.md#shadow-operation-of-the-hub);
note the [installation gap](03-constellation-b.md#installation) on a host of the PHP package):

1. Every edge node runs Rust and follows the PHP hub, which it does without `followed-hub`.
2. The Rust hub's database, while the PHP hub runs on:
   - MySQL mode: a copy from one consistent snapshot,
     `mariadb -e 'CREATE DATABASE imedge_shadow CHARACTER SET utf8mb4 COLLATE utf8mb4_bin'` and
     `mariadb-dump --single-transaction imedge | mariadb imedge_shadow`;
   - SQLite mode: `imedge-hub import /etc/imedge-hub/php-hub.toml --php-store <UUID>`, whose
     `[store.mysql]` names the PHP hub's database and `<UUID>` the `uuid` of the PHP hub's
     `.icinga-metrics/metric-store.json`, or `--no-php-store` instead where the PHP hub has no
     metric store of its own; the import refuses, writing nothing, without either
     ([README](../../README.md#importing-a-php-hubs-database)).
3. `/etc/imedge-hub/hub.toml`, mode 0640 of root and `imedge-hub`: the Rust hub's own UUID,
   `[hub-link] listen`, in MySQL mode `[store] backend = "mysql"` with `[store.mysql]` on
   `imedge_shadow`, in SQLite mode optionally `[icinga] spool_directory` of a second perfdata
   writer of Icinga 2 with a directory of its own. No `[hub] socket`, no `[icinga.api]`: the shadow
   hub writes nothing to Icinga and asks for no trap stream. No `[hub] switched`, the mark of the
   switch: the PHP hub holds nodes the shadow hub does not know, and the switch writes the mark.
4. `/etc/imedge-hub/php.toml`, same owner and mode, whose `[store.mysql]` names the PHP hub's
   database with a user that may `SELECT`; and `/etc/imedge-hub/compare.env`:

   ```sh
   PHP_STORE=<uuid of the PHP hub's .icinga-metrics/metric-store.json>
   COMPARE_OPTIONS=
   ```

5. MySQL mode: wait one minute after the copy, until the copied record of the PHP hub in
   `daemon_info` is stale; earlier the hub refuses to start.
6. `systemctl enable --now imedge-hub.service imedge-hub-compare.timer`.
7. On each edge host: issue a token with `--node`, `imedge enroll`, `systemctl restart imedge`.
   The shadow hub refuses a token without `--node` in either mode
   ([SEC-tokens-name-node-until-switch §3](../adr/SEC-tokens-name-node-until-switch.md)). The
   node keeps following the PHP hub, compares the Rust hub's assignment with it, and logs each
   difference.

### The comparison of the hubs

`imedge-hub-compare.timer` runs `imedge-hub-compare.service` once a day, as `imedge-hub`:

```console
# runuser -u imedge-hub -- imedge-hub compare --php-store <UUID> /etc/imedge-hub/php.toml
```

Run it as `imedge-hub`, as above: run as root, the comparison is refused, since its rrdtool asks the
hub's rrdcached to flush the files it reads, on a socket that `imedge-hub` controls.

**What is compared.** The nodes, the rows the change streams wrote, and the configuration each hub
hands the edge nodes, read from the PHP hub's database and the Rust hub's store, each on one
snapshot, without a write. The rows are compared exactly, entity by entity, and leave out the
files of each hub's own metric store of Icinga performance data, the PHP hub's named by
`--php-store`. With `--rrd <directory of that store>`, which holds `rrdcached/data`, the RRD
files of Icinga performance data are compared too, over `--period` (default `1d`), within
`--relative` (default 0.01) and `--absolute` (default 0), up to the end of the period less
`--settle-window` (default `2h`), which must exceed the PHP hub's rrdcached's `-w` plus `-z` plus
the longest check interval.

**Tolerances of position.** Each hub writes a node's rows with its position in one transaction.
Where the two stand at different positions of a node's stream, the comparison reads both again,
every 10 s for up to `--catch-up` (default `5m`), and takes that node's rows from a read at which
they agreed. A node still apart then is a difference.

**Reading the report.** Each run writes `compare-<UTC time>.md` and `.json` into
`/var/lib/imedge-hub/reports` (`--reports`) and keeps the earlier ones. The Markdown groups the
differences by target, table, and column, and names both positions of each node. Apart from the
differences it lists:

- *Configuration drift*: targets, discovery candidates, and credentials written into the PHP hub's
  database after the copy or the import; a secret shows as `(secret)`;
- *Rows the import leaves out*, SQLite mode: rows the PHP hub holds that the import leaves out by
  its own rule, one of the known differences of G-4;
- notes, such as a node read again until its positions agreed, or a metric store whose files only
  the PHP hub holds.

A run with a difference fails, so `systemctl --failed` shows it; drift and the rows the import
leaves out fail no run. A node neither hub knows fails the run. Until every edge node is linked to
both hubs, put `--node <UUID>` for each linked one into `COMPARE_OPTIONS`.

**Acceptance criterion of the shadow operation.** Criterion G-4: both hubs hold the same inventory
records, targets, and tenants ([specification](../SPECIFICATION.md#goals--success-criteria)). The
operator switches once the comparisons of the last days show no difference.

**Take the copy or the import again** after much drift: stop the hub, drop and copy
`imedge_shadow` again (MySQL), or move `inventory.db` with its `-wal` and `-shm` files aside and
import again with the same `--php-store <UUID>` or `--no-php-store` as in step 2 (SQLite; the CA
stays), start the hub. **Stop the shadow operation**:
`systemctl disable --now imedge-hub-compare.timer imedge-hub.service`, remove `[hub-link]` from
each edge node and restart it, drop `imedge_shadow`.

## Switching the hub

In one maintenance window, as root on the hub host
([README](../../README.md#switching-the-hub)). Before: every edge node is linked to the Rust hub
in shadow operation, and the comparisons are clean. In MySQL mode, grant the Rust hub's database
user on the PHP hub's database the rights it holds on the copy: the switch keeps `user` and
`password_file` and takes the server and the database from `php.toml`. The web server's user is a
member of `imedge-web`.

```console
# imedge-hub switch /etc/imedge-hub/php.toml
```

In order, the command:

1. refuses, changing nothing, where `hub.toml` holds the mark of the switch already, or another
   hub writes the PHP hub's database;
2. stops the PHP hub (`systemctl disable --now imedge`) and waits up to 75 s
   (`--stopped-within`) until its record in `daemon_info` is stopped or stale and none of its
   listeners accepts a connection; otherwise it starts it again and refuses;
3. SQLite mode: imports the PHP hub's database into a new database file;
4. copies the PHP hub's CA certificate and signed certificates, never its key, into `php-ca/`;
5. stops the shadow hub and checks once more that the PHP hub stays stopped; SQLite mode: moves
   the shadow database into `shadow-<date and time>/` and puts the import in place, keeping the
   token file, the credential key, and `ca.fingerprint`;
6. keeps `hub.toml` as `hub.toml.shadow-<date and time>` and writes the new one, with
   `[icinga] metric_store` and `store_uuid` of the PHP hub's metric store of Icinga performance
   data, and in SQLite mode that store's `spool_directory`, the perfdata spool the PHP hub read;
   in either mode it writes the mark of the switch, `[hub] switched = true`, which the kept file
   lacks ([SEC-tokens-name-node-until-switch §10](../adr/SEC-tokens-name-node-until-switch.md));
   it gives the store to `imedge-hub`;
7. MySQL mode: writes `/etc/tmpfiles.d/imedge.conf` and `/etc/systemd/system/imedge-hub.socket`,
   enables the socket, and sets the socket of an edge node beside the hub to
   `/run/imedge-edge/node.sock`;
8. starts the hub, and names the certificates without UUID and roles still to reissue.

A failure after the shadow hub's stop undoes the switch and says so; where the undo fails too, it
names what failed, and `imedge-hub-rollback` takes the PHP hub back. Each step's command is an
option, such as `--stop-php` or `--start-hub`, for hosts without systemd
([chapter 7](07-reference.md#imedge-hub)).

Then, on each edge host:

```console
# imedge hub follow <Rust hub UUID>
```

The node continues its change stream at the position the PHP hub stored, or the import took, and
offers the Rust hub the traps it kept meanwhile. In SQLite mode, add `[icinga.api]` to `hub.toml`
and restart the hub, since the import takes no Icinga API. The new `hub.toml` already reads the
spool, so `[icinga.api]` here is for the forwarding of traps: keep `spool_directory` as the one
source of performance data, and do not configure a second spool. With the spool and the API's
event stream both, each check result arrives twice
([chapter 4](04-constellation-c.md#optional-icinga-2-performance-data-and-traps)).

From the switch on, the hub knows every node, and issues an enrollment token without `--node`.
The rollback restores the kept `hub.toml`, which lacks the mark, so the hub of a new shadow
operation refuses such a token again.

**Check.** `imedge-hub stream <node UUID>` shows each stream flowing from the PHP hub's position;
`imedge rpc --command node.getHubSettings` shows the Rust hub as followed; Icinga Web 2 shows the
nodes and stores a target (MySQL mode); the PHP hub stays stopped and disabled;
`imedge-hub certificates` lists the certificates still to reissue.

### Acceptance

Until the acceptance each edge node keeps its peer link to the PHP hub, the transition mode, and
every entry of its change stream above the PHP hub's position, past 72 hours. Accept within 7 days
of the switch. A node keeps at most 500,000 entries of its stream, so a node that writes more than
about 70,000 entries a day must be accepted within `500,000 / entries per day` days; its health
report does not show that fill yet.

1. Reissue each certificate `imedge-hub certificates` lists without UUID and roles, then remove
   `php-ca/` from the state directory, so that the overview lists none; an edge node whose
   configuration does not name `transition-mode` keeps the transition mode on until then. The
   runbook does not say by which command a certificate of the PHP mesh is reissued.
2. On each edge host, `imedge hub accept`: the node closes its peer link to the PHP hub, turns the
   transition mode off, and drops the PHP hub's floor of its stream.
3. Remove the PHP hub's CA: on each edge host its certificate from the file `[mesh] ca` names,
   with the PHP hub's entry of `[mesh.peers]`, and restart the node; on the hub host,
   `/var/lib/imedge/.imedge/CA/ca_key.pem`. No command does this yet.
4. Remove what serves no rollback: the shadow hub's own RRD files, `shadow-<date and time>/`
   (SQLite), `imedge_shadow` (MySQL). Uninstall the PHP hub.

### Rollback of the hub

Before the acceptance, as root on the hub host:

```console
# imedge-hub-rollback
```

It refuses an override or a socket unit the switch did not write; otherwise it stops and disables
`imedge-hub.socket` and the hub, moves the override and the unit into
`/var/lib/imedge-hub/rolled-back-<date and time>`, gives `/run/imedge` and the PHP hub's metric
store back to `imedge`, and starts the PHP hub. Then `imedge hub follow <PHP hub UUID>` on each
edge host, and restore `hub.toml` from `hub.toml.shadow-<date and time>` for a new shadow
operation.

- MySQL mode: the PHP hub starts on the same database, which keeps every row the Rust hub wrote.
- SQLite mode: the PHP hub starts on its own database, which the import left unchanged. **Every
  write over REST since the switch is lost.**

`imedge hub follow <PHP hub UUID>` refuses where an entry above the PHP hub's stored position is
gone from the node's stream; the PHP hub would miss it. Follow the Rust hub then, or migrate the
node again.

## An all-in-one PHP node

A PHP hub that polls as well splits into the hub and an edge node on the same host
([ARC-roles-and-protocol-crates §8](../adr/ARC-roles-and-protocol-crates.md),
[README](../../README.md#switching-the-hub)):

1. Before the switch, with the PHP node running:
   `imedge-hub migrate-php --edge-program <the Rust edge program>` writes `hub.toml` (MySQL mode
   on `imedge_shadow`, a new UUID, the password in `/etc/imedge-hub/mysql.password`), `php.toml`,
   and, through `imedge import-php --beside-hub`, the edge's `node.toml`, which keeps the PHP
   node's UUID, leaves out the inventory feature and the Icinga metric store, and binds
   `/run/imedge-edge/node.sock`.
2. Copy the database into `imedge_shadow` and run the shadow operation; the edge part does not run
   yet.
3. Save each Redis of the PHP node, then `imedge-hub switch /etc/imedge-hub/php.toml`.
4. Replace the PHP packages by the Rust node's, move the configuration of step 1 aside, run
   `imedge migrate-php --beside-hub --hub-position <position> --output /etc/imedge/node.toml`,
   enroll the edge part, and `systemctl enable --now imedge`. No test runs this step yet.

An all-in-one node switches in MySQL mode alone, so its graphs of Icinga performance data stop at
the switch ([Constellation B](03-constellation-b.md#limits-of-the-mysql-mode)). The rollback stops
the edge part first, `imedge-rollback-php --start true`, then runs `imedge-hub-rollback`.

## What the tests cover

`crates/imedge-contract-tests/switch-edge.py` runs the edge node's shadow comparison, switch, and
rollback in the Dev Container against a PHP hub with MariaDB; `shadow-hub.py` the hub's shadow
operation in MySQL mode; `switch-hub.py` the hub's switch and rollback in MySQL and SQLite mode
with Icinga Web 2. They stand in for `dnf`, `systemctl`, and `systemd-tmpfiles` with commands of
their own: the packages, the units, tmpfiles at a reboot, and the all-in-one order are left to
the operator ([README, *What the Dev Container proves*](../../README.md#switching-the-hub)).
