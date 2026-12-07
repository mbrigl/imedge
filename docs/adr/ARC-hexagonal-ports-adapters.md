# ARC-hexagonal-ports-adapters: The code is shaped as ports and adapters

- **Status:** ⚪ superseded by [ARC-composition-roots-only-wire](ARC-composition-roots-only-wire.md)
- **Date:** 2026-11-27
- **Deciders:** Project maintainer
- **Applies to:** all crates under crates/

## Context

The node talks to many technologies: SNMP and further collectors, rrdcached, MySQL, the mesh,
Icinga Web 2, and REST clients. G-1 and G-3 compare domain behaviour with the PHP node, which needs
a domain that runs without infrastructure. G-7 asks for an interface free of Icinga, SQL, and Redis
terms. The target architecture is in the [reference](../reference/de/zielarchitektur.md).

## Decision

We will shape the code as ports and adapters around a domain without I/O.

1. The domain crate holds models and logic and performs no I/O.
2. The domain crate depends on no crate of tokio, sqlx, redb, rustls, reqwest, axum, or any
   collector library.
3. The application crate holds use cases and port traits and depends only on the domain crate and
   pure utility crates.
4. Each adapter crate implements one or more port traits and depends on the application crate.
5. The composition root `imedge-node` alone wires adapters to ports.
6. No adapter crate depends on another adapter crate.

**Out of scope:** which ports exist; the ADRs of the categories API and DAT and the plan add them.

## Latitude

- What counts as a pure utility crate: `docs/CONVENTIONS.md`, set by the golden path.

## Alternatives considered

- **Layered architecture** — the many adapters on both sides make the inward rule worth its seam.
- **Port the PHP structure** — features with access to internals and Redis as the feature interface
  are what the analysis found fragile.

## Sources / Prior art

- The catalogue entry on ports and adapters:
  [ports-and-adapters](../../.agents/skills/propose-adr/concepts/ports-and-adapters.md)
- [Target architecture, section 3](../reference/de/zielarchitektur.md)

## Consequences

- Positive: domain tests run without network or storage; adapters are replaceable.
- Negative / trade-offs: more crates and trait boundaries than a direct port.
- Follow-ups: the golden path that shows the first port and adapter.

## Enforcement

A structural test reads `cargo metadata` and fails when a domain or application crate depends on a
forbidden crate or an adapter depends on another adapter. It cites this ADR with `Verifies:`.
