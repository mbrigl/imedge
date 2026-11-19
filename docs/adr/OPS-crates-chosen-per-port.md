# OPS-crates-chosen-per-port: Each port has one chosen crate

- **Status:** 🟡 proposed
- **Date:** 2026-11-18
- **Deciders:** Project maintainer
- **Applies to:** the adapter crates and their dependencies

## Context

The crate evaluation compared candidates for each port by maturity, licence, tokio support, and
system libraries ([crate evaluation](../reference/de/zielarchitektur.md)).

## Decision

We will use the crate listed for each port and wrap it behind that port.

1. SNMP uses `async-snmp` with the RustCrypto backend, without its MIB and FIPS features.
2. The state store uses `redb`.
3. The central database uses `sqlx` with SQLite and its bundled source.
4. The import of a PHP hub and the MySQL mode of the hub reach MySQL through `sqlx` with MySQL and
   rustls on `ring`.
5. The metric store uses a client of the rrdcached protocol written in this project, and `rrdtool`
   as an external program for graphs.
6. HTTP clients use `reqwest` without default features and with rustls on `ring`.
7. The REST adapter uses `axum` and `utoipa`.
8. Peer links use `tokio-rustls` and a netstring codec on `tokio-util`.
9. Certificates use `x509-cert`, `p256`, and `x509-parser`.
10. Credentials at rest use `aes-gcm` or `chacha20poly1305` of RustCrypto.
11. Compression of change streams uses `lz4_flex`.

**Out of scope:** crates of further collectors; their tickets choose them.

## Latitude

- A crate pinned here may move to a newer version without an ADR.

## Alternatives considered

- **snmp2** — its MIB support links net-snmp.
- **jsonrpsee** — has no netstring framing.
- **rrdcached-client** — small and little used; the protocol is simple.

## Sources / Prior art

- [Crate evaluation, sections 9 and 10](../reference/de/zielarchitektur.md)

## Consequences

- Positive: every adapter has a known basis.
- Negative / trade-offs: `async-snmp` is before 1.0.
- Follow-ups: a test of AES-192C and AES-256C with `async-snmp`.

## Enforcement

**Not mechanically decidable:** the choice of a crate is review. `cargo deny` holds the bans of
[SEC-no-system-libraries](SEC-no-system-libraries.md).
