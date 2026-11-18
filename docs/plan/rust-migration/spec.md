# Spec: Migrate the IMEdge node from PHP to Rust

## Problem

Operators run IMEdge nodes written in PHP. A node with a metric store runs the PHP node, worker
processes, and several Redis instances, and every measurement passes JSON, Lua, a stream, and a
second process before rrdcached. That limits how many measurements a node stores per second and
makes edge installations fragile. The trust model of the mesh gives every certificate holder
administrative rights, and credentials lie in plain text on nodes. Operators cannot replace the
node without breaking Icinga Web 2, the central database, and the other nodes of their mesh.

## Solution

Operators replace PHP nodes one by one with a Rust node that collects the same data, stores more
measurements per second, and runs as one program per host. Icinga Web 2, the central database, the
RRD files, and the remaining PHP nodes keep working during the whole migration. Afterwards, clients
use a versioned REST interface, and further collection techniques plug in as adapters.

## Existing behaviour

The PHP node at the commits of [`reference/README.md`](../../reference/README.md) is the
behaviour to keep. No test pins it yet: the first tickets record it as a measured baseline, a
compatibility contract suite, a protocol description, a frozen schema, and recorded walks per
scenario. Every later ticket is tested against them. Existing data moves as follows: RRD files are
reused in place; the central database keeps its schema; a Rust node starts its change stream above
the last position the hub stored for it, or a full comparison by checksums runs; configuration is
imported by a command.

## Goals served

- G-1, G-2, G-3, G-4, G-5, G-6, G-7, G-8, G-9
- Q-1, Q-2, Q-3, Q-4, Q-5

## User stories

1. As an operator, I want to replace one PHP node with a Rust node, so that I migrate without a
   downtime of the whole mesh.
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
8. As an operator, I want to fall back to the PHP node until a site is accepted, so that a failed
   migration costs little.
9. As an integrator, I want a versioned REST interface with an OpenAPI document, so that Grafana
   and scripts use IMEdge without Icinga Web 2.
10. As a tenant, I want to see only my own targets, inventory, and measurements, so that my data
   stays apart from other tenants.
11. As a developer, I want every SNMP scenario to be data with golden-file tests, so that I add or
   fix one without reading PHP.
12. As a developer, I want the domain to run without network and storage, so that its tests are
   fast and exact.

## Implementation decisions

- The structure follows [ARC-hexagonal-ports-adapters](../../adr/ARC-hexagonal-ports-adapters.md)
  and [ARC-roles-by-composition](../../adr/ARC-roles-by-composition.md).
- The workspace has a domain crate, an application crate with use cases and port traits, one crate
  per adapter, and the composition root `imedge-node`.
- Peer links, the schema, change streams, and RRD files stay compatible as
  [API-mixed-operation-compatible](../../adr/API-mixed-operation-compatible.md) decides.
- Icinga Web 2 is served by the compat RPC adapter of
  [API-icinga-via-compat-adapter](../../adr/API-icinga-via-compat-adapter.md).
- Measurements follow [DAT-metrics-stay-local](../../adr/DAT-metrics-stay-local.md); inventory
  records and change streams follow
  [DAT-embedded-store-replaces-redis](../../adr/DAT-embedded-store-replaces-redis.md).
- Peer links follow [SEC-mtls-node-identity-roles](../../adr/SEC-mtls-node-identity-roles.md),
  including a transition mode for PHP
  certificates.
- Scenarios follow [ARC-protocol-neutral-scenarios](../../adr/ARC-protocol-neutral-scenarios.md);
  the 25 SNMP scenarios of the PHP project
  and five scenarios that exist only as PHP classes are translated.
- Dependencies follow [SEC-no-system-libraries](../../adr/SEC-no-system-libraries.md) and
  [OPS-crates-chosen-per-port](../../adr/OPS-crates-chosen-per-port.md).
- The test environment runs inside the Dev Container as
  [OPS-rust-devcontainer-image](../../adr/OPS-rust-devcontainer-image.md) decides;
  whether the PHP node of the baseline runs there or on a separate host is decided with the human.

## Testing decisions

- Domain behaviour is tested at the use cases of the application crate, with recorded walks and
  golden files from the PHP node.
- Compatibility is tested at the local socket and at peer links, against the recorded contract and
  against running PHP nodes.
- Storage is tested at the ports, against rrdcached and MariaDB running in the Dev Container.
- Throughput is tested by the benchmark that measured the baseline, on the same hardware.

## Out of scope

- The switch of Icinga Web 2 from direct database access and compat RPC to REST, which lives in
  another repository.
- Collection techniques beyond TCP, ICMP, and SNMP.
- Storage of raw flow records, write operations to devices, and a user interface.
- High availability of the hub.

## ADR impact

All proposed ADRs of [`docs/adr/`](../../adr/README.md) bind this work, the `NUC-` base included.
The first ticket drafts further proposed ADRs for the decisions still open: licence and upstream,
scale, FIPS, hub availability, databases, duration of the mixed operation, traps, minimum Rust
version, REST authentication, and the order of further techniques.
