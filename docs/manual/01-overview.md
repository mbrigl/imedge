# 1. Overview

[Manual](README.md) · previous: [Quick start](quick-start.md) ·
next: [Constellation A](02-constellation-a.md)

IMEdge collects measurements, inventory, status, and discovery results from network devices at
the edge of a network and feeds them to a central hub. This repository rebuilds the PHP programs
of [im-edge](https://github.com/im-edge) in Rust. The Rust programs run beside the PHP programs
during the migration, so most installations pass through more than one of the constellations
below.

## The parts

| Part | Program or package | Runs as | Role |
| --- | --- | --- | --- |
| Rust edge node | `/usr/bin/imedge`, service `imedge` | user `imedge` | Polls SNMP, TCP, and ICMP targets, keeps their measurements in RRD files and their inventory records in a state store, receives SNMP traps, sends inventory changes to its hub |
| Rust hub | `/usr/bin/imedge-hub`, service `imedge-hub` | user `imedge-hub` | Keeps the central inventory, targets, credentials, and tenants; hands each edge node its assignment; runs the CA of the hub link; serves REST (SQLite mode) or the local socket of Icinga Web 2 (MySQL mode) |
| PHP node | package `imedge-node` with feature packages, service `imedge` | user `imedge` | The upstream node; the same program is an edge node, a hub, or both, by the features it enables ([chapter 5](05-php.md)) |
| PHP hub | a PHP node with the inventory feature | user `imedge` | Writes the edge nodes' change streams into a MySQL or MariaDB database in the central schema, which Icinga Web 2 reads and writes |
| Icinga Web 2 module `imedge` | upstream [icingaweb2-module-imedge](https://github.com/im-edge/icingaweb2-module-imedge) | the web server's user | The user interface: reads and writes the central MySQL database, and calls its local node over `/run/imedge/node.sock` |
| Icinga 2 | upstream | user of the Icinga 2 package | Optional for the Rust hub in SQLite mode: its performance data and its API take measurements and traps from the hub |
| Grafana | upstream | its own | Optional client of the Rust hub's REST interface (Constellation C) |
| ClickHouse | upstream | its own | Optional sink of the Rust hub's Icinga measurements (Constellation C) |

The Rust programs are statically linked; one binary of each runs on every supported
distribution. The edge node runs on RHEL, Alma Linux, and Rocky Linux 8 and 9, Debian 12, Ubuntu
22.04 and 24.04, and SUSE Linux Enterprise and openSUSE Leap 15, on x86_64 and aarch64. What rests
on the PHP node — the switch from it, the rollback to it, and the comparison of an edge node —
runs on RHEL, Alma Linux, and Rocky Linux 8 and 9 alone, where the PHP packages exist
([specification, *Constraints*](../SPECIFICATION.md#constraints)).

Two links connect nodes, and they are not the same:

- A **peer link** is the mTLS connection of the PHP mesh: JSON-RPC over netstrings, between PHP
  nodes, and between a Rust edge node and a PHP hub. The edge node connects to the hub's
  listener.
- A **hub link** is the mTLS connection a Rust edge node opens to the Rust hub, with a protocol of
  its own ([API-hub-link-drops-deleted-nodes](../adr/API-hub-link-drops-deleted-nodes.md)). The edge
  node opens it; the hub calls the edge node back over the same connection, so the edge host needs
  no listener of its own.

The hub keeps its central inventory in one of two modes
([DAT-mysql-mode-ends-with-rest](../adr/DAT-mysql-mode-ends-with-rest.md)):

- **SQLite mode**, the default: its own database `inventory.db` in its state directory, with a
  schema of its own, REST under `/api/v1`, the Icinga ingest, trap forwarding, and backups.
- **MySQL mode**, built in by the Cargo feature `mysql`: the PHP hub's MySQL or MariaDB database,
  unchanged, so that today's Icinga Web 2 module keeps working. No REST, no Icinga ingest, no trap
  forwarding, and no backup command
  ([Constellation B](03-constellation-b.md#limits-of-the-mysql-mode)).

## The constellations

### A — the Rust edge node in a PHP mesh

Step 1 of the migration. A Rust edge node joins the PHP mesh in place of, or beside, a PHP edge
node. The PHP hub, its database, and Icinga Web 2 stay as they are.

```mermaid
flowchart LR
  dev[(Devices)]
  subgraph edge1[Edge host 1]
    rn[imedge — Rust edge node]
    rs[(metric store<br/>RRD files)]
  end
  subgraph edge2[Edge host 2]
    pn[PHP edge node]
  end
  subgraph hubhost[Hub host]
    ph[PHP hub<br/>node + inventory feature]
    db[(MySQL / MariaDB<br/>PHP hub's database)]
    iw[Icinga Web 2<br/>module imedge]
  end
  rn -- "peer link, mTLS<br/>TCP e.g. 5661" --> ph
  pn -- "peer link" --> ph
  rn -- "SNMP 161/udp, ICMP, TCP" --> dev
  dev -. "traps 162/udp" .-> rn
  rn --- rs
  ph --- db
  iw -- "SQL" --> db
  iw -- "/run/imedge/node.sock" --> ph
```

### B — Rust edge nodes and the Rust hub with Icinga Web 2

Step 2 with Icinga Web 2. Every edge node runs Rust. The Rust hub runs in MySQL mode on the PHP
hub's database and serves `/run/imedge/node.sock`, through which Icinga Web 2 reaches the nodes.

```mermaid
flowchart LR
  dev[(Devices)]
  subgraph edges[Edge hosts]
    rn1[imedge — edge node]
    rn2[imedge — edge node]
  end
  subgraph hubhost[Hub host]
    hub[imedge-hub<br/>MySQL mode]
    sock{{/run/imedge/node.sock<br/>imedge-hub.socket}}
    adm{{/run/imedge-hub/admin.sock}}
    db[(MySQL / MariaDB<br/>PHP hub's database)]
    iw[Icinga Web 2<br/>module imedge]
  end
  rn1 -- "hub link, mTLS<br/>TCP e.g. 5670" --> hub
  rn2 -- "hub link" --> hub
  rn1 & rn2 -- "SNMP, ICMP, TCP" --> dev
  hub -- "SQL" --> db
  iw -- "SQL" --> db
  iw -- "compat RPC" --> sock --> hub
  adm --- hub
```

### C — Rust edge nodes and the Rust hub without Icinga Web 2

Step 2 without Icinga Web 2, and every new installation. The Rust hub runs in SQLite mode, serves
REST over TLS to Grafana and scripts, and optionally takes Icinga 2's performance data and
exports it to ClickHouse.

```mermaid
flowchart LR
  dev[(Devices)]
  subgraph edges[Edge hosts]
    rn1[imedge — edge node]
    rn2[imedge — edge node]
  end
  subgraph hubhost[Hub host]
    hub[imedge-hub<br/>SQLite mode]
    db[(inventory.db)]
    ms[(own metric store<br/>Icinga performance data)]
    adm{{/run/imedge-hub/admin.sock}}
  end
  graf[Grafana / scripts]
  ic[Icinga 2]
  ch[(ClickHouse)]
  rn1 -- "hub link, mTLS<br/>TCP e.g. 5670" --> hub
  rn2 -- "hub link" --> hub
  rn1 & rn2 -- "SNMP, ICMP, TCP" --> dev
  graf -- "HTTPS + bearer token<br/>TCP e.g. 8443" --> hub
  hub --- db
  hub --- ms
  adm --- hub
  ic -. "perfdata spool or<br/>API event stream" .-> hub
  hub -. "traps, API 5665" .-> ic
  hub -. "HTTPS insert" .-> ch
```

Measurements of the edge nodes stay on the edge nodes. A REST read of measurements is answered by
the edge node that holds the RRD file, called through the hub link
([DAT-metrics-local-sensor-value-travels](../adr/DAT-metrics-local-sensor-value-travels.md)).

## Ports and sockets

The programs have no default port for a listener: the operator names each one. The numbers below
are those of the examples in this manual and in the PHP node's examples.

| Who | Listens on | Protocol | Who connects | Constellation |
| --- | --- | --- | --- | --- |
| Rust edge node | `/run/imedge/node.sock`, mode 0660, `imedge:imedge` | compat RPC, JSON-RPC over netstrings | `imedge rpc`, Icinga Web 2 on the same host | A, B, C |
| Rust edge node | UDP 162 through `imedge-traps.socket` (optional) | SNMP traps and informs | devices | A, B, C |
| Rust edge node | `[node] listeners`, such as TCP 5661 (optional) | peer link | PHP nodes | A |
| PHP hub | its listener, such as TCP 5661 | peer link | edge nodes | A |
| Rust hub | `[hub-link] listen`, such as TCP 5670 | hub link and enrollment, mTLS | edge nodes | B, C |
| Rust hub | `[rest] listen`, such as TCP 8443 | HTTPS, `/api/v1` | Grafana, scripts | C |
| Rust hub | `/run/imedge-hub/admin.sock`, mode 0600 | admin socket | `imedge-hub` commands, as root or `imedge-hub` | B, C |
| Rust hub | `/run/imedge/node.sock` through `imedge-hub.socket`, mode 0660, `imedge-hub:imedge-web` | compat RPC | Icinga Web 2 | B |
| Rust edge node beside the hub | `/run/imedge-edge/node.sock` | compat RPC | `imedge rpc` | B |

Outbound connections: an edge node to its devices (SNMP UDP 161 as a rule, ICMP, TCP checks) and
to its hub; the hub in MySQL mode to the database (socket, or TCP 3306 by default); the hub in
SQLite mode to the Icinga API (HTTPS, such as 5665) and to ClickHouse (HTTPS) where configured.

## Users and groups

| User or group | Created by | Purpose |
| --- | --- | --- |
| `imedge` (user and group) | `packaging/install.sh`, or the PHP node's package | Runs the edge node, PHP or Rust; owns `/var/lib/imedge` and `/run/imedge` |
| `imedge-hub` (user and group) | `packaging/install.sh --hub` | Runs the Rust hub; owns `/var/lib/imedge-hub`, mode 0700; group of `/etc/imedge-hub` |
| `imedge-web` (group) | `packaging/install.sh --web-user <user>` | MySQL mode: the only group that may open the hub's `/run/imedge/node.sock`; its one member is the web server's user. The user `imedge` must never be a member |

## Files

| Path | Owner, mode | Content |
| --- | --- | --- |
| `/usr/bin/imedge` | root, 0755 | The edge node |
| `/usr/bin/imedge-hub` | root, 0755 | The hub, from the archive `imedge-hub` (SQLite mode) or `imedge-hub-mysql` (both modes) |
| `/usr/bin/imedge-shadow-compare`, `/usr/sbin/imedge-rollback-php` | root, 0755 | Comparison and rollback of an edge node; RHEL family only |
| `/usr/sbin/imedge-hub-rollback` | root, 0755 | Rollback of the hub's switch |
| `/usr/lib/systemd/system/imedge.service`, `imedge-traps.socket` | root, 0644 | Units of the edge node |
| `/usr/lib/systemd/system/imedge-hub.service`, `imedge-hub-compare.service`, `imedge-hub-compare.timer` | root, 0644 | Units of the hub |
| `/usr/lib/tmpfiles.d/imedge.conf`, `imedge-edge.conf`, `imedge-hub.conf` | root, 0644 | `/run/imedge`, `/run/imedge-edge`, `/run/imedge-hub` |
| `/etc/imedge/node.toml` | root or `imedge`, group `imedge`, 0640 | Configuration of the edge node |
| `/var/lib/imedge/state.redb` | `imedge` | State store: inventory records, change stream, traps |
| `/var/lib/imedge/pki/` | `imedge`, 0750 | Keys and certificates of the peer links and the hub link |
| `<metric store>/rrdcached/{data,journal}` | `imedge` | RRD files and rrdcached's journal of a metric store |
| `/etc/imedge-hub/hub.toml` | root, group `imedge-hub`, 0640 | Configuration of the hub |
| `/var/lib/imedge-hub/` | `imedge-hub`, 0700 | State of the hub: CA, database, tokens, reports |

[Chapter 7](07-reference.md#files-and-permissions) lists every file with its details.

## Releases and versions

The edge node and the hub are released apart, each with a version of its own
([OPS-node-and-hub-released-apart](../adr/OPS-node-and-hub-released-apart.md)). A release of the
edge node is the tag `node-v<version>`, a release of the hub `hub-v<version>`. Each release on
GitHub carries static archives for x86_64 and aarch64, a `.sha256` file beside each, and
`SHA256SUMS`:

| Archive | Programs | Install on | Constellation |
| --- | --- | --- | --- |
| `imedge-node-<version>-<arch>.tar.gz` | `imedge`, `imedge-shadow-compare` | each edge host, and a hub host that also polls | A, B, C |
| `imedge-hub-<version>-<arch>.tar.gz` | `imedge-hub` without the MySQL mode | the hub host | C |
| `imedge-hub-mysql-<version>-<arch>.tar.gz` | `imedge-hub` with the MySQL mode and the SQLite mode | the hub host | B; C where the hub imports a PHP hub's database or runs `imedge-hub compare` |

`<arch>` is `x86_64` or `aarch64`, as `uname -m` prints it. Each archive holds one directory:
`bin/` with the programs, `packaging/` with `install.sh` and the units, `LICENSE`,
`THIRD-PARTY-NOTICES.md`, `licenses/` with the licence texts of every crate the programs link,
the notices of the Rust standard library, and the licences of musl and libunwind, and `VERSION`.
Download, check, and unpack:

```console
$ sha256sum -c imedge-node-1.0.0-x86_64.tar.gz.sha256
imedge-node-1.0.0-x86_64.tar.gz: OK
$ tar -xzf imedge-node-1.0.0-x86_64.tar.gz
$ cat imedge-node-1.0.0-x86_64/VERSION
product imedge-node 1.0.0
target x86_64-unknown-linux-musl
commit 3f2a…
hub-link 1
roles-oid-base 1.3.6.1.4.1.32473 (the test base of RFC 5612: not for production use)
```

Then, as root in that directory, `packaging/install.sh --release bin` installs the edge node, and
`packaging/install.sh --release bin --hub` the hub alone. A host that runs both installs each
from its own archive. Where no release fits, the archives build from a copy of the repository
with `packaging/release.sh <tag> <arch>-unknown-linux-musl <directory>`
([chapter 7](07-reference.md#other-programs)).

Two lines of `VERSION` decide whether builds fit together:

- **`hub-link`**: the major versions of the hub link the build speaks. An edge node and a hub
  link up when they share one. A release that drops a major version raises its own major version,
  so within one major version every edge node and hub fit.
- **`roles-oid-base`**: the base of the roles extension of the node certificates. Every edge node
  and the hub of an installation must have the same base, or a certificate's roles are not read.
  A release built with the test base is marked as a pre-release and is not for production use.

`imedge --version` and `imedge-hub --version` print the version of the archive. Upgrade the hub
and the edge nodes independently; read the notes of both releases first.
