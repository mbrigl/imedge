# Specification — IMEdge Node (Rust)

> The **specification** of this project: the problem it solves, where it is going, and what has to
> be true for it to have succeeded, written in the vocabulary of [`GLOSSARY.md`](GLOSSARY.md). It
> is the **constitution**: every Architecture Decision Record in [`adr/`](adr/) derives from it and
> must not contradict it
> ([NUC-decisions-are-proposed-then-accepted §7](adr/NUC-decisions-are-proposed-then-accepted.md)).

## Problem

IMEdge collects very large numbers of measurements, inventory, status, and discovery results from
network devices at the edge of a network and feeds them into the Icinga ecosystem. Its node is
written in PHP. Because PHP has no threads, the node spreads work over worker processes and
several Redis instances: a node with a metric store runs the PHP node, its workers, a main Redis,
and per metric store a further Redis, rrdcached, and rrdtool. Every measurement passes through a
JSON encoding, a Lua script in Redis, a stream, and a second process before it reaches rrdcached.
The CPU cost of that path limits how many measurements a node stores per second, and the number
of moving parts makes edge installations fragile.

The analysis of the PHP code (see [`reference/`](reference/README.md)) also found:

- the mesh accepts any certificate of a trusted CA for any node, and every incoming connection
  receives administrative rights;
- a remote procedure call can make a node load and execute a feature from any readable path;
- SNMP credentials lie in plain text in the central database and on the nodes;
- edge and central duties are mixed: a node with the inventory feature holds credentials of the
  central database.

Operators who run IMEdge, and the Icinga Web 2 module that uses it, are affected. A rewrite is
worth doing now because the PHP project approaches its 0.20 release and the interfaces are known.

The maintainer also builds a discovery solution: network and host inventory, topology, and allowed
communication, around a core that knows no protocol and no vendor. Monitoring is one of its
modules. It needs the same protocol building blocks as this node: SNMP, ICMP, and TCP, usable
without this node's targets, scenarios, and tenants.

## Mission

Monitor devices actively, by status, measurements, and traps, with more measurements per second
per node than the PHP node, fewer moving parts, and a stricter trust model, while existing
installations keep working; and provide SNMP, ICMP, and TCP as protocol crates that this node and
the discovery solution share.

## Vision

An IMEdge node is one statically linked program per host. Edge nodes poll and receive data close
to the devices, keep measurements locally, and forward inventory changes. Hub nodes keep the
central inventory, distribute configuration, and connect Icinga. Clients such as Grafana,
scripts, and Icinga Web 2 use the system through an abstract management interface; until the
Icinga Web 2 module moves to it, an installation with Icinga Web 2 runs the hub on the PHP hub's
MySQL database. New collection techniques, such
as streaming telemetry or syslog, plug in as adapters without touching storage or the mesh.

The node is the active monitoring part beside the discovery solution: it polls status and
measurements and receives traps. The protocols it speaks to devices stand in protocol crates that
know neither this node's core nor the discovery solution, and both use them through thin adapters.
Icinga 2 and Icinga Web 2 stay, for now, a layer of this project: adapters at the edge with the
existing compatibility. They are no part of the discovery solution, and neither the protocol
crates nor the domain and application logic those crates touch depend on them.

## Strategy

- Build the node in Rust from ports and adapters: a domain without I/O, use cases behind ports,
  adapters for every protocol and store, wired by one composition root per role; the protocols
  spoken to devices stand in protocol crates that know none of these.
- The migration ran in two steps. In step 1 only the edge nodes became Rust; they talk to the
  unchanged PHP hub, and the central database and Icinga Web 2 stay as they are. In step 2 the
  hub became Rust, for installations whose edge nodes all run Rust.
- Keep the mesh protocol, the calls of the PHP hub, the change streams, the RRD files, and the
  local socket of the PHP node compatible, so that PHP and Rust edge nodes share one mesh and one
  PHP hub while an installation moves.
- Switch edge nodes one at a time, each with its own rollback, after a shadow operation of a Rust
  edge node against the PHP hub has passed; the mixed operation ends with the last edge node.
  Switch the hub only after that, with a rollback to the PHP hub.
- Today's behaviour was pinned first: a measured baseline, recorded RPC contracts, and recorded
  SNMP walks; every change is tested against them.
- The migration went in vertical slices, each with its own acceptance criterion: in step 1 from
  the mesh through SNMP and the metric store to an edge node in shadow operation; in step 2 the
  hub. Step 1 delivered G-1, G-2, G-3, G-5, G-6, G-8, and G-11 and the edge node parts of the
  quality goals. Step 2 delivered G-4, G-7, G-9, and G-10 and the hub parts of Q-1 and Q-6,
  except their measurement in MySQL mode, which is open.
- The protocol crates were extracted from the adapters of SNMP, ICMP, and TCP one crate at a
  time, without a new feature and without a change of behaviour: each step was done when the
  existing suite passed unchanged against the adapter on the new crate. The extraction delivered
  G-12 and G-13.
- Collection techniques beyond TCP, ICMP, SNMP, and traps follow after the migration, in a plan
  of their own, in the order of section 10 of the target architecture
  ([`reference/de/zielarchitektur.md`](reference/de/zielarchitektur.md)): syslog and HTTP(S),
  TLS expiry, and DNS first, then streaming telemetry (gNMI), then Redfish, Prometheus and OTLP,
  and NETCONF, then aggregated flows and industrial protocols.

## Goals / Success Criteria

1. **G-1** — When a recorded walk of a scenario is replayed against a Rust node, the node shall
   produce the inventory rows and measurements of the scenario's golden file: for a scenario the
   PHP node runs, those of the PHP node for the same walk.
2. **G-2** — When a target uses SNMP v1, v2c, or v3 with any authentication protocol of MD5,
   SHA-1, SHA-224, SHA-256, SHA-384, SHA-512 and any privacy protocol of DES, 3DES, AES-128,
   AES-192, AES-256, AES-192C, AES-256C, the node shall query it successfully.
3. **G-3** — When the same sequence of measurements is recorded by a Rust node and a PHP node,
   the resulting RRD files shall hold the same values.
4. **G-4** — When a Rust hub takes over from a PHP hub, by importing its MySQL database into SQLite
   or by running on that MySQL database, and both hubs then ingest the same change streams, the
   Rust hub shall hold the same inventory records, targets, and tenants as the PHP hub, except for
   these known differences, each for its reason:
   in SQLite mode, the records of a target that has neither system information nor a node, which
   the import leaves out, since no change stream holds them;
   the Rust hub's record of its own node, which the PHP hub never writes;
   the RRD files of each hub's own metric store of Icinga performance data, with the definitions
   only they use, which each hub writes from Icinga and not from a change stream, so that SQLite
   mode holds them to the same values within a tolerance and MySQL mode, which ingests none,
   leaves them out;
   and, during shadow operation, the configuration drift, which Icinga Web 2 writes into the PHP
   hub's database alone.
5. **G-5** — When Icinga Web 2 talks to a Rust node over the local socket, every call of the
   recorded compatibility contract shall return what the PHP node returns, except where the
   contract records a deviation with its reason and the PHP node's response.
6. **G-6** — When a Rust node joins a mesh of PHP nodes, the nodes shall connect in both
   directions, route over at least two hops, and answer remote procedure calls.
7. **G-7** — When a client calls the management interface over REST, it shall read nodes,
   inventory, metrics, and discovery results, and perform every read and write of today's Icinga
   Web 2 module except the accesses the maintainer has accepted as gaps, without Icinga, SQL, or
   Redis terms in the interface.
8. **G-8** — When the configuration of a PHP node is imported, the Rust node shall start with the
   same identity, connections, listeners, and feature settings.
9. **G-9** — When a hub distributes configuration, each edge node shall receive only the targets
   and credentials of its own assignment and tenant.
10. **G-10** — When a target sends an SNMP v1, v2c, or v3 trap or inform to an edge node whose hub
    runs in SQLite mode, the node shall acknowledge each inform, keep the trap, and forward it
    through the hub to the Icinga API; a client shall read the recent traps of a target over REST.
11. **G-11** — When a Rust edge node connects to a PHP hub, the hub shall register it, hand it the
    credentials and targets of its assignment, and write its change stream into the central
    database as it does for a PHP edge node.
12. **G-12** — When the protocol crates of SNMP (get, getNext, getBulk, walk, the sweep of
    discovery, and the trap receiver), ICMP, and TCP are built, none depends on `imedge-domain`,
    `imedge-app`, an adapter, a crate of Icinga, or a crate of the discovery solution.
13. **G-13** — When a workspace outside this repository depends on a protocol crate at a pinned
    revision, as its README says, it shall build, and the SNMP crate shall query a target that pads
    DES with a whole block as this node does (G-2).

## Quality Goals

- **Q-1** — Throughput: every decisive benchmark figure of the measured PHP baseline is met or
  exceeded on the same hardware, with the PHP node and the Rust node measured back to back in one
  quiet window: stored measurements per second per node, polled targets per second, p50 and p99
  scenario latency, discovered addresses per second, CPU and memory per 1,000 targets, and changes
  per second in the central database. End-to-end latency to the central database is reported as
  an informative figure and not judged, since its samples spread too widely to decide.
- **Q-2** — Portability without system libraries: the release binaries build statically for
  x86_64 and aarch64 Linux with musl, link no shared library, and only the crates `ring` and
  `libsqlite3-sys` compile C code.
- **Q-3** — Security: a peer is accepted only with a certificate of a trusted CA that carries the
  expected node identity, and administrative calls require the admin role in that certificate.
- **Q-4** — Confidentiality of credentials: SNMP credentials never appear in logs, are never
  stored in plain text on an edge node or on a hub in SQLite mode, and, once an operator names the
  allowed networks of a node, are sent to no address outside them. A hub in MySQL mode keeps them
  in the PHP hub's database, which Icinga Web 2 writes in plain text.
- **Q-5** — Compatibility: the compatibility contract suite, recorded against the PHP node, passes
  in every release against the Rust edge node until the hub has switched in step 2, and against
  the hub's local socket in MySQL mode, for as long as the MySQL mode exists. A case of the suite
  may record a deviation, with its reason, where the maintainer chose it: against the edge node,
  where it fixes a defect of the PHP node or where the PHP node's answer would end a peer link,
  and against the hub. A case whose answer of the PHP node no recording can hold says so and is
  written from the PHP code it cites.
- **Q-6** — Scale: an edge node polls 2,000 targets, a hub serves 100 edge nodes and stores 1,000
  changes per second in the central database, an edge node buffers 72 hours of changes while its
  hub is unreachable, and one peer link of an edge node holds at most 64 MiB in a frame it
  receives, 64 MiB of its own messages waiting to be sent, and 64 MiB of the messages it passes on
  for other peers.
- **Q-7** — Confidentiality of keys: the private key of the hub's CA and every node key are
  readable by the process that uses them alone; a node and a hub refuse to start on a key file
  that its group or others may access, naming the file.

## Non-Goals

- Traffic analysis: no packet capture, no deep packet inspection, no storage of raw flow records.
  Flows are reduced to measurements on the edge node.
- Writing to devices: no SNMP set, no Modbus write, no OPC UA write or method call.
- A user interface of its own; Icinga Web 2 remains the user interface.
- MIB parsing in the node; scenarios carry numeric object identifiers.
- FIPS-validated cryptography.
- Discovery, topology, and allowed communication beyond what the node does today: the discovery
  solution owns them. The node keeps its inventory and its sweep of discovery as they are, for the
  compatibility of G-1, G-4, G-7, and G-11, and does not extend them.
- Icinga 2 or Icinga Web 2 as a part of the discovery solution or of a protocol crate.
- High availability of the hub; an edge node buffers its changes while the hub is down (Q-6).

## Constraints

- PHP and Rust edge nodes share one mesh and one PHP hub through step 1: the mesh protocol, the
  calls of the PHP hub, the change stream format, the compatibility contract of the local socket,
  and the RRD file format stay as the PHP project defines them at the commits named in
  [`reference/README.md`](reference/README.md). In step 2 the Rust hub serves Rust nodes only and
  speaks a protocol of its own with them, not the protocol of the PHP project.
- In step 1 the PHP hub, its MySQL database, and the Icinga Web 2 module stay unchanged; the module
  keeps reading and writing that database and reaches the nodes through its local node.
- The Rust hub of step 2 keeps the central inventory by default in a store of its own, with a
  schema of its own, into which the MySQL database of the PHP hub is imported once; the default
  hub does not depend on Icinga Web 2. Optionally, when a Cargo feature builds it in, the hub runs
  on the MySQL or MariaDB database of the PHP hub with the `inventory-feature` schema unchanged,
  which then stays an interface shared with Icinga Web 2.
- Until its module moves to the hub's management interface, Icinga Web 2 stays on direct access
  to the PHP hub's MySQL database, and an installation with Icinga Web 2 runs the hub in MySQL
  mode. The move of the module is a later plan, not part of step 2.
- The MySQL mode ends once the Icinga Web 2 module uses the REST interface: each hub in MySQL mode
  imports its MySQL database into SQLite once, and a later release drops the MySQL mode. The plan
  of the module's move names that release.
- A hub in MySQL mode serves no REST interface, ingests no performance data of Icinga, forwards no
  trap, and writes no backup; the tools of the database server back up its MySQL database.
- The local socket stays at `/run/imedge/node.sock`, the service name stays `imedge`.
- rrdcached and rrdtool remain the store and the graph renderer for measurements.
- The edge node runs on the common Linux distributions with systemd, on x86_64 and aarch64: RHEL,
  Alma Linux, and Rocky Linux 8 and 9, Debian 12, Ubuntu 22.04 and 24.04, and SUSE Linux
  Enterprise and openSUSE Leap 15. What rests on the PHP node, the switch from it, the rollback to
  it, and the comparison of the two, runs on RHEL, Alma Linux, and Rocky Linux 8 and 9 alone,
  where the PHP node's packages exist.
- The project is meant as a contribution to the upstream IMEdge project. The PHP repositories
  `node`, `snmp-feature`, `metrics-feature`, `inventory-feature`, and `tcp-feature` are under the
  MIT License, as the maintainer settled on 2026-11-29. Content derived from them carries their
  copyright notice and licence text, which `THIRD-PARTY-NOTICES.md` holds.
- The release binaries build with the current stable Rust toolchain through rustup; the minimum
  supported Rust version is that release minus two.

## Threats & Forbidden Actions

- **Assets:** SNMP credentials; the CA key and node keys; inventory and measurements of the
  operators' networks, per tenant; the availability of monitored devices, operational technology
  among them.
- **Actors and trust boundaries:** a holder of a valid node certificate (boundary: the mesh); a
  local user on a node (boundaries: the local socket and its file permissions, and the UDP ports
  of the node, which no other socket shares); a compromised edge node running as its user
  `imedge` (boundary: what a command run as root gives that user, and, on a host that also runs
  the hub, the hub's sockets and files, which belong to the hub's user `imedge-hub`); a REST
  client of another tenant (boundary: the management interface); an attacker on the network
  between nodes (boundary: mTLS).
- The system shall never execute code that a remote procedure call names or delivers.
- The system shall never send a write operation to a monitored device.
- The system shall never accept a peer without a certificate of a trusted CA.
- The system shall never log a credential or store it in plain text on a node.
- The system shall never show data of one tenant to a client of another tenant.

## Assumptions

- The scale of Q-6 is the expected size of an installation; the benchmarks use it together with
  the PHP baseline.
- The Rust crate `async-snmp` stays maintained; it is used behind a port so that it can be
  replaced. Its local patch reaches a consumer of the SNMP protocol crate only through that
  consumer's own patch entry, until a release of async-snmp makes the patch unnecessary.
- The discovery solution is written in Rust and can take a crate from a git repository.
- The PHP project keeps its external interfaces stable while installations move to the Rust
  node and hub.
- rrdcached remains the upper bound for stored measurements per node; a faster node moves the
  limit to disk I/O, device response time, and the network.
