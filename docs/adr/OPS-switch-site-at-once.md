# OPS-switch-site-at-once: Each site switches all its nodes at once

- **Status:** 🟡 proposed
- **Date:** 2026-11-18
- **Deciders:** Project maintainer
- **Applies to:** the migration command, the rollout runbook, the rollback script, and the mixed operation

## Context

The specification expected PHP and Rust nodes to run side by side for a long mixed operation. The
maintainer chose a short mixed operation: each site switches completely. Edge nodes of sites not
yet switched still reach the hub through the mesh, so the mesh stays compatible
([API-mixed-operation-compatible](API-mixed-operation-compatible.md)). The hub moves to a schema of
its own by an import ([DAT-central-store-own-schema](DAT-central-store-own-schema.md)).

## Decision

We will switch the nodes of a site from PHP to Rust together, in one maintenance window per site.

1. A site is switched only after the shadow operation at a pilot site has passed.
2. The runbook switches the hub first, with the import of its database.
3. The Icinga Web 2 module uses the management port over REST before the hub switches.
4. The runbook switches all edge nodes of a site in the same maintenance window.
5. The rollback script restores the PHP nodes of a whole site.
6. The mixed operation ends when the last site has switched.

**Out of scope:** the order of the sites and the dates of the maintenance windows.

## Latitude

None.

## Alternatives considered

- **Node by node over months** — needs a database shared by PHP and Rust hubs and a long-lived
  compatibility of every interface.
- **All sites at once** — no fallback once a defect shows up in production.

## Sources / Prior art

- [Target architecture, section 12, step 10](../reference/de/zielarchitektur.md)

## Consequences

- Positive: the compatibility needed lasts only until the last site has switched.
- Negative / trade-offs: a site's switch is a larger step with a larger rollback.
- Follow-ups: the release of the mesh protocol from PHP compatibility after the last site.

## Enforcement

A test of the migration command cites this ADR with `Verifies:`: it switches the nodes of a test
site and rolls them back. **Not mechanically decidable:** the order of steps in a maintenance
window is a matter of the runbook, which the human reviews.
