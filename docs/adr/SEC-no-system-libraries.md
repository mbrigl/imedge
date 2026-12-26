# SEC-no-system-libraries: Rust before C, and no system libraries

- **Status:** 🟢 accepted
- **Date:** 2026-11-27
- **Deciders:** Project maintainer
- **Applies to:** every dependency in Cargo.toml and Cargo.lock

## Context

Q-2 asks that the release binaries build statically for x86_64 and aarch64 Linux with musl and
link no shared library. It allows C code only in the crates `ring` and `libsqlite3-sys`, compiled
into the binary. The project prefers Rust implementations where they are ready for production.
For TLS no pure Rust provider is ready: rustls-rustcrypto is marked not for production, and
Graviola is very new ([crate evaluation](../reference/de/zielarchitektur.md)). The hub keeps the
central inventory in SQLite ([DAT-central-store-own-schema](DAT-central-store-own-schema.md)); no
pure Rust implementation of SQLite is ready for production.

## Decision

We will prefer pure Rust crates and allow C compiled into the binary only where no production-ready
Rust crate exists.

1. No crate may link a system library.
2. `ring` and `libsqlite3-sys` are the only crates that may compile C code.
3. `libsqlite3-sys` must compile the SQLite source it bundles and must not link a system SQLite.
4. `ring` is the only TLS crypto provider of rustls in the build.
5. cargo-deny bans `openssl`, `openssl-sys`, `native-tls`, `aws-lc-rs`, `aws-lc-sys`, `zstd-sys`,
   `snmptools`, `rrd`, and `mysqlclient-sys`.
6. Every new crate that compiles C needs a new ADR that supersedes this one.

**Out of scope:** FIPS; a FIPS requirement supersedes this ADR with one that allows aws-lc-rs.

## Latitude

- When rustls-graviola becomes production-ready, a new ADR moves TLS to it and removes `ring`.

## Alternatives considered

- **aws-lc-rs** — needs only a C/C++ compiler on Linux, but is a complete C library; prefer the
  smaller C share of `ring`.
- **rustls-rustcrypto** — its project marks it not for production.
- **A pure Rust SQLite, such as Turso** — not yet ready for production.
- **redb for the central inventory** — pure Rust, but without SQL; filters and searches of the REST
  interface would be built by hand.

## Sources / Prior art

- [Crate evaluation, section 9](../reference/de/zielarchitektur.md)
- [rustls crypto providers](https://docs.rs/rustls/latest/rustls/)

## Consequences

- Positive: static musl binaries for RHEL 8 and 9 on x86_64 and aarch64.
- Negative / trade-offs: crates whose defaults pull aws-lc-rs, such as reqwest, need their features
  set by hand.
- Follow-ups: the move to a pure Rust TLS provider.

## Enforcement

`cargo deny check` fails on a banned crate. The build script `scripts/check-build.sh` fails when
`cargo tree -i cc` lists a crate other than `ring` and `libsqlite3-sys`. It fails when `ldd` finds
a shared library in a release binary. The build script, its self-test
`scripts/test-check-build.sh`, and the test `the_bundled_sqlite_cannot_load_an_extension` of
`crates/imedge-adapter-sqlite/tests/store.rs` cite this ADR with `Verifies:`.
