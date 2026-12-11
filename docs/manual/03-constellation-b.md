# 3. Constellation B — Rust edge nodes and the Rust hub with Icinga Web 2

[Manual](README.md) · previous: [Constellation A](02-constellation-a.md) ·
next: [Constellation C](04-constellation-c.md)

Step 2 of the migration for an installation that keeps today's Icinga Web 2 module. Every edge
node runs Rust. The Rust hub runs in **MySQL mode** on the PHP hub's database, with the central
schema of the inventory feature unchanged
([DAT-mysql-mode-ends-with-rest](../adr/DAT-mysql-mode-ends-with-rest.md)), so the module
keeps reading and writing it. The hub serves the local socket `/run/imedge/node.sock` that the
module calls, and routes each call to the edge node it names
([API-mysql-hub-serves-local-socket](../adr/API-mysql-hub-serves-local-socket.md)).

The specification makes this the constellation of every installation with Icinga Web 2 until the
module moves to the hub's REST interface, a later plan
([specification, *Constraints*](../SPECIFICATION.md#constraints)). The MySQL mode ends then:
each hub in MySQL mode imports its database into SQLite once, and a later release drops the mode
([specification, *Constraints*](../SPECIFICATION.md#constraints)). The proposed
[DAT-mysql-mode-ends-with-rest](../adr/DAT-mysql-mode-ends-with-rest.md) records the decision.

```mermaid
flowchart LR
  subgraph edges[Edge hosts]
    e1[imedge<br/>follows and accepted the Rust hub]
  end
  subgraph hubhost[Hub host]
    hs[imedge-hub.service<br/>MySQL mode]
    so{{imedge-hub.socket<br/>/run/imedge/node.sock<br/>0660 imedge-hub:imedge-web}}
    ad{{/run/imedge-hub/admin.sock}}
    sd[(/var/lib/imedge-hub<br/>CA, tokens, reports)]
    eb[imedge — edge node beside the hub<br/>/run/imedge-edge/node.sock]
    db[(MySQL / MariaDB<br/>central schema v14 or v15)]
    web[web server user<br/>member of imedge-web]
  end
  e1 -- "hub link :5670" --> hs
  eb -- "hub link" --> hs
  hs --> db
  web -- "Icinga Web 2: SQL" --> db
  web -- "compat RPC" --> so --> hs
  hs --- sd
  ad --- hs
```

## How to get here

The MySQL mode runs on a database of the PHP hub's central schema at version 14 or 15 of the
inventory feature. It creates no schema and runs no migration: a hub on an empty database or on
another version refuses to start, naming the version. So the way into Constellation B starts from
a running PHP hub:

1. Constellation A on every edge host: every edge node runs Rust
   ([chapter 2](02-constellation-a.md), switch in place in
   [chapter 6](06-parallel-operation.md#switching-an-edge-node)).
2. The Rust hub in **shadow operation** beside the PHP hub, in MySQL mode on a copy of its
   database, each edge node enrolled at the Rust hub and still following the PHP hub, and the
   daily comparison clean ([chapter 6](06-parallel-operation.md#shadow-operation-of-the-hub)).
3. The **switch** of the hub in one maintenance window, then `imedge hub follow` on each edge
   host ([chapter 6](06-parallel-operation.md#switching-the-hub)).
4. The **acceptance**, after which no rollback remains
   ([chapter 6](06-parallel-operation.md#acceptance)).

This chapter describes the installation, the configuration that the switch leaves behind, and its
operation. A PHP node of the role all-in-one, a PHP hub that polls as well, splits into the hub
and an edge node beside it ([chapter 6](06-parallel-operation.md#an-all-in-one-php-node)).

## Prerequisites

- The hub host is the PHP hub's host, of the RHEL family: the switch stops the PHP hub through its
  unit `imedge`, reads its CA under `/var/lib/imedge/.imedge/CA`, checks its listeners, and takes
  over its metric store of Icinga performance data, all on the local host; the rollback starts it
  again there.
- The PHP hub's database on MySQL or MariaDB, reachable over its Unix socket or over TCP. Over TCP
  to a host beyond the loopback, the hub speaks TLS and verifies the server against `ca` or the
  system's trust store; to a loopback address or `localhost`, plain TCP.
- A database user for the Rust hub with the rights on the PHP hub's database that the PHP hub's
  user holds, and its password in a file of the hub's user, mode 0600 or 0400; or a user the
  server authenticates by the socket.
- Icinga Web 2 with the module `imedge` on the hub host, and the name of the web server's user,
  such as `apache`, `www-data`, or `wwwrun`.
- The release binaries `imedge`, `imedge-shadow-compare`, and `imedge-hub` built with the Cargo
  feature `mysql`. `scripts/check-build.sh` builds the latter into
  `target/mysql/<arch>-unknown-linux-musl/release/imedge-hub`; copy it beside the other release
  binaries, where `install.sh` takes it.

## Installation

As root on the hub host, in the copy of the repository:

```console
# packaging/install.sh --hub --web-user apache
```

Besides the edge node's files of [chapter 2](02-constellation-a.md#installation) (none on the PHP
hub's host, see below), `--hub` installs:

- the user and group `imedge-hub` with the home `/var/lib/imedge-hub`, mode 0700;
- `/etc/imedge-hub`, mode 0750, of root and the group `imedge-hub`, since the hub's configuration
  holds credentials the edge's user must not read;
- `/usr/bin/imedge-hub` and `/usr/sbin/imedge-hub-rollback`;
- `imedge-hub.service`, `imedge-hub-compare.service`, and `imedge-hub-compare.timer`;
- the tmpfiles entry of `/run/imedge-hub`, the directory of the admin socket.

`--web-user` creates the group `imedge-web` with the web server's user as its only member. It
refuses the user `imedge`, a user that does not exist, and a group `imedge-web` with another
member. Restart the web server afterwards, so that it takes up the group.

The script enables no unit and ships no `imedge-hub.socket`: while the PHP hub runs, it serves
`/run/imedge/node.sock` itself. The switch writes and enables the socket unit.

**Beside the PHP hub's package.** On the RHEL family, where the PHP node's package `imedge-node`
is installed, as on the PHP hub's host during the shadow operation and until the switch,
`install.sh --hub` installs the hub alone, beside the PHP hub, and says so:

- the user and group `imedge-hub`, `/etc/imedge-hub`, `/usr/bin/imedge-hub`,
  `/usr/sbin/imedge-hub-rollback`, the three units, the tmpfiles entry of `/run/imedge-hub`, and
  the group of `--web-user`;
- no file of the edge node, and none of the PHP node's files is touched: `/usr/bin/imedge` and
  the units stay the PHP package's.

Without `--hub`, `install.sh` still refuses such a host. Once the package is removed after the
switch, a run without `--hub` installs the edge node beside the hub.

## Configuration

`/etc/imedge-hub/hub.toml`, mode 0640 of root and the group `imedge-hub`. The switch writes the
production file from the shadow operation's file and keeps the old one as
`hub.toml.shadow-<date and time>`. The file in MySQL mode, after the switch:

```toml
[node]
uuid = "0a4e255a-3b49-4f9c-9458-1bda73ade4cf"   # the Rust hub's own UUID, not the PHP hub's
name = "hub-01"                                  # no other node of the table `datanode` may
                                                 # hold this name
role = "hub"                                     # the one role imedge-hub runs

# [hub]                                          # the paths of the hub; these are the defaults
# state_directory = "/var/lib/imedge-hub"
# admin_socket = "/run/imedge-hub/admin.sock"
# socket = "/srv/imedge/node.sock"               # only without imedge-hub.socket: a path the
                                                 # hub binds itself, never inside /run/imedge

[hub-link]
listen = "[::]:5670"                             # edge nodes link and enroll here; no default

[store]
backend = "mysql"                                # needs imedge-hub built with the feature mysql

[store.mysql]
socket = "/run/mysqld/mysqld.sock"               # either socket, or host (and port, 3306)
# host = "db.example.net"
# port = 3306
# ca = "/etc/imedge-hub/mysql-ca.pem"            # TLS beyond the loopback; system store if unset
database = "imedge"                              # the PHP hub's database
user = "imedge_hub"
password_file = "/etc/imedge-hub/mysql.password" # imedge-hub's, mode 0600 or 0400
compare_interval = 30                            # seconds, 1 to 86,400: how often the hub
                                                 # compares each node's assignment with the
                                                 # database, which Icinga Web 2 writes

# The PHP hub's metric store of Icinga performance data, which the switch gives to imedge-hub.
# The hub answers the module's calls on this store; it writes nothing into it in MySQL mode.
[icinga]
metric_store = "/var/lib/imedge/icinga-metrics"
store_uuid = "5b0f3c2e-9a71-4d6e-8f10-2c3d4e5f6a7b"
```

The hub refuses in MySQL mode: `[rest]`; `[icinga] spool_directory`, `[icinga.api]`, and
`[icinga.clickhouse]`; `[hub] socket` inside `/run/imedge`; a `[store.mysql]` that names both
`socket` and `host` or neither, or a `port` or `ca` its way to the server does not use. Each
refusal names the setting and the reason.

**The local socket.** The switch writes `/etc/systemd/system/imedge-hub.socket`:

```ini
[Socket]
ListenStream=/run/imedge/node.sock
FileDescriptorName=compat
SocketUser=imedge-hub
SocketGroup=imedge-web
SocketMode=0660
Service=imedge-hub.service
```

and the tmpfiles override `/etc/tmpfiles.d/imedge.conf`, `d /run/imedge 0755 root root -`, which
gives `/run/imedge` to root, so that the edge's user cannot replace the socket. Before it serves
the socket, the hub refuses to start where every user may open it, where the user `imedge` owns
it or is in its group, or where `imedge` may replace it in its directory.

**An edge node beside the hub** binds `/run/imedge-edge/node.sock`; the switch sets its
`[node] socket` in `/etc/imedge/node.toml`. Call it with
`imedge rpc --socket /run/imedge-edge/node.sock --command ...` or through its configuration.

**The edge nodes.** After the switch and the acceptance, an edge node's `[node]` names the Rust
hub as `followed-hub` and `accepted-hub`, and `[hub-link]` holds what `imedge enroll` wrote:

```toml
[node]
uuid = "8d3b1f60-2c4e-4b7a-a1d9-5e6f7a8b9c0d"
name = "edge-01"
role = "edge"
followed-hub = "0a4e255a-3b49-4f9c-9458-1bda73ade4cf"   # written by imedge hub follow
accepted-hub = "0a4e255a-3b49-4f9c-9458-1bda73ade4cf"   # written by imedge hub accept

[hub-link]
address = "hub.example.net:5670"
uuid = "0a4e255a-3b49-4f9c-9458-1bda73ade4cf"           # the node refuses a hub of another UUID
# ca = "/var/lib/imedge/pki/hub-ca.pem"                 # defaults of the hub link's files
# certificate = "/var/lib/imedge/pki/hub-node.pem"
# key = "/var/lib/imedge/pki/hub-node.key"
```

`[mesh]` may stay in the file; after the acceptance the node opens no peer link and says so in
its log.

## Enrollment and certificates

The hub runs a CA of its own, an ECDSA P-256 CA whose key lies in `keys/ca.key` of its state
directory ([SEC-hub-ca-one-online-key](../adr/SEC-hub-ca-one-online-key.md)). It creates the CA at
its first start and logs its fingerprint; `imedge-hub ca fingerprint` prints it. An edge node
enrolls with a one-time token
([SEC-tokens-name-node-until-switch](../adr/SEC-tokens-name-node-until-switch.md)), the same
way in Constellations B and C: see
[Constellation C, *Enrollment*](04-constellation-c.md#enrollment).
The hub in MySQL mode issues each token with `--node <UUID>` of the node until its switch: in
shadow operation on a copy of the database, the PHP hub may hold nodes the copy lacks, so the hub
refuses a token without `--node`, naming the rule
([SEC-tokens-name-node-until-switch §3](../adr/SEC-tokens-name-node-until-switch.md)). The switch
writes the mark of the switch, `[hub] switched = true`, into `hub.toml`
([chapter 6](06-parallel-operation.md#switching-the-hub)); from then on the hub knows every node
and issues a token without `--node` too. A known node still enrolls only with a token that names
it.

The PHP hub's certificates carry neither UUID nor roles. The switch copies the PHP hub's CA
certificate and the certificates it signed, never its key, into `php-ca/` of the state
directory. `imedge-hub certificates` lists each certificate still without UUID and roles; while
it lists one, the edge nodes keep their transition mode on.

## Start and check

The switch starts the hub (`systemctl enable --now imedge-hub`) and the socket unit. Afterwards:

```console
# systemctl status imedge-hub imedge-hub.socket
# journalctl -u imedge-hub -f
# imedge-hub stream <node UUID>      # the hub's position in the node's stream, and any error
# imedge-hub certificates            # nodes and their certificates; PHP ones still to reissue
```

On each edge host, `imedge rpc --command node.getHubSettings` shows the Rust hub as followed. In
Icinga Web 2 the nodes appear under *IMEdge*, a target stored through its form reaches its node
within `compare_interval`, and the graphs of the edge nodes' RRD files render.

The `imedge-hub` commands that reach the running hub use its admin socket, mode 0600 of
`imedge-hub`: run them as root or as `imedge-hub`.

## Limits of the MySQL mode

| What | State | Why |
| --- | --- | --- |
| REST interface | Not served; `[rest]` is refused | Icinga Web 2 writes the database without telling the hub, and the module's own JSON API serves scripts there ([API-versioned-rest-management §26](../adr/API-versioned-rest-management.md)) |
| Icinga ingest (perfdata spool, API event stream) | Not supported; refused | Nothing writes the PHP hub's Icinga RRD files after the switch, so their graphs in Icinga Web 2 stop at the switch, and the spool of Icinga 2's perfdata writer grows ([specification, *Constraints*](../SPECIFICATION.md#constraints)) |
| Trap forwarding to Icinga 2 | Not supported; `[icinga.api]` is refused | Same constraint. The edge nodes keep their traps within their bounds |
| ClickHouse export | Not supported; refused | It exports what the Icinga ingest takes |
| `imedge-hub backup` | Refused: "the hub in MySQL mode writes no backup" | The inventory lies in the PHP hub's database; back it up with the server's tools |
| Credentials at rest | In plain text in the database | Icinga Web 2 writes them so; Q-4 excepts this mode |
| Throughput figures | Never measured in MySQL mode | Only SQLite mode has figures of record ([backlog](../backlog/hub-mysql-mode-throughput-never-measured.md)) |
| Shared instance lock | The hub refuses to start while another hub's record in the table of instances is fresh, and stops itself if it loses the lock | Two hubs on one database would corrupt each other's positions |

**Icinga performance data.** Where the graphs of Icinga performance data matter, switch in SQLite
mode instead, which writes them ([Constellation C](04-constellation-c.md)); this loses Icinga
Web 2, which needs the MySQL database. Otherwise either keep the spool, which the PHP hub reads
after a rollback, and watch the file system's free space, or, once no rollback is wanted, stop
Icinga 2's perfdata writer (`icinga2 feature disable perfdata` and a reload of Icinga 2) and
remove the spool's files.

## Day-2 tasks

**Renewal.** An edge node renews its certificate of the hub's CA over its hub link once two
thirds of its validity have passed, keeping its UUID and roles
([API-node-renews-over-hub-link](../adr/API-node-renews-over-hub-link.md)); the hub renews its own
node certificate the same way. Details and failure cases:
[Constellation C, *Renewal*](04-constellation-c.md#renewal).

**Backup.** Two parts, both regularly:

- The database, with the server's tools, such as
  `mariadb-dump --single-transaction imedge > imedge.sql`.
- The hub's state directory `/var/lib/imedge-hub`, stopped or not: `keys/` (the CA's
  `ca.key` and `ca.pem`, the hub's `node.key` and `node.pem`), `ca.fingerprint`, `issued/`,
  `api-tokens` (the enrollment tokens), and `php-ca/` until the acceptance. Keep the CA key apart
  from the database dumps, readable by root alone.

**Restore.** Stop the hub (`systemctl stop imedge-hub.socket imedge-hub`), restore the database,
and put back the state directory's files owned by `imedge-hub`: `keys/` of mode 0700 with its
files of mode 0600, `issued/` of mode 0700 with its files of mode 0600, and `ca.fingerprint` of
mode 0600. The hub refuses to start where the CA's files do not match the recorded fingerprint.
A hub restored from a copy older than a node's last renewal refuses that node for good; it must
enroll again. A restored token file makes each enrollment token used since the copy unused
again: revoke those with `imedge-hub enrollment revoke <id>`. After a restore of
the database to an older state, each node's position in it lies below what the node acknowledged;
this repository has no runbook or test of that case.

**Upgrade.** Build the new binaries, the hub with the feature `mysql`, and run
`packaging/install.sh --hub --web-user <user>` again. It replaces the programs and the units under
`/usr/lib` and keeps `/etc/imedge-hub`, the state directory, and the socket unit and override the
switch wrote under `/etc`. Then `systemctl restart imedge-hub`; edge nodes link again by
themselves. While the PHP node's package is installed, before the acceptance and its removal, the
script refuses, as under [Installation](#installation).

**Rollback** before the acceptance: `imedge-hub-rollback`, then `imedge hub follow <PHP hub UUID>`
on each edge host ([chapter 6](06-parallel-operation.md#rollback-of-the-hub)). In MySQL mode the
PHP hub starts on the same database and keeps every row the Rust hub wrote.

## Ending the MySQL mode

The MySQL mode ends once the Icinga Web 2 module uses the REST interface: the hub imports its
database into SQLite once, and runs in SQLite mode from then on
([DAT-mysql-mode-ends-with-rest §10](../adr/DAT-mysql-mode-ends-with-rest.md)). As root on the
hub host:

1. Stop the hub and its socket unit: `systemctl stop imedge-hub.socket imedge-hub`.
2. Keep the configuration in MySQL mode as `/etc/imedge-hub/hub-mysql.toml`, and write
   `/etc/imedge-hub/hub.toml` in SQLite mode, as [Constellation C](04-constellation-c.md) shows,
   without `[hub] switched`.
3. Import, naming the configuration in MySQL mode as the source:

   ```console
   # imedge-hub import /etc/imedge-hub/hub-mysql.toml --ends-mysql-mode \
       --config /etc/imedge-hub/hub.toml
   ```

   The import writes the mark of the switch, `[hub] switched = true`, into `hub.toml`
   ([SEC-tokens-name-node-until-switch §10](../adr/SEC-tokens-name-node-until-switch.md)), so
   that the hub in SQLite mode issues an enrollment token without `--node`. It leaves
   `hub-mysql.toml` unchanged, for a rollback to the MySQL mode. It refuses a source without
   `[store] backend = "mysql"`, and one without the mark of the switch, which the switch in MySQL
   mode wrote: in shadow operation the PHP hub still holds nodes the hub does not know. It
   refuses `--php-store` and `--no-php-store` beside `--ends-mysql-mode`, and an import without
   any of the three. None of these refusals writes anything.
4. Start the hub: `systemctl start imedge-hub`.

This repository has no runbook yet for the socket unit, the tmpfiles override, and the edge node
beside the hub after the end of the MySQL mode.

## Troubleshooting

| Symptom | Cause and remedy |
| --- | --- |
| The hub refuses to start, naming a record in the table of instances | Another hub, the PHP hub or a Rust hub, holds a fresh record. A copied database holds the PHP hub's record, which turns stale after a minute: wait one minute after a copy |
| The hub refuses the schema version | The database holds no central schema, or one at a version other than 14 or 15. The MySQL mode runs no migration |
| The hub refuses `[rest]` or an `[icinga]` receiver | The MySQL mode serves none ([limits](#limits-of-the-mysql-mode)) |
| The hub refuses `backend = "mysql"`, naming the feature | `/usr/bin/imedge-hub` is a build without the Cargo feature `mysql` |
| The hub refuses the password file | It must belong to `imedge-hub` with mode 0600 or 0400 |
| The hub refuses the local socket | Its mode lets every user open it, `imedge` owns it or is in its group, or its directory lets `imedge` replace it. Check `imedge-hub.socket` and `/etc/tmpfiles.d/imedge.conf` as the switch wrote them, and `systemd-tmpfiles --create /etc/tmpfiles.d/imedge.conf` |
| Icinga Web 2 cannot reach `/run/imedge/node.sock` | The web server's user is not in `imedge-web`, or the web server was not restarted since `install.sh --web-user` |
| A target saved in Icinga Web 2 reaches its node late | The hub compares assignments every `compare_interval` seconds |
| The hub refuses an edge node's link as unknown | Its row was deleted from `datanode` while it was linked, so the hub closed its link at its next comparison. The node links again once its row is back, or after a restart of the hub, which registers it as new |
| `imedge-hub stream <node>` shows an error | The hub stopped writing that node's stream; fix the cause the error names, then `imedge-hub stream <node> --clear`, and the hub reads on within 12 seconds |
| The hub stopped by itself, naming the lock | It lost the single instance lock to another hub on the database. Find the other hub before starting again |
| An edge node logs that it must enroll again | Its certificate expired while unlinked, or the hub refuses it for good: issue a token with `--node`, run `imedge enroll`, restart the node |
