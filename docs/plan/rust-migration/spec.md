# Spec: Migrate the IMEdge node from PHP to Rust

## Problem

Operators run IMEdge nodes written in PHP. A node with a metric store runs the PHP node, worker
processes, and several Redis instances, and every measurement passes JSON, Lua, a stream, and a
second process before rrdcached. That limits how many measurements a node stores per second and
makes edge installations fragile. The trust model of the mesh gives every certificate holder
administrative rights, and credentials lie in plain text on nodes. Operators cannot replace the
node without breaking Icinga Web 2, the central database, and the other nodes of their mesh.

## Solution

The migration runs in two steps.

In step 1, operators switch their edge nodes one at a time from PHP to a Rust node that collects
the same data, stores more measurements per second, and runs as one program per host. The PHP hub,
its MySQL database, and Icinga Web 2 stay unchanged: the PHP hub registers a Rust edge node, hands
it its credentials and targets, and writes its change stream into the database as it does for a
PHP edge node. Each node can go back to PHP on its own. The RRD files stay in place.

In step 2 the hub moves to Rust. [`docs/plan/hub/spec.md`](../hub/spec.md) plans it, not this
spec.

## Existing behaviour

The PHP node at the commits of [`reference/README.md`](../../reference/README.md) is the behaviour
to keep. No test pins it yet: the first tickets record it as a measured baseline, a compatibility
contract suite, a protocol description, a schema description, and recorded walks per scenario. Every
later ticket is tested against them. Existing data moves as follows: RRD files are reused in place;
a Rust edge node starts its change stream above the last position the PHP hub stored for it, or a
full comparison by checksums runs; configuration is imported by a command. How the central
database moves in step 2 is planned in [`docs/plan/hub/spec.md`](../hub/spec.md).

## Goals served

- G-1, G-2, G-3, G-5, G-6, G-8, G-11, the goals of step 1.
- Step 2 serves G-4, G-7, G-9, and G-10; [`docs/plan/hub/spec.md`](../hub/spec.md) plans it.
- Q-1, Q-2, Q-3, Q-4, Q-5, Q-6

## User stories

1. As an operator, I want to switch one edge node at a time from PHP to Rust while the PHP hub
   keeps running, so that I migrate without a downtime of the whole mesh.
2. As an operator, I want Icinga Web 2 to show a Rust node like a PHP node, so that my users notice
   no change.
3. As an operator, I want a node to store more measurements per second on the same hardware, so
   that I monitor more interfaces at shorter intervals.
4. As an operator, I want an edge node to hold no database credentials and only the SNMP
   credentials of its own targets, so that a compromised edge host exposes little.
5. As an operator, I want administrative calls to require a role in the certificate, so that a
   node certificate alone grants no control.
6. As an operator, I want to import the configuration of a PHP node, so that I do not retype it.
7. As an operator, I want to compare a PHP and a Rust node in shadow operation, so that I trust
   the result before I switch.
8. As an operator, I want to fall back to the PHP node of one host until it is accepted, so that
   a failed migration costs little.
9. Moved: the integrator's versioned REST interface is a story of step 2, served by
   [`docs/plan/hub/spec.md`](../hub/spec.md).
10. As a tenant, I want to see only my own targets, inventory, and measurements, so that my data
   stays apart from other tenants.
11. As a developer, I want every SNMP scenario to be data with golden-file tests, so that I add or
   fix one without reading PHP.
12. As a developer, I want the domain to run without network and storage, so that its tests are
   fast and exact.
13. As an operator, I want the first Rust nodes to run against my PHP hub, so that I gain their
   throughput before the hub and Icinga Web 2 change.

## Implementation decisions

- The structure follows [ARC-hexagonal-ports-adapters](../../adr/ARC-hexagonal-ports-adapters.md)
  and [ARC-roles-by-composition](../../adr/ARC-roles-by-composition.md).
- The workspace has a domain crate, an application crate with use cases and port traits, one crate
  per adapter, and the composition root `imedge-node`.
- This spec covers step 1: the edge node up to its shadow operation and rollout against the PHP
  hub. Step 2, the hub, is planned in [`docs/plan/hub/spec.md`](../hub/spec.md).
- Rust edge nodes speak the protocol of the PHP hub as
  [API-mixed-operation-compatible](../../adr/API-mixed-operation-compatible.md) decides, and
  switch one at a time as
  [OPS-edges-switch-one-by-one](../../adr/OPS-edges-switch-one-by-one.md) decides.
- The change stream of a Rust edge node uses the tables and columns of the PHP hub's schema; the
  schema description serves step 1 for that.
- Icinga Web 2 is served by the compat RPC adapter of
  [API-icinga-via-compat-adapter](../../adr/API-icinga-via-compat-adapter.md).
- Measurements follow
  [DAT-metrics-stay-local-sensor-excepted](../../adr/DAT-metrics-stay-local-sensor-excepted.md);
  inventory records and change streams follow
  [DAT-embedded-store-replaces-redis](../../adr/DAT-embedded-store-replaces-redis.md).
- Peer links follow [SEC-mtls-node-identity-roles](../../adr/SEC-mtls-node-identity-roles.md),
  including a transition mode for PHP certificates that stays on through step 1.
- Scenarios follow [ARC-protocol-neutral-scenarios](../../adr/ARC-protocol-neutral-scenarios.md);
  the 25 SNMP scenarios of the PHP project
  and five scenarios that exist only as PHP classes are translated.
- Dependencies follow [SEC-no-system-libraries](../../adr/SEC-no-system-libraries.md) and
  [OPS-crates-chosen-per-port](../../adr/OPS-crates-chosen-per-port.md).
- The test environment runs inside the Dev Container as
  [OPS-rust-devcontainer-image](../../adr/OPS-rust-devcontainer-image.md) decides, the PHP node
  of the baseline included.

## Testing decisions

- Domain behaviour is tested at the use cases of the application crate, with recorded walks and
  golden files from the PHP node.
- Compatibility is tested at the local socket and at peer links, against the recorded contract and
  against running PHP nodes, a PHP hub with MariaDB among them.
- Storage is tested at the ports, against rrdcached and MariaDB running in the Dev Container.
  The storage tests of step 2 are planned in [`docs/plan/hub/spec.md`](../hub/spec.md).
- Throughput is tested by the benchmark that measured the baseline, on the same hardware.

## Out of scope

- The move of the Icinga Web 2 module to REST, which a later plan builds; until then the module
  keeps its database access through the MySQL mode of the hub, as a bridge.
- Compatibility of the Rust hub with PHP edge nodes; the hub switches after the last edge node.
- Collection techniques beyond TCP, ICMP, and SNMP.
- Storage of raw flow records, write operations to devices, and a user interface.
- High availability of the hub.

## ADR impact

The accepted ADRs of [`docs/adr/`](../../adr/README.md) and the proposed
[DAT-flows-only-aggregated](../../adr/DAT-flows-only-aggregated.md) bind this work, the `NUC-` base
included. The proposed ADRs of the hub bind [`docs/plan/hub/spec.md`](../hub/spec.md), not this
work.
The open decisions were settled with the maintainer on 2026-11-18, as proposed ADRs and a draft
change of the specification. The maintainer settled on 2026-11-29 that the PHP repositories `node`,
`snmp-feature`, `metrics-feature`, `inventory-feature`, and `tcp-feature` are MIT-licensed; until
then the run marked what rests on reading them, and wrote the SNMP scenarios from public MIBs.
Further collection techniques follow the order of the target architecture, section 10, in a plan of
their own.
