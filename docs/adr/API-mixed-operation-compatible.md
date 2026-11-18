# API-mixed-operation-compatible: Wire protocol, schema, and RRD files stay compatible

- **Status:** 🟡 proposed
- **Date:** 2026-11-18
- **Deciders:** Project maintainer
- **Applies to:** the mesh protocol, the central MySQL schema, change stream positions, and RRD files

## Context

PHP and Rust nodes run side by side until the migration ends. G-3, G-4, and G-6 compare with the
PHP behaviour.

## Decision

We will keep the mesh protocol, the MySQL schema, the change stream format, and the RRD files
compatible with the PHP project.

1. Peer links speak netstring-framed JSON-RPC as the PHP nodes do.
2. The central schema stays as `inventory-feature` defines it at the analysed commit, tenants
   included.
3. Change stream entries carry table, action, key, checksum, key properties, and value as today.
4. A Rust node starts its change stream above the last position the hub stored for it.
5. RRD files keep their format and their paths.

**Out of scope:** changes of the schema after the mixed operation.

## Latitude

None.

## Alternatives considered

- **A new protocol for Rust nodes** — splits the mesh during the migration.

## Sources / Prior art

- [Target architecture, section 11](../reference/de/zielarchitektur.md)

## Consequences

- Positive: the migration proceeds node by node.
- Negative / trade-offs: the schema is frozen until clients use REST.
- Follow-ups: the release of the schema after the switch to REST.

## Enforcement

Integration tests with PHP nodes cite this ADR with `Verifies:`: mesh calls in both directions,
identical database rows, and identical RRD values.
