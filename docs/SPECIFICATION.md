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

## Mission

Collect more measurements per second per node than the PHP node, with fewer moving parts and a
stricter trust model, while existing installations keep working.

## Vision

An IMEdge node is one statically linked program per host. Edge nodes poll and receive data close
to the devices, keep measurements locally, and forward inventory changes. Hub nodes keep the
central inventory, distribute configuration, and connect Icinga. Any client, Icinga Web 2 among
them, uses the system through an abstract management interface. New collection techniques, such
as streaming telemetry or syslog, plug in as adapters without touching storage or the mesh.

## Strategy

- Rebuild the node in Rust with a hexagonal structure: a domain without I/O, use cases behind
  ports, and adapters for every protocol and store.
- Keep every external interface of the PHP node behind compatibility adapters, so PHP and Rust
  nodes run side by side during the migration.
- Pin today's behaviour first: a measured baseline, recorded RPC contracts, and recorded SNMP
  walks; every later step is tested against them.
- Migrate in vertical slices, each with its own acceptance criterion, from the mesh through SNMP
  and the metric store to the hub, then prove the result in shadow operation.

## Goals / Success Criteria

1. **G-1** — When a recorded walk of any scenario is replayed against a Rust node, the node shall
   produce the same inventory rows and measurements as the PHP node for the same walk.
2. **G-2** — When a target uses SNMP v1, v2c, or v3 with any authentication protocol of MD5,
   SHA-1, SHA-224, SHA-256, SHA-384, SHA-512 and any privacy protocol of DES, 3DES, AES-128,
   AES-192, AES-256, AES-192C, AES-256C, the node shall query it successfully.
3. **G-3** — When the same sequence of measurements is recorded by a Rust node and a PHP node,
   the resulting RRD files shall hold the same values.
4. **G-4** — When a Rust hub ingests the change streams that a PHP hub ingests, the central
   database shall hold the same rows.
5. **G-5** — When Icinga Web 2 talks to a Rust node over the local socket, every call of the
   recorded compatibility contract shall return what the PHP node returns.
6. **G-6** — When a Rust node joins a mesh of PHP nodes, the nodes shall connect in both
   directions, route over at least two hops, and answer remote procedure calls.
7. **G-7** — When a client calls the management interface over REST, it shall read nodes,
   inventory, metrics, and discovery results without Icinga, SQL, or Redis terms in the interface.
8. **G-8** — When the configuration of a PHP node is imported, the Rust node shall start with the
   same identity, connections, listeners, and feature settings.
9. **G-9** — When a hub distributes configuration, each edge node shall receive only the targets
   and credentials of its own assignment and tenant.

## Quality Goals

- **Q-1** — Throughput: every benchmark figure of the measured PHP baseline is met or exceeded on
  the same hardware: stored measurements per second per node, polled targets per second, p50 and
  p99 scenario latency, end-to-end latency to the central database, discovered addresses per
  second, CPU and memory per 1,000 targets, and changes per second in the central database.
- **Q-2** — Portability without system libraries: the release binaries build statically for
  x86_64 and aarch64 Linux with musl, link no shared library, and only the crate `ring` compiles
  C code.
- **Q-3** — Security: a peer is accepted only with a certificate of a trusted CA that carries the
  expected node identity, and administrative calls require the admin role in that certificate.
- **Q-4** — Confidentiality of credentials: SNMP credentials never appear in logs and are never
  stored in plain text on a node.
- **Q-5** — Compatibility: the compatibility contract suite, recorded against the PHP node, passes
  against the Rust node in every release until the mixed operation ends.

## Non-Goals

- Traffic analysis: no packet capture, no deep packet inspection, no storage of raw flow records.
  Flows are reduced to measurements on the edge node.
- Writing to devices: no SNMP set, no Modbus write, no OPC UA write or method call.
- A user interface of its own; Icinga Web 2 and other clients use the management interface.
- MIB parsing in the node; scenarios carry numeric object identifiers.
- FIPS-validated cryptography, unless the decision on FIPS (see the open decisions in the
  migration plan) requires it.

## Constraints

- PHP and Rust nodes run side by side until the migration ends: the mesh protocol, the
  compatibility contract of the local socket, the central MySQL schema, and the RRD file format
  stay as the PHP project defines them at the commits named in
  [`reference/README.md`](reference/README.md).
- The local socket stays at `/run/imedge/node.sock`, the service name stays `imedge`.
- rrdcached and rrdtool remain the store and the graph renderer for measurements.
- Target platforms are RHEL, Alma Linux, and Rocky Linux 8 and 9, packaged as RPM.
- The licence of the PHP repositories `node`, `snmp-feature`, `metrics-feature`, and
  `inventory-feature` is unclear; nothing from them is copied before the licence is settled.

## Threats & Forbidden Actions

- **Assets:** SNMP credentials; the CA key and node keys; inventory and measurements of the
  operators' networks, per tenant; the availability of monitored devices, operational technology
  among them.
- **Actors and trust boundaries:** a holder of a valid node certificate (boundary: the mesh); a
  local user on a node (boundary: the local socket and its file permissions); a REST client of
  another tenant (boundary: the management interface); an attacker on the network between nodes
  (boundary: mTLS).
- The system shall never execute code that a remote procedure call names or delivers.
- The system shall never send a write operation to a monitored device.
- The system shall never accept a peer without a certificate of a trusted CA.
- The system shall never log a credential or store it in plain text on a node.
- The system shall never show data of one tenant to a client of another tenant.

## Assumptions

- The expected scale is not known yet: targets per edge node, edge nodes per hub, changes per
  second, and the offline time an edge node buffers are open. The benchmarks use the PHP baseline
  until the numbers are set.
- The Rust crate `async-snmp` stays maintained; it is used behind a port so that it can be
  replaced.
- The PHP project keeps its external interfaces stable during the migration.
- rrdcached remains the upper bound for stored measurements per node; a faster node moves the
  limit to disk I/O, device response time, and the network.
