# 5. IMEdge in PHP

[Manual](README.md) · previous: [Constellation C](04-constellation-c.md) ·
next: [Parallel operation](06-parallel-operation.md)

This chapter describes the PHP node and the PHP hub as far as this repository knows them: from
the upstream repositories of [im-edge](https://github.com/im-edge) at the commits that
[`docs/reference/README.md`](../reference/README.md#analysed-state-of-the-php-project) names, as
the analysis of this project read them, and from what the test bench of this repository sets up.

**What is authoritative.** The upstream project is the reference for installing and operating
IMEdge in PHP: its packages, its command line, and its documentation. This repository holds no PHP
code and no PHP documentation. Every statement below rests on one of:

- *upstream, as analysed* — the analysed commits, restated in
  [`schema/php-hub/`](../../schema/php-hub/central-schema.md) and the German analysis
  [`docs/reference/de/analyse.md`](../reference/de/analyse.md);
- *as the bench does it* — `bench/baseline.py`, `crates/imedge-contract-tests/php-node.py`, and
  `php-mesh.py`, which run the PHP node from clones of those commits in the Dev Container, not from
  packages;
- *inferred* — what the Rust programs read of a PHP node (`imedge import-php`, `imedge migrate-php`,
  `imedge-hub switch`) and so expect to find. Such a statement says so.

A later upstream release may differ. The analysed commits are of `main` of 2026-11-18; the
reference's table links what changed since.

## The parts

| Part | Repository | What it does |
| --- | --- | --- |
| Node | [node](https://github.com/im-edge/node) `65f829b` | The program `imedge`: event loop, CLI, PKI and CA, peer links, routing in the mesh, the control socket, worker processes, the feature system, a Redis instance of its own |
| snmp feature | [snmp-feature](https://github.com/im-edge/snmp-feature) `e264775` | SNMP polling with about 30 scenario classes and a slot scheduler, discovery |
| metrics feature | [metrics-feature](https://github.com/im-edge/metrics-feature) `46e7280` | Metric stores: RRD files through rrdcached and rrdtool, the receiver of Icinga 2's perfdata spool |
| inventory feature | [inventory-feature](https://github.com/im-edge/inventory-feature) `5701d2b` | The hub's duty: reads the edge nodes' change streams and writes the central MySQL database, hands each node its credentials and targets |
| tcp feature | [tcp-feature](https://github.com/im-edge/tcp-feature) `c069774` | TCP checks |
| Icinga Web 2 module | [icingaweb2-module-imedge](https://github.com/im-edge/icingaweb2-module-imedge) `30a3efb` | The user interface, on the PHP hub's database and the local socket |

A PHP node is an edge node, a hub, or both, by the features it enables: a node with the inventory
feature is the hub, called the role all-in-one where it polls as well (upstream, as analysed).

## Installation

Upstream ships the node as an RPM, `imedge-node`, and each feature as a package of its own whose
name starts with `imedge-`; they need PHP 8.1 or later, which the analysis names from REMI
(upstream, as analysed). Packages exist for RHEL, Alma Linux, and Rocky Linux alone, which is why
the switch from a PHP node and the rollback to it run there alone. The README's runbook records a
node's packages with `rpm -qa --qf '%{NAME}\n' 'imedge-*'`, and `dnf remove imedge-node` removes
the features with the node (inferred from the runbook,
[README](../../README.md#switching-an-edge-node-from-php-to-rust)).

The package creates the user `imedge` with the home `/var/lib/imedge`, the service `imedge`
(`/usr/lib/systemd/system/imedge.service`), the tmpfiles entry of `/run/imedge`, and the program
`/usr/bin/imedge`. The Rust edge node's installation takes the same names and paths, so that the
link of `systemctl enable` stays valid for either, and so that a rollback's package replaces the
Rust node's files in place (`packaging/imedge.service`, "Mirrors im-edge/node@65f829b").

The bench of this repository does not install packages: it clones the four repositories at the
commits of `bench/php-node.json`, with their Composer dependencies, and runs `imedge daemon` with
`HOME` and `IMEDGE_SOCKET` of its own.

## The node's configuration

A PHP node keeps its configuration in the home directory of its user (upstream, as analysed; read
by `imedge import-php`, `crates/imedge-node/src/import_php.rs`):

| File | Content |
| --- | --- |
| `.imedge/node.json` | `config-type` `IMEdge/Node`, `config-version` `v1`, the node's `uuid` and `name`, and the maps `connections` and `listeners`, keyed by address, each with an empty value |
| `.imedge/features-enabled/<name>` | A symbolic link for each enabled feature, to the feature's directory |
| `.imedge/feature/<name>.json` | The settings of each feature |
| `<store>/.icinga-metrics/metric-store.json` | Each metric store: `config-type` `Metrics/Store`, `config-version` `v1`, `uuid`, `name`, `datanode` (the node's UUID), and `receivers` |
| `/etc/default/imedge`, `/etc/sysconfig/imedge` | Environment files of the unit; `IMEDGE_SOCKET` names the local socket |

The settings the bench and the Rust programs use:

| Feature | Setting | Meaning |
| --- | --- | --- |
| snmp | `metricStore` | The directory of the metric store the measurements go to |
| metrics | `registered-metric-stores` | The list of the directories of the node's metric stores |
| inventory | `dsn`, `username`, `password` | The PHP hub's database, such as `mysql:unix_socket=/run/mysqld/mysqld.sock;dbname=imedge`; its presence makes the node a hub |

A metric store's receiver of Icinga 2's performance data is an entry of `receivers`, with a UUID
as key, a `name`, `enabled`, the `implementation` `PerfDataSpoolReceiver`, and `settings` with
`spool-directory` ([`schema/php-hub/metrics-feature.md`](../../schema/php-hub/metrics-feature.md)).

Further state lies below the home: the node's Redis, `/var/lib/imedge/redis/redis.sock`, which
holds its change stream `db-stream-<node UUID>`; each metric store's Redis,
`<store>/redis/redis.sock`, and its RRD files under `<store>/rrdcached/data`; and on the hub the
CA under `/var/lib/imedge/.imedge/CA`, with `ca_cert.pem`, `ca_key.pem`, and `signed/` (inferred
from the migration and the switch of this repository).

## Commands

The node's CLI offers `daemon`, `connect`, `listen`, `disconnect`, `csr`, `sign`, `trust`,
`certificate`, `rpc`, and `metrics` (upstream, as analysed; their options are not restated here).
`imedge rpc --command <method>` calls a method on the local socket, such as `node.getUuid` or
`node.getConnections`; the Rust edge node's `rpc` prints results the same way.

The bench drives the node over its control socket with these methods (as the bench does it):

| Method | Use |
| --- | --- |
| `node.getUuid`, `node.getName` | The node's identity |
| `node.listen`, `node.stopListening`, `node.connect` | Peer link listeners and connections; the bench passes the address and `false` |
| `node.getCsr`, `node.setSignedCertificate`, `node.addTrustedCa` | The node's certificate |
| `ca.getCaCertificate`, `ca.sign` | The hub's CA |
| `metrics.createStore` | A metric store, as `[name, directory]` |
| `snmp.setCredentials` | Credentials of a node without a hub |

A feature is enabled by its link under `.imedge/features-enabled/`; the PHP class `NodeApi` also
offers `enableFeature` (upstream, as analysed).

## The mesh

Nodes form a mesh of peer links: TCP with TLS, netstring framing, JSON-RPC 2.0, described in
[`schema/php-hub/mesh-protocol.md`](../../schema/php-hub/mesh-protocol.md). A listener's address is
the operator's choice, port 5661 in the PHP node's examples. The edge node connects to the hub's
listener; the hub keeps no connection of its own to an edge node.

### Certificates and the CA

Every node holds a key and a certificate whose common name is its UUID. The hub holds the CA: it
signs each node's request, and each node trusts the CA's certificate. A node creates its key with
a self-signed certificate the first time it listens or connects; a listener whose own certificate
is still self-signed checks no peer, so the link fails until the certificate is signed. The bench
therefore has each node listen once, stop, fetch its request (`node.getCsr`), have the hub sign it
(`ca.sign`), store it (`node.setSignedCertificate`), and trust the CA (`node.addTrustedCa`).

The analysis found that the PHP node verifies the chain but neither the node identity nor any
role: every valid certificate of the CA is accepted for every node, and every incoming connection
may call the administrative methods
([analysis, section 5](../reference/de/analyse.md#5-mtls-und-berechtigungen)).
The Rust programs check the UUID and the roles of a certificate
([SEC-mtls-node-identity-roles](../adr/SEC-mtls-node-identity-roles.md)), and accept a PHP
certificate, which carries neither, only in their transition mode and only as a peer.

### Routing

After the handshake each side sends `node.getDirectlyConnectedNodes` and learns the other's
directly connected nodes, so that a call names a `target` node further away. Icinga Web 2 uses
`target` on the hub's local socket to reach an edge node behind it.

## The PHP hub's database

The inventory feature keeps the central inventory in MySQL or MariaDB, in the schema described in
[`schema/php-hub/central-schema.md`](../../schema/php-hub/central-schema.md):

- The hub applies the schema's migrations itself, at its start and every 15 seconds; on an empty
  database it runs the full schema. Migration 14 adds tenants, migration 15
  `snmp_credential.tenant_uuid`. A database of the analysed commit records version 14 or 15.
- `datanode` holds each node, with `db_stream_position`, how far the hub wrote its change stream,
  and `db_stream_error`. The hub reads each node's stream every 2 seconds.
- `daemon_info` is the table of instances: each hub process refreshes its row every 3 seconds.
  The PHP hub does not refuse a second instance; the Rust hub does.
- Icinga Web 2 writes targets, credentials, and the rest of the configuration into the same
  database, without telling the hub; the hub ships them to the nodes.

The Rust hub's MySQL mode runs on this database at version 14 or 15 and never migrates it.

## The Icinga Web 2 module

The module reads and writes the PHP hub's database through an Icinga Web 2 resource, and calls its
local node at the fixed path `/run/imedge/node.sock`
(`library/Imedge/Config/Defaults.php` of the module, upstream, as analysed). The bench installs
the module's release 0.20.0-rc8 from its RPM with the module `incubator`, and configures (as the
bench does it, `bench/icingaweb2.sh`):

```ini
; resources.ini of Icinga Web 2's configuration directory
[imedge_db]
type = "db"
db = "mysql"
host = "localhost"
dbname = "imedge"
username = "icingaweb"
password = "…"
charset = "utf8mb4"

; modules/imedge/config.ini there
[db]
resource = "imedge_db"
```

The module also offers a JSON API with a bearer token and Grafana endpoints of its own (upstream,
as analysed); the Rust hub's REST interface covers them in SQLite mode
([API-versioned-rest-management](../adr/API-versioned-rest-management.md)). Where the module runs
beside a Rust edge node, the web server's user must reach that node's socket, mode 0660 of
`imedge`; beside the Rust hub in MySQL mode, the group `imedge-web`
([Constellation B](03-constellation-b.md#configuration)).

## Known defects

What the analysis and the bench found in the analysed commits, and what an operator meets in
mixed operation:

- **Migration 15 and credentials.** The snmp feature of the analysed commit refuses the column
  `snmp_credential.tenant_uuid` of migration 15, so the PHP hub ships no credential once its
  database has it, to PHP and Rust nodes alike. The bench drops the column to run at all.
- **Version 14 with the column of migration 15.** A database created from the full schema records
  version 14 but holds the column; the hub then retries migration 15 every 15 seconds and logs
  the failure.
- **No single instance lock**: two PHP hubs on one database are not refused.
- **The listener blocks.** The hub's listener waits for each new peer's handshake and first
  answer without a timeout, so a stalled peer blocks it.
- **The perfdata spool reads without bound**, and the event stream of the Icinga API is never
  started: the spool is the PHP hub's only source of performance data.
- **mTLS without identity or roles**, as above.
