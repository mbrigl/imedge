# OPS-edges-switch-one-by-one: Edge nodes switch one at a time against the PHP hub

- **Status:** 🟡 proposed
- **Date:** 2026-11-19
- **Deciders:** Project maintainer
- **Applies to:** the migration command of an edge node, the rollout runbook, the rollback script, and the mixed operation of step 1

## Context

The maintainer split the migration into two steps. In step 1 only the edge nodes become Rust, and
they talk to the unchanged PHP hub
([API-mixed-operation-compatible](API-mixed-operation-compatible.md)). The central database, the
hub, and the Icinga Web 2 module do not change while an edge node switches. Nothing then forces
the nodes of a location to switch together. The earlier plan switched each site at once because
its hub moved to a new database first; that reason is gone in step 1.

## Decision

We will switch edge nodes from PHP to Rust one at a time, each with its own rollback, while the
PHP hub keeps running.

1. A node switches only after the shadow operation of a Rust edge node against the PHP hub has
   passed.
2. The migration command switches one edge node: it imports the node's configuration and
   certificate, reuses its RRD files, and starts its change stream above the last position the hub
   stored for it.
3. The rollback script restores the PHP node of that one host with its data.
4. The PHP hub, its database, and the Icinga Web 2 module stay untouched by a switch or a
   rollback.
5. The mixed operation of step 1 ends when the last edge node has switched.

**Out of scope:** the order of the nodes and the dates of their switches; the switch of the hub in
step 2.

## Latitude

None.

## Alternatives considered

- **Each site at once** — the earlier plan; needed while the hub switched first, larger steps and
  larger rollbacks without a reason in step 1.
- **All nodes at once** — no fallback once a defect shows up in production.

## Sources / Prior art

- [Target architecture, section 12](../reference/de/zielarchitektur.md)

## Consequences

- Positive: each switch is small, and a rollback touches one host.
- Positive: a pilot node runs in production long before the hub changes.
- Negative / trade-offs: PHP and Rust edge nodes share the mesh and the hub for the whole of
  step 1, so the PHP protocol stays frozen that long.
- Follow-ups: the switch of the hub in step 2, once every edge node runs Rust.

## Enforcement

A test of the migration command cites this ADR with `Verifies:`: against a PHP hub in the Dev
Container, it switches one PHP edge node to Rust while a second PHP edge node keeps running, and
rolls the first back. **Not mechanically decidable:** the order of the steps of a switch is a
matter of the runbook, which the human reviews.
