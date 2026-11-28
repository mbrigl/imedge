# DAT-embedded-store-replaces-redis: An embedded store replaces Redis

- **Status:** 🟢 accepted
- **Date:** 2026-11-27
- **Deciders:** Project maintainer
- **Applies to:** the state store, the change stream, and messaging between components

## Context

The PHP node needs Redis because PHP has no threads: shared state, atomic updates, a message bus,
and change streams. One Rust process needs only persistent state with a change log
([analysis, section 6](../reference/de/analyse.md)).

## Decision

We will keep inventory records and the change stream in redb and pass messages through in-process
channels.

1. The state store keeps inventory records with checksums in redb.
2. A change of records and its change stream entry are written in one transaction.
3. Components exchange messages through in-process channels.
4. The node runs no Redis instance.

**Out of scope:** the measurement path, which [DAT-metrics-stay-local](DAT-metrics-stay-local.md)
decides.

## Latitude

None.

## Alternatives considered

- **Keep Redis** — one more service, socket, and Lua scripts per node.
- **SQLite** — compiles C; redb is pure Rust.
- **fjall, sled** — fjall is younger; sled is stagnant.

## Sources / Prior art

- [redb](https://docs.rs/redb)

## Consequences

- Positive: one process, fewer moving parts.
- Negative / trade-offs: redb allows one writer; writes are batched.
- Follow-ups: none.

## Enforcement

A test aborts the process during a write and asserts that no acknowledged change is lost. A test
asserts that the node starts no Redis process.
