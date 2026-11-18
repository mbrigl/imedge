# API-mixed-operation-compatible: Wire protocol, change streams, and RRD files stay compatible

- **Status:** 🟡 proposed
- **Date:** 2026-11-18
- **Deciders:** Project maintainer
- **Applies to:** the mesh protocol, change stream entries and positions, and RRD files

## Context

PHP and Rust nodes run in one mesh until the last site has switched. Each site switches all its
nodes at once ([OPS-switch-site-at-once](OPS-switch-site-at-once.md)), so a Rust hub serves PHP
edge nodes of sites that have not switched yet. The Rust hub keeps the central inventory in a
schema of its own
([DAT-central-store-own-schema](DAT-central-store-own-schema.md)), so the MySQL schema of the PHP
project is not a shared interface. G-3, G-4, and G-6 compare with the PHP behaviour.

## Decision

We will keep the mesh protocol, the change stream format, and the RRD files compatible with the
PHP project.

1. Peer links speak netstring-framed JSON-RPC as the PHP nodes do.
2. Change stream entries carry table, action, key, checksum, key properties, and value as today.
3. A Rust node starts its change stream above the last position the hub stored for it.
4. RRD files keep their format and their paths.

**Out of scope:** the central database schema, which
[DAT-central-store-own-schema](DAT-central-store-own-schema.md) decides.

## Latitude

None.

## Alternatives considered

- **A new protocol for Rust nodes** — splits the mesh during the migration.
- **Keep the MySQL schema as a shared interface** — the maintainer chose a schema of its own for
  the Rust hub; the Icinga Web 2 module moves to REST instead of reading the database.

## Sources / Prior art

- [Target architecture, section 11](../reference/de/zielarchitektur.md)

## Consequences

- Positive: the migration proceeds node by node.
- Negative / trade-offs: the protocol and the change stream format are frozen until the last
  site has switched.
- Follow-ups: a protocol revision after the mixed operation.

## Enforcement

Integration tests with PHP nodes cite this ADR with `Verifies:`. They cover:

- mesh calls in both directions;
- change streams of a PHP edge node that a Rust hub accepts;
- identical RRD values.
