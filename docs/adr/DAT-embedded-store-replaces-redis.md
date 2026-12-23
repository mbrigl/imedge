# DAT-embedded-store-replaces-redis: An embedded store replaces Redis

- **Status:** 🟢 accepted
- **Date:** 2026-11-27
- **Deciders:** Project maintainer
- **Applies to:** the state store, the change stream, and messaging between components

## Context

The PHP node needs Redis because PHP has no threads. Redis gives it shared state, atomic updates,
a message bus, and change streams. One Rust process needs only persistent state with a change log
([analysis, section 6](../reference/de/analyse.md)).

## Decision

We will keep inventory records and the change stream in redb and pass messages through in-process
channels.

1. The state store keeps inventory records with checksums in redb.
2. A change of records and its change stream entry are written in one transaction.
3. Components exchange messages through in-process channels.
4. The node runs no Redis instance.

**Out of scope:** the measurement path, which
[DAT-metrics-local-sensor-value-travels](DAT-metrics-local-sensor-value-travels.md) decides.

## Latitude

None.

## Alternatives considered

- **Keep Redis** — one more service, socket, and Lua scripts per node.
- **SQLite** — compiles C; redb is pure Rust.
- **fjall, sled** — fjall is younger; sled is stagnant.

## Sources / Prior art

- [redb](https://docs.rs/redb)
- [Analysis, section 6](../reference/de/analyse.md)

## Consequences

- Positive: one process, fewer moving parts.
- Negative / trade-offs: redb allows one writer; writes are batched.
- Follow-ups: none.

## Enforcement

Tests cite this ADR with `Verifies:`.

- A test aborts the process during a write and asserts that no acknowledged change is lost:
  `no_acknowledged_change_is_lost_when_the_process_is_killed` in
  `crates/imedge-adapter-store/tests/store.rs`.
- A test asserts that the node starts no Redis process:
  `the_node_reports_ready_and_stops_cleanly_on_sigterm` in `crates/imedge-node/tests/service.rs`.
- Further tests cite this ADR with `Verifies:`.
